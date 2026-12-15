use super::{ProcessError, job_active_processes_handle, last_launch_error, quote};
use crate::process::cargo_terminal::Attributes;
use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt,
    fs::File,
    io::{Error, ErrorKind, Read},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED,
        HANDLE, WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Globalization::CompareStringOrdinal,
    System::{
        JobObjects::{
            CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject, TerminateJobObject,
        },
        Pipes::{CreatePipe, PeekNamedPipe},
        Threading::{
            CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessW,
            EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS,
            PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW,
            TerminateProcess, WaitForSingleObject,
        },
    },
};

const MAX_LINE_BYTES: usize = 4096;
const POLL_INTERVAL: Duration = Duration::from_millis(10);
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

#[cfg(test)]
#[path = "../../../tests/support/private_child_launch_cases.rs"]
mod launch_cases;

pub struct PrivateWindowsChild {
    // Drop closes the sole kill-on-close job handle before releasing the process and pipe.
    job: OwnedHandle,
    process: OwnedHandle,
    output: File,
    pending: [u8; MAX_LINE_BYTES + 1],
    pending_len: usize,
}

impl fmt::Debug for PrivateWindowsChild {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PrivateWindowsChild")
            .finish_non_exhaustive()
    }
}

pub fn start_private_windows_child(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
) -> Result<PrivateWindowsChild, ProcessError> {
    launch_private_windows_child(
        executable,
        args,
        cwd,
        environment,
        #[cfg(test)]
        None,
    )
}

#[cfg(test)]
struct LaunchHooks<'a> {
    before_create: &'a mut dyn FnMut(&File, &OwnedHandle),
    // Record observations here; assert after launch returns so cleanup can run.
    after_create: &'a mut dyn FnMut(&OwnedHandle, &OwnedHandle),
}

#[cfg(test)]
type CarrierHook<'a> = &'a mut dyn FnMut(&OwnedHandle) -> Result<(), ProcessError>;

fn launch_private_windows_child(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    #[cfg(test)] hooks: Option<LaunchHooks<'_>>,
) -> Result<PrivateWindowsChild, ProcessError> {
    launch_private_windows_child_with_carrier_hook(
        executable,
        args,
        cwd,
        environment,
        #[cfg(test)]
        hooks,
        #[cfg(test)]
        None,
    )
}

fn launch_private_windows_child_with_carrier_hook(
    executable: &Path,
    args: &[String],
    cwd: &Path,
    environment: &BTreeMap<String, String>,
    #[cfg(test)] mut hooks: Option<LaunchHooks<'_>>,
    #[cfg(test)] after_carrier: Option<CarrierHook<'_>>,
) -> Result<PrivateWindowsChild, ProcessError> {
    let executable_units: Vec<_> = executable.as_os_str().encode_wide().chain([0]).collect();
    let cwd_units: Vec<_> = cwd.as_os_str().encode_wide().chain([0]).collect();
    if !executable.is_absolute()
        || !executable
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        || executable_units[..executable_units.len() - 1].contains(&0)
        || !executable.is_file()
        || !cwd.is_absolute()
        || cwd_units[..cwd_units.len() - 1].contains(&0)
        || !cwd.is_dir()
        || args.iter().any(|arg| arg.contains('\0'))
    {
        return Err(ProcessError::Launch(Error::new(
            ErrorKind::InvalidInput,
            "invalid private child executable, working directory, or arguments",
        )));
    }
    let environment = environment_block(environment)?;
    let mut command = Vec::new();
    quote(&mut command, executable.as_os_str());
    for arg in args {
        command.push(u16::from(b' '));
        quote(&mut command, OsStr::new(arg));
    }
    command.push(0);

    let job = private_job()?;
    let (output, writer) = private_pipe()?;
    let stdin = File::open(r"\\.\NUL").map_err(ProcessError::Launch)?;
    #[cfg(test)]
    if let Some(hooks) = &mut hooks {
        (hooks.before_create)(&writer, &job);
    }

    // The carrier enters the job atomically and never runs. Inheritable handles
    // exist only in its table, so desktop launches cannot pick them up.
    let (carrier, carrier_thread) = {
        let jobs = [job.as_raw_handle()];
        let mut attributes = Attributes::with_capacity(1).map_err(ProcessError::Launch)?;
        // SAFETY: JOB_LIST takes an array of live job handles, here exactly one.
        unsafe { attributes.set_handles(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs) }
            .map_err(ProcessError::Launch)?;
        create_suspended(
            &executable_units,
            None,
            &cwd_units,
            &environment,
            &mut attributes,
            None,
        )
    }?;
    drop(carrier_thread);
    let (process, primary_thread) = {
        let parent = [carrier.as_raw_handle()];
        let inherited = [
            duplicate_into_carrier(&stdin, &carrier)?,
            duplicate_into_carrier(&writer, &carrier)?,
        ];
        drop((stdin, writer));
        let mut attributes = Attributes::with_capacity(2).map_err(ProcessError::Launch)?;
        // SAFETY: PARENT_PROCESS takes one live process handle.
        unsafe { attributes.set_handles(PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, &parent) }
            .map_err(ProcessError::Launch)?;
        // SAFETY: HANDLE_LIST takes the inheritable handle array in the live carrier's table.
        unsafe { attributes.set_handles(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited) }
            .map_err(ProcessError::Launch)?;
        #[cfg(test)]
        if let Some(after_carrier) = after_carrier {
            after_carrier(&carrier)?;
        }
        create_suspended(
            &executable_units,
            Some(&mut command),
            &cwd_units,
            &environment,
            &mut attributes,
            Some(&inherited),
        )
    }?;
    #[cfg(test)]
    if let Some(hooks) = &mut hooks {
        (hooks.after_create)(&process, &job);
    }
    let mut in_job = 0;
    // SAFETY: both handles are live and in_job points to a writable BOOL.
    let membership_error = if unsafe {
        IsProcessInJob(process.as_raw_handle(), job.as_raw_handle(), &mut in_job)
    } == 0
    {
        Some(last_launch_error())
    } else if in_job == 0 {
        Some(ProcessError::Launch(Error::other(
            "private child was not created in its job",
        )))
    } else {
        None
    };
    if let Some(error) = membership_error {
        // The child might be outside the job, so explicitly terminate and wait.
        terminate_suspended(&process)?;
        return Err(error);
    }
    terminate_suspended(&carrier)?;
    drop(carrier);
    // SAFETY: the thread is live and its process is already contained in our kill-on-close job.
    match unsafe { ResumeThread(primary_thread.as_raw_handle()) } {
        1 => {}
        u32::MAX => return Err(last_launch_error()),
        _ => {
            return Err(ProcessError::Launch(Error::other(
                "unexpected private child suspend count",
            )));
        }
    }
    Ok(PrivateWindowsChild {
        job,
        process,
        output,
        pending: [0; MAX_LINE_BYTES + 1],
        pending_len: 0,
    })
}

