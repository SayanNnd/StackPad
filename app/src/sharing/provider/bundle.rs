#![allow(dead_code)] // Used once bundled helper verification is wired into the provider.

use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};

use windows_sys::Win32::{
    Security::Cryptography::{
        BCRYPT_HASH_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
        BCryptFinishHash, BCryptHashData,
    },
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_NAME_NORMALIZED, FILE_SHARE_READ, GetDriveTypeW, GetFinalPathNameByHandleW,
        GetVolumeNameForVolumeMountPointW, VOLUME_NAME_NT,
    },
};

const MAX_HELPER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_PATH_UNITS: usize = 32768;
const VOLUME_PREFIX: &str = r"\\?\Volume{";
const VOLUME_ROOT_UNITS: usize = VOLUME_PREFIX.len() + 36 + 2;
const GLOBAL_ROOT: &str = r"\\?\GLOBALROOT";
const NT_VOLUME_PREFIX: &str = r"\Device\HarddiskVolume";
// Win32 drive type constants from WinBase.h.
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::sharing) enum BundleError {
    Missing,
    InvalidLocation,
    InvalidFile,
    IdentityMismatch,
}

#[derive(Debug)]
pub(in crate::sharing) struct BundledHelper {
    path: PathBuf,
    _file: File,
    _directory: File,
    _resource_root: File,
    _ancestors: Vec<File>,
}

impl BundledHelper {
    // Keep this helper alive through CreateProcess so the path remains leased.
    pub(in crate::sharing) fn path(&self) -> &Path {
        &self.path
    }
}

pub(in crate::sharing) fn verify_bundled_helper(
    resource_root: &Path,
    expected_sha256: [u8; 32],
) -> Result<BundledHelper, BundleError> {
    let (root_lease, root, ancestors) = lease_local_directory(resource_root)?;
    let tunnel = root.join("tunnel");
    let directory = open_lease(&tunnel, FILE_FLAG_BACKUP_SEMANTICS)
        .map_err(|error| missing_or(error, BundleError::InvalidLocation))?;
    if directory_path(&directory)?.as_os_str() != tunnel.as_os_str() {
        return Err(BundleError::InvalidLocation);
    }

    let path = tunnel.join("cloudflared.exe");
    let mut file =
        open_lease(&path, 0).map_err(|error| missing_or(error, BundleError::InvalidFile))?;
    let metadata = file.metadata().map_err(|_| BundleError::InvalidFile)?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || !(1..=MAX_HELPER_BYTES).contains(&metadata.len())
    {
        return Err(BundleError::InvalidFile);
    }
    let final_path = local_path(&file).ok_or(BundleError::InvalidFile)?;
    if final_path.as_os_str() != path.as_os_str() {
        return Err(BundleError::InvalidFile);
    }

    if sha256(&mut file, metadata.len())? != expected_sha256 {
        return Err(BundleError::IdentityMismatch);
    }

    Ok(BundledHelper {
        path: final_path,
        _file: file,
        _directory: directory,
        _resource_root: root_lease,
        _ancestors: ancestors,
    })
}

