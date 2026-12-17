use std::collections::BTreeMap;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

#[cfg(windows)]
mod bundle;
mod endpoint;
mod lookup;
#[cfg(windows)]
mod origin_probe;
mod readiness;
#[cfg(windows)]
mod runtime;
#[cfg(windows)]
mod tunnelmole;

// Official cloudflared v2026.12.0 Windows x64 executable.
#[cfg(windows)]
const CLOUDFLARED_SHA256: [u8; 32] = [
    0xd0, 0xe5, 0xea, 0x55, 0xd4, 0x6d, 0x0d, 0x28, 0xe5, 0xb5, 0x50, 0x29, 0xf5, 0xa9, 0x60, 0xb0,
    0x87, 0x51, 0x59, 0x46, 0x34, 0xeb, 0x75, 0xe4, 0x36, 0x52, 0xae, 0xeb, 0x00, 0x82, 0xbc, 0xba,
];

#[cfg(windows)]
pub(in crate::sharing) struct BundledTunnelBackend {
    resource_root: PathBuf,
    workspace_parent: PathBuf,
}

#[cfg(windows)]
pub(in crate::sharing) enum SelectedTunnelBackend {
    Cloudflare(BundledTunnelBackend),
    Tunnelmole(tunnelmole::TunnelmoleBackend),
}

#[cfg(windows)]
impl SelectedTunnelBackend {
    pub(in crate::sharing) fn new(resource_root: PathBuf, workspace_parent: PathBuf) -> Self {
        if std::env::var_os("STACKPAD_SHARE_PROVIDER").as_deref()
            == Some(std::ffi::OsStr::new("tunnelmole"))
        {
            Self::Tunnelmole(tunnelmole::TunnelmoleBackend)
        } else {
            Self::Cloudflare(BundledTunnelBackend::new(resource_root, workspace_parent))
        }
    }
}

#[cfg(windows)]
impl super::TunnelBackend for SelectedTunnelBackend {
    fn start(
        &self,
        origin: super::LocalOrigin,
        belongs: stackpad_core::process::RunProcessMembership,
    ) -> Result<Box<dyn super::ActiveTunnel>, super::TunnelFailure> {
        match self {
            Self::Cloudflare(backend) => backend.start(origin, belongs),
            Self::Tunnelmole(backend) => backend.start(origin, belongs),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetupError {
    InvalidConfig,
    InvalidOrigin,
}

pub(super) fn launch_args(
    config: &Path,
    advertised_origin: &str,
    relay: SocketAddrV4,
) -> Result<Vec<String>, SetupError> {
    let config = explicit_path(config)?;
    let parsed = format!("http://{advertised_origin}");
    let origin = (!advertised_origin.contains('/'))
        .then(|| super::local_origin(&parsed))
        .and_then(Result::ok);
    let valid_origin = origin.is_some_and(|origin| {
        origin.to_string() == advertised_origin && origin.port() != relay.port()
    });
    if relay.ip() != &Ipv4Addr::LOCALHOST || relay.port() == 0 || !valid_origin {
        return Err(SetupError::InvalidOrigin);
    }
    Ok(vec![
        "tunnel".into(),
        "--config".into(),
        config.into(),
        "--url".into(),
        format!("http://{relay}"),
        "--metrics".into(),
        "127.0.0.1:0".into(),
        "--no-autoupdate".into(),
        "--http-host-header".into(),
        advertised_origin.to_owned(),
    ])
}

pub(super) fn launch_environment(
    system_root: &Path,
    workspace: &Path,
) -> Result<BTreeMap<String, String>, SetupError> {
    let system_root = explicit_path(system_root)?;
    let workspace = explicit_path(workspace)?;
    Ok([
        ("SystemRoot", system_root),
        ("WINDIR", system_root),
        ("HOME", workspace),
        ("USERPROFILE", workspace),
        ("APPDATA", workspace),
        ("LOCALAPPDATA", workspace),
        ("TEMP", workspace),
        ("TMP", workspace),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect())
}

fn explicit_path(path: &Path) -> Result<&str, SetupError> {
    path.to_str()
        .filter(|value| path.is_absolute() && !value.contains('\0'))
        .ok_or(SetupError::InvalidConfig)
}

#[cfg(test)]
#[path = "../../tests/support/share_provider_cases.rs"]
mod tests;