fn private_pipe() -> Result<(File, File), ProcessError> {
    let mut read = ptr::null_mut();
    let mut write = ptr::null_mut();
    // SAFETY: both outputs are writable; null security attributes make both handles non-inheritable.
    if unsafe { CreatePipe(&mut read, &mut write, ptr::null(), 0) } == 0 {
        return Err(last_launch_error());
    }
    // SAFETY: successful creation returned distinct owned handles.
    Ok(unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) })
}

fn duplicate_into_carrier(source: &File, carrier: &OwnedHandle) -> Result<HANDLE, ProcessError> {
    let mut remote = ptr::null_mut();
    // SAFETY: source is live in the current process, carrier is live and has
    // duplicate-handle access, and remote is writable.
    if unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            source.as_raw_handle(),
            carrier.as_raw_handle(),
            &mut remote,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        return Err(last_launch_error());
    }
    // Only the carrier owns this handle; process termination closes it.
    Ok(remote)
}

fn create_suspended(
    executable: &[u16],
    command: Option<&mut [u16]>,
    cwd: &[u16],
    environment: &[u16],
    attributes: &mut Attributes<'_>,
    inherited: Option<&[HANDLE; 2]>,
) -> Result<(OwnedHandle, OwnedHandle), ProcessError> {
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = std::mem::size_of_val(&startup) as u32;
    startup.lpAttributeList = attributes.as_mut_ptr().cast();
    if let Some([stdin, writer]) = inherited {
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = *stdin;
        startup.StartupInfo.hStdOutput = *writer;
        startup.StartupInfo.hStdError = *writer;
    }
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: caller supplies terminated strings and writable command storage if present;
    // startup attributes, their input handles and process output storage are live for the call.
    if unsafe {
        CreateProcessW(
            executable.as_ptr(),
            command.map_or(ptr::null_mut(), <[u16]>::as_mut_ptr),
            ptr::null(),
            ptr::null(),
            i32::from(inherited.is_some()),
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | CREATE_UNICODE_ENVIRONMENT
                | EXTENDED_STARTUPINFO_PRESENT,
            environment.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    } == 0
    {
        return Err(last_launch_error());
    }
    // SAFETY: successful creation returned distinct owned process and thread handles.
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(info.hProcess),
            OwnedHandle::from_raw_handle(info.hThread),
        )
    })
}

fn terminate_suspended(process: &OwnedHandle) -> Result<(), ProcessError> {
    // SAFETY: this is the live handle of a process we created and never resumed.
    let terminate_error =
        (unsafe { TerminateProcess(process.as_raw_handle(), 1) } == 0).then(last_launch_error);
    // SAFETY: the owned process handle remains open for this bounded wait.
    let wait = match unsafe {
        WaitForSingleObject(process.as_raw_handle(), STOP_TIMEOUT.as_millis() as u32)
    } {
        WAIT_OBJECT_0 => Ok(()),
        WAIT_FAILED => Err(last_launch_error()),
        WAIT_TIMEOUT => Err(ProcessError::Launch(Error::new(
            ErrorKind::TimedOut,
            "suspended private process did not exit in time",
        ))),
        _ => Err(ProcessError::Launch(Error::other(
            "unexpected suspended private process wait result",
        ))),
    };
    terminate_error.map_or(wait, Err)
}