pub(super) fn lease_local_directory(
    path: &Path,
) -> Result<(File, PathBuf, Vec<File>), BundleError> {
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(BundleError::InvalidLocation);
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return Err(BundleError::InvalidLocation);
    };
    if components.next() != Some(Component::RootDir) {
        return Err(BundleError::InvalidLocation);
    }
    let drive = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
    // SAFETY: The drive root is NUL-terminated with the required trailing backslash.
    if !matches!(
        unsafe { GetDriveTypeW(drive.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    ) {
        return Err(BundleError::InvalidLocation);
    }

    // Use the local volume GUID to open the drive root, then anchor all child
    // lookups to the NT device path from that handle.
    let mut volume = [0; VOLUME_ROOT_UNITS + 1];
    // SAFETY: The drive string is terminated; the output is writable for the given count.
    if unsafe {
        GetVolumeNameForVolumeMountPointW(drive.as_ptr(), volume.as_mut_ptr(), volume.len() as u32)
    } == 0
        || volume[VOLUME_ROOT_UNITS] != 0
        || !has_volume_guid(&volume[..VOLUME_ROOT_UNITS])
    {
        return Err(BundleError::InvalidLocation);
    }

    let volume = PathBuf::from(OsString::from_wide(&volume[..VOLUME_ROOT_UNITS]));
    // Open each component without following a reparse point, including ancestors that
    // could otherwise redirect the initial resource open to a network location.
    let mut parents = Vec::new();
    let mut directory = open_lease(&volume, FILE_FLAG_BACKUP_SEMANTICS)
        .map_err(|_| BundleError::InvalidLocation)?;
    let mut root = directory_path(&directory)?;
    if root.parent().map(Path::as_os_str) != Some(OsStr::new(r"\\?\GLOBALROOT\Device")) {
        return Err(BundleError::InvalidLocation);
    }
    for component in components {
        let Component::Normal(name) = component else {
            return Err(BundleError::InvalidLocation);
        };
        if name
            .encode_wide()
            .any(|unit| unit == 0 || unit == u16::from(b'/') || unit == u16::from(b':'))
        {
            return Err(BundleError::InvalidLocation);
        }
        let child = open_lease(&root.join(name), FILE_FLAG_BACKUP_SEMANTICS)
            .map_err(|_| BundleError::InvalidLocation)?;
        let resolved = directory_path(&child)?;
        if resolved.parent().map(Path::as_os_str) != Some(root.as_os_str()) {
            return Err(BundleError::InvalidLocation);
        }
        parents.push(directory);
        directory = child;
        root = resolved;
    }
    Ok((directory, root, parents))
}

fn open_lease(path: &Path, flags: u32) -> io::Result<File> {
    // OpenOptions creates a non-inheritable handle; sharing blocks writes and deletes.
    OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(flags | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

pub(super) fn directory_path(directory: &File) -> Result<PathBuf, BundleError> {
    let metadata = directory
        .metadata()
        .map_err(|_| BundleError::InvalidLocation)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(BundleError::InvalidLocation);
    }
    local_path(directory).ok_or(BundleError::InvalidLocation)
}

fn local_path(file: &File) -> Option<PathBuf> {
    let mut path = vec![0; MAX_PATH_UNITS];
    let (prefix, name) = path.split_at_mut(GLOBAL_ROOT.len());
    for (unit, byte) in prefix.iter_mut().zip(GLOBAL_ROOT.bytes()) {
        *unit = u16::from(byte);
    }
    // SAFETY: The file handle is live and the buffer is writable for the given UTF-16 count.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            FILE_NAME_NORMALIZED | VOLUME_NAME_NT,
        )
    } as usize;
    if length >= name.len() || name[length] != 0 || name[..length].contains(&0) {
        return None;
    }
    let (device_prefix, rest) = name[..length].split_at_checked(NT_VOLUME_PREFIX.len())?;
    if !device_prefix
        .iter()
        .copied()
        .eq(NT_VOLUME_PREFIX.bytes().map(u16::from))
    {
        return None;
    }
    let separator = rest.iter().position(|&unit| unit == u16::from(b'\\'))?;
    if separator == 0
        || !rest[..separator]
            .iter()
            .all(|unit| (u16::from(b'0')..=u16::from(b'9')).contains(unit))
    {
        return None;
    }
    // Strip the volume root's trailing separator to match Path::parent on child paths.
    let length = if separator + 1 == rest.len() {
        length - 1
    } else {
        length
    };
    Some(PathBuf::from(OsString::from_wide(
        &path[..GLOBAL_ROOT.len() + length],
    )))
}

fn has_volume_guid(path: &[u16]) -> bool {
    let Some(root) = path
        .get(..VOLUME_ROOT_UNITS)
        .and_then(|root| String::from_utf16(root).ok())
    else {
        return false;
    };
    let Some(guid) = root
        .strip_prefix(VOLUME_PREFIX)
        .and_then(|root| root.strip_suffix("}\\"))
    else {
        return false;
    };
    guid.len() == 36
        && guid.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn missing_or(error: io::Error, fallback: BundleError) -> BundleError {
    if error.kind() == io::ErrorKind::NotFound {
        BundleError::Missing
    } else {
        fallback
    }
}

struct Sha256Hash(BCRYPT_HASH_HANDLE);

impl Drop for Sha256Hash {
    fn drop(&mut self) {
        // SAFETY: This is the sole owner of a successfully created hash handle.
        unsafe { BCryptDestroyHash(self.0) };
    }
}

fn sha256(file: &mut File, mut remaining: u64) -> Result<[u8; 32], BundleError> {
    let mut handle = ptr::null_mut();
    // SAFETY: The SHA-256 pseudo-handle needs no close. The output pointer is writable;
    // null object and secret pointers with zero lengths request CNG-owned storage and no key.
    let status = unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut handle,
            ptr::null_mut(),
            0,
            ptr::null(),
            0,
            0,
        )
    };
    if status < 0 {
        return Err(BundleError::InvalidFile);
    }
    let hash = Sha256Hash(handle);
    let mut buffer = [0; 64 * 1024];
    while remaining > 0 {
        let length = remaining.min(buffer.len() as u64) as usize;
        let chunk = &mut buffer[..length];
        file.read_exact(chunk)
            .map_err(|_| BundleError::InvalidFile)?;

        // SAFETY: The hash is live and the input points to exactly this many readable bytes.
        if unsafe { BCryptHashData(hash.0, chunk.as_ptr(), length as u32, 0) } < 0 {
            return Err(BundleError::InvalidFile);
        }
        remaining -= length as u64;
    }
    let mut digest = [0; 32];
    // SAFETY: The hash is live and the output buffer holds the full 32-byte SHA-256 digest.
    if unsafe { BCryptFinishHash(hash.0, digest.as_mut_ptr(), digest.len() as u32, 0) } < 0 {
        return Err(BundleError::InvalidFile);
    }
    Ok(digest)
}

#[cfg(test)]
pub(super) fn test_helper_digest(path: &Path) -> [u8; 32] {
    let mut file = File::open(path).expect("open copied test helper");
    let length = file.metadata().expect("read test helper metadata").len();
    sha256(&mut file, length).expect("hash copied test helper")
}

#[cfg(test)]
#[path = "../../../tests/support/share_bundle_cases.rs"]
mod tests;