fn environment_block(environment: &BTreeMap<String, String>) -> Result<Vec<u16>, ProcessError> {
    let mut entries = Vec::with_capacity(environment.len());
    for (name, value) in environment {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
            return Err(ProcessError::Launch(Error::new(
                ErrorKind::InvalidInput,
                "invalid private child environment entry",
            )));
        }
        entries.push((name.encode_utf16().chain([0]).collect::<Vec<_>>(), value));
    }
    let compare_names = |left: &[u16], right: &[u16]| {
        // SAFETY: both names are NUL-terminated UTF-16 buffers, read only for this call.
        unsafe { CompareStringOrdinal(left.as_ptr(), -1, right.as_ptr(), -1, 1) }.cmp(&2)
    };
    entries.sort_unstable_by(|(left, _), (right, _)| compare_names(left, right));
    if entries
        .windows(2)
        .any(|pair| compare_names(&pair[0].0, &pair[1].0).is_eq())
    {
        return Err(ProcessError::Launch(Error::new(
            ErrorKind::InvalidInput,
            "duplicate private child environment name",
        )));
    }
    let mut block = Vec::new();
    for (mut name, value) in entries {
        name.pop();
        block.extend(name);
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn private_job() -> Result<OwnedHandle, ProcessError> {
    // SAFETY: null parameters request an unnamed and non-inheritable job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(last_launch_error());
    }
    // SAFETY: this successful creation returned the sole owned handle for the job.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // SAFETY: zero is a valid initial state for the extended job limits.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: job is live, and limits is readable storage of the size and type requested.
    if unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        return Err(last_launch_error());
    }
    Ok(job)
}

impl PrivateWindowsChild {
    pub fn read_line(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, ProcessError> {
        let started = Instant::now();
        let mut first_poll = true;
        loop {
            if let Some(end) = self.pending[..self.pending_len]
                .iter()
                .position(|&byte| byte == b'\n')
            {
                let line = self.pending[..end].to_vec();
                self.pending.copy_within(end + 1..self.pending_len, 0);
                self.pending_len -= end + 1;
                return Ok(Some(line));
            }
            if self.pending_len > MAX_LINE_BYTES {
                return Err(ProcessError::Launch(Error::new(
                    ErrorKind::InvalidData,
                    "private child output line exceeds 4096 bytes",
                )));
            }
            if !first_poll && started.elapsed() >= timeout {
                return Ok(None);
            }
            first_poll = false;
            let mut available = 0;
            // SAFETY: output is our live pipe reader and available is a writable byte count.
            if unsafe {
                PeekNamedPipe(
                    self.output.as_raw_handle(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut available,
                    ptr::null_mut(),
                )
            } == 0
            {
                let error = Error::last_os_error();
                return match error.raw_os_error().map(|code| code as u32) {
                    Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) => self.output_ended(),
                    _ => Err(ProcessError::Launch(error)),
                };
            }
            if available != 0 {
                let end = self.pending_len
                    + (available as usize).min(self.pending.len() - self.pending_len);
                // This is the sole reader, so no other reader can consume the peeked bytes.
                let count = self
                    .output
                    .read(&mut self.pending[self.pending_len..end])
                    .map_err(ProcessError::Launch)?;
                if count == 0 {
                    return self.output_ended();
                }
                self.pending_len += count;
            } else {
                thread::sleep(POLL_INTERVAL.min(timeout.saturating_sub(started.elapsed())));
            }
        }
    }

    /// Reports whether unconsumed bytes remain buffered after [`Self::read_line`]
    /// returns `Ok(None)`.
    pub fn has_pending_output_frame(&self) -> bool {
        self.pending_len != 0
    }

    fn output_ended(&self) -> Result<Option<Vec<u8>>, ProcessError> {
        if self.pending_len == 0 {
            Ok(None)
        } else {
            Err(ProcessError::Launch(Error::new(
                ErrorKind::UnexpectedEof,
                "private child output ended mid-line",
            )))
        }
    }

    pub fn is_running(&self) -> Result<bool, ProcessError> {
        // SAFETY: this owns the live process handle and the wait does not block.
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) } {
            WAIT_TIMEOUT => Ok(true),
            WAIT_OBJECT_0 => Ok(false),
            WAIT_FAILED => Err(last_launch_error()),
            _ => Err(ProcessError::Launch(Error::other(
                "unexpected private child wait result",
            ))),
        }
    }

    pub fn stop(self) -> Result<(), ProcessError> {
        let job = self.job.as_raw_handle();
        // SAFETY: this handle belongs exclusively to the private child job and its descendants.
        if unsafe { TerminateJobObject(job, 1) } == 0 {
            return Err(ProcessError::Stop(Error::last_os_error()));
        }
        let deadline = Instant::now() + STOP_TIMEOUT;
        while job_active_processes_handle(job)? != 0 {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(ProcessError::Stop(Error::new(
                    ErrorKind::TimedOut,
                    "private child job did not empty in time",
                )));
            }
            thread::sleep(POLL_INTERVAL.min(remaining));
        }
        Ok(())
    }
}
