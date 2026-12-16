mod private_child;

pub use private_child::{PrivateWindowsChild, start_private_windows_child};

use super::*;
use crate::model::Instance;
use std::{
    collections::HashMap,
    ffi::{OsStr, OsString},
    fs::File,
    io::Read,
    os::{
        windows::ffi::{OsStrExt, OsStringExt},
        windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_INVALID_HANDLE,
        ERROR_INVALID_PARAMETER, ERROR_MORE_DATA, ERROR_SUCCESS, GetLastError, HANDLE,
        HANDLE_FLAG_INHERIT, SetHandleInformation, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::SECURITY_ATTRIBUTES,
    System::{
        Console::{
            AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent,
            GetConsoleProcessList, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE,
            STD_OUTPUT_HANDLE, SetStdHandle,
        },
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
            JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectBasicAccountingInformation, JobObjectBasicProcessIdList,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
            TerminateJobObject,
        },
        Pipes::{CreatePipe, PeekNamedPipe},
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::{
            CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CREATE_SUSPENDED,
            CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS,
            EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetCurrentProcessId,
            GetExitCodeProcess, GetProcessId, OpenProcess, PROCESS_INFORMATION,
            PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_VM_READ, ResumeThread, STARTUPINFOEXW, TerminateProcess, WaitForSingleObject,
        },
    },
};

pub fn make_windows_backend() -> Box<dyn ProcessBackend> {
    Box::new(WindowsBackend {
        runs: Arc::new(Mutex::new(HashMap::new())),
    })
}

pub fn make_windows_cargo_terminal_backend(
    app_exe: PathBuf,
) -> Result<Box<dyn ProcessBackend>, ProcessError> {
    let host = std::fs::canonicalize(app_exe).map_err(ProcessError::Launch)?;
    if !host.is_file()
        || !host
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err(ProcessError::Launch(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "helper host must be an executable file",
        )));
    }
    Ok(Box::new(CargoTerminalBackend {
        backend: WindowsBackend {
            runs: Arc::new(Mutex::new(HashMap::new())),
        },
        host,
    }))
}

struct WindowsBackend {
    runs: RunRegistry,
}

struct CargoTerminalBackend {
    backend: WindowsBackend,
    host: PathBuf,
}

impl ProcessBackend for CargoTerminalBackend {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let host = matches!(instance.stack, crate::model::DetectedStack::Cargo)
            .then_some(self.host.as_path());
        self.backend.start_with_host(instance, events, host)
    }
    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        self.backend.stop(run)
    }
    fn stop_all(&self) -> Result<(), ProcessError> {
        self.backend.stop_all()
    }
    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        self.backend.sample_metrics(run)
    }
    fn run_process_membership(&self, run: &dyn ProcessHandle) -> Option<RunProcessMembership> {
        self.backend.run_process_membership(run)
    }
}

type RunEntry = (Weak<WindowsRun>, bool);
type RunRegistry = Arc<Mutex<HashMap<usize, RunEntry>>>;

impl Drop for WindowsBackend {
    fn drop(&mut self) {
        let mut registry = match self.runs.lock() {
            Ok(runs) => runs,
            Err(poisoned) => poisoned.into_inner(),
        };
        let runs = registry
            .values()
            .filter_map(|(run, _)| run.upgrade())
            .collect::<Vec<_>>();
        registry.clear();
        drop(registry);
        for run in &runs {
            run.report_exit.store(false, Ordering::Release);
            if matches!(root_running(run), Ok(true)) {
                run.requested_stop.store(true, Ordering::Release);
            }
            // SAFETY: upgraded run owns a live Job Object handle.
            unsafe {
                TerminateJobObject(run.job.as_raw_handle() as HANDLE, 1);
            }
        }
        for run in &runs {
            run.join_completion();
            run.join_readers();
        }
    }
}

struct WindowsRun {
    _process: OwnedHandle,
    job: OwnedHandle,
    readers: Arc<ReaderGroup>,
    completion: Mutex<Option<JoinHandle<()>>>,
    requested_stop: Arc<AtomicBool>,
    forced_stop: Arc<AtomicBool>,
    report_exit: Arc<AtomicBool>,
    completion_error: Arc<Mutex<Option<i32>>>,
    metrics_sample: Mutex<Option<(Instant, i64)>>,
}

struct ReaderGroup(Mutex<Vec<JoinHandle<()>>>);
impl ReaderGroup {
    fn lock(&self) -> std::sync::LockResult<std::sync::MutexGuard<'_, Vec<JoinHandle<()>>>> {
        self.0.lock()
    }
}

impl WindowsRun {
    fn join_readers(&self) {
        if self
            .completion_error
            .lock()
            .is_ok_and(|error| error.is_some())
        {
            return;
        }
        if let Ok(mut readers) = self.readers.lock() {
            for reader in readers.drain(..) {
                let _ = reader.join();
            }
        }
    }

    fn join_completion(&self) {
        let worker = self
            .completion
            .lock()
            .ok()
            .and_then(|mut completion| completion.take());
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }
}

impl Drop for WindowsRun {
    fn drop(&mut self) {
        self.report_exit.store(false, Ordering::Release);
        if matches!(root_running(self), Ok(true)) {
            self.requested_stop.store(true, Ordering::Release);
        }
        // SAFETY: job is a live handle owned by this run; terminating it closes child pipe writers.
        unsafe {
            TerminateJobObject(self.job.as_raw_handle() as HANDLE, 1);
        }
        self.join_completion();
        self.join_readers();
    }
}
struct WindowsRunToken {
    _run: Arc<WindowsRun>,
    registry: RunRegistry,
    key: usize,
}
impl ProcessHandle for WindowsRunToken {}
impl Drop for WindowsRunToken {
    fn drop(&mut self) {
        if let Ok(mut runs) = self.registry.lock() {
            runs.remove(&self.key);
        }
    }
}

impl ProcessBackend for WindowsBackend {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        self.start_with_host(instance, events, None)
    }

    fn stop(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        self.stop_inner(run)
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        self.stop_all_with(terminate_run)
    }
    fn sample_metrics(&self, run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        let key = (run as *const dyn ProcessHandle as *const ()) as usize;
        let owned = {
            let registry = self
                .runs
                .lock()
                .map_err(|_| ProcessError::MetricsUnavailable)?;
            let Some((weak, stopped)) = registry.get(&key) else {
                return Err(ProcessError::InvalidRunToken);
            };
            if *stopped {
                return Err(ProcessError::RunEnded);
            }
            weak.upgrade().ok_or(ProcessError::RunEnded)?
        };
        if matches!(root_running(&owned), Ok(false))
            || matches!(job_active_processes(&owned), Ok(0))
        {
            return Err(ProcessError::RunEnded);
        }
        sample_job_metrics(&owned)
    }
    fn run_process_membership(&self, run: &dyn ProcessHandle) -> Option<RunProcessMembership> {
        let key = (run as *const dyn ProcessHandle as *const ()) as usize;
        let (weak, stopped) = self.runs.lock().ok()?.get(&key)?.clone();
        if stopped {
            return None;
        }
        if weak.upgrade()?.requested_stop.load(Ordering::Acquire) {
            return None;
        }
        // Capture only the Weak run identity; membership must not extend a run's lifetime.
        let runs = Arc::clone(&self.runs);
        Some(Box::new(move |pid| {
            if pid == 0 {
                return false;
            }
            let Ok(registry) = runs.lock() else {
                return false;
            };
            if registry
                .get(&key)
                .is_none_or(|(current, stopped)| *stopped || !Weak::ptr_eq(current, &weak))
            {
                return false;
            }
            drop(registry);
            let Some(run) = weak.upgrade() else {
                return false;
            };
            if run.requested_stop.load(Ordering::Acquire) {
                return false;
            }
            if !matches!(root_running(&run), Ok(true))
                || !matches!(job_active_processes(&run), Ok(count) if count > 0)
            {
                return false;
            }
            // SAFETY: OpenProcess requests query and synchronize access for the supplied PID.
            let process = unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    0,
                    pid,
                )
            };
            if process.is_null() {
                return false;
            }
            // SAFETY: process is the valid handle returned by OpenProcess and is closed below.
            let live = unsafe { WaitForSingleObject(process, 0) } == WAIT_TIMEOUT;
            if !live {
                // SAFETY: process was returned by OpenProcess and has not been closed.
                unsafe { CloseHandle(process) };
                return false;
            }
            // SAFETY: process is the valid handle returned by OpenProcess and is closed below.
            let process = unsafe { OwnedHandle::from_raw_handle(process) };
            let mut in_job = 0;
            // SAFETY: both handles are live, owned handles; this only observes
            // job membership at this point in time, not authorization for later I/O.
            let query_ok = unsafe {
                IsProcessInJob(
                    process.as_raw_handle() as HANDLE,
                    run.job.as_raw_handle() as HANDLE,
                    &mut in_job,
                )
            } != 0;
            // SAFETY: process is a valid process handle.
            let live = unsafe { WaitForSingleObject(process.as_raw_handle() as HANDLE, 0) }
                == WAIT_TIMEOUT;
            if !live || !query_ok || in_job == 0 || run.requested_stop.load(Ordering::Acquire) {
                return false;
            }
            let Ok(registry) = runs.lock() else {
                return false;
            };
            registry.get(&key).is_some_and(|(current, stopped)| {
                !stopped
                    && Weak::ptr_eq(current, &weak)
                    && !run.requested_stop.load(Ordering::Acquire)
            })
        }))
    }
}

impl WindowsBackend {
    fn start_with_host(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
        host: Option<&Path>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let run = Arc::new(launch_with_host(instance, events, host)?);
        let mut token = Box::new(WindowsRunToken {
            _run: Arc::clone(&run),
            registry: Arc::clone(&self.runs),
            key: 0,
        });
        let key = (&*token as *const WindowsRunToken) as usize;
        token.key = key;
        self.runs
            .lock()
            .map_err(|_| ProcessError::Launch(std::io::Error::other("process registry poisoned")))?
            .insert(key, (Arc::downgrade(&run), false));
        Ok(token)
    }

    fn stop_inner(&self, run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        let key = (run as *const dyn ProcessHandle as *const ()) as usize;
        let mut registry = self
            .runs
            .lock()
            .map_err(|_| ProcessError::Stop(std::io::Error::other("process registry poisoned")))?;
        let Some((run, stopped)) = registry.get_mut(&key) else {
            return Err(ProcessError::InvalidRunToken);
        };
        if *stopped {
            return Ok(());
        }
        let Some(owned) = run.upgrade() else {
            return Err(ProcessError::InvalidRunToken);
        };
        drop(registry);
        let running = root_running(&owned);
        let result = stop_run_with(&owned, matches!(&running, Ok(true)), terminate_run);
        if result.is_ok() || matches!(job_active_processes(&owned), Ok(0)) {
            owned.join_completion();
            owned.join_readers();
        }
        let completion_error = owned.completion_error.lock().ok().and_then(|error| *error);
        let result = match (running, completion_error) {
            (_, Some(error)) => Err(ProcessError::Stop(std::io::Error::from_raw_os_error(error))),
            (Err(error), _) => Err(error),
            (Ok(_), None) => result,
        };
        if result.is_ok()
            && let Ok(mut registry) = self.runs.lock()
            && let Some((_, stopped)) = registry.get_mut(&key)
        {
            *stopped = true;
        }
        result
    }
}

impl WindowsBackend {
    fn stop_all_with(
        &self,
        mut terminate: impl FnMut(&WindowsRun) -> Result<(), ProcessError>,
    ) -> Result<(), ProcessError> {
        let runs = self
            .runs
            .lock()
            .map_err(|_| ProcessError::Stop(std::io::Error::other("process registry poisoned")))?
            .iter()
            .filter_map(|(&key, (run, stopped))| {
                (!stopped)
                    .then(|| run.upgrade())
                    .flatten()
                    .map(|run| (key, run))
            })
            .collect::<Vec<_>>();
        let mut attempts = Vec::with_capacity(runs.len());
        for (key, run) in &runs {
            let running = root_running(run);
            let result = stop_run_with(run, matches!(&running, Ok(true)), |run| terminate(run));
            attempts.push((*key, Arc::clone(run), running, result));
        }
        for (_, run, _, result) in &attempts {
            if result.is_ok() || matches!(job_active_processes(run), Ok(0)) {
                run.join_completion();
                run.join_readers();
            }
        }
        let mut first_error = None;
        for (key, run, running, result) in attempts {
            let completion_error = run.completion_error.lock().ok().and_then(|error| *error);
            if running.is_ok()
                && result.is_ok()
                && completion_error.is_none()
                && let Ok(mut registry) = self.runs.lock()
                && let Some((_, stopped)) = registry.get_mut(&key)
            {
                *stopped = true;
            }
            if first_error.is_none() {
                first_error = running.err().or_else(|| result.err()).or_else(|| {
                    completion_error
                        .map(|code| ProcessError::Stop(std::io::Error::from_raw_os_error(code)))
                });
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}

fn stop_run_with(
    run: &WindowsRun,
    root_running: bool,
    terminate: impl FnOnce(&WindowsRun) -> Result<(), ProcessError>,
) -> Result<(), ProcessError> {
    if root_running {
        run.requested_stop.store(true, Ordering::Release);
    }
    terminate(run)
}

fn root_running(run: &WindowsRun) -> Result<bool, ProcessError> {
    // SAFETY: run owns a live root-process handle; zero timeout only polls its signaled state.
    match unsafe { WaitForSingleObject(run._process.as_raw_handle() as HANDLE, 0) } {
        WAIT_TIMEOUT => Ok(true),
        WAIT_OBJECT_0 => Ok(false),
        _ => {
            // SAFETY: capture GetLastError immediately after the failed wait.
            Err(ProcessError::Stop(std::io::Error::from_raw_os_error(
                unsafe { GetLastError() } as i32,
            )))
        }
    }
}

fn terminate_run(run: &WindowsRun) -> Result<(), ProcessError> {
    if send_ctrl_break(run) {
        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            match job_active_processes(run) {
                Ok(0) => return Ok(()),
                Ok(_) | Err(_) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10).min(remaining));
                }
            }
        }
    }
    run.forced_stop.store(true, Ordering::Release);
    // SAFETY: run owns a live Job Object handle; this affects only its processes.
    if unsafe { TerminateJobObject(run.job.as_raw_handle() as HANDLE, 1) } == 0 {
        run.forced_stop.store(false, Ordering::Release);
        // SAFETY: capture GetLastError immediately after TerminateJobObject failed.
        return Err(ProcessError::Stop(std::io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    Ok(())
}

fn job_active_processes(run: &WindowsRun) -> Result<u32, ProcessError> {
    job_active_processes_handle(run.job.as_raw_handle() as HANDLE)
}

fn job_active_processes_handle(job: HANDLE) -> Result<u32, ProcessError> {
    // SAFETY: zero is a valid initial state for this output structure.
    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: run owns a live Job Object handle; info is writable storage of the required size.
    if unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            &mut info as *mut _ as _,
            std::mem::size_of_val(&info) as u32,
            ptr::null_mut(),
        )
    } == 0
    {
        // SAFETY: capture GetLastError immediately after the failed query.
        return Err(ProcessError::Stop(std::io::Error::from_raw_os_error(
            unsafe { GetLastError() } as i32,
        )));
    }
    Ok(info.ActiveProcesses)
}

fn sample_job_metrics(run: &WindowsRun) -> Result<ProcessMetrics, ProcessError> {
    let job = run.job.as_raw_handle() as HANDLE;
    let accounting = query_job_accounting(job)?;
    let working_set_bytes = job_working_set(job)?;
    let now = Instant::now();
    let cpu_percent = match run.metrics_sample.lock() {
        Ok(mut previous) => {
            let value = previous.as_ref().and_then(|(at, cpu_100ns)| {
                let elapsed = now.duration_since(*at).as_secs_f64();
                let cpu_delta = accounting
                    .TotalUserTime
                    .saturating_add(accounting.TotalKernelTime)
                    .saturating_sub(*cpu_100ns)
                    .max(0);
                (elapsed > 0.0).then(|| {
                    ((cpu_delta as f64 / 10_000_000.0)
                        / elapsed
                        / std::thread::available_parallelism()
                            .map(usize::from)
                            .unwrap_or(1) as f64
                        * 100.0)
                        .clamp(0.0, 100.0)
                })
            });
            *previous = Some((
                now,
                accounting
                    .TotalUserTime
                    .saturating_add(accounting.TotalKernelTime),
            ));
            value
        }
        Err(_) => return Err(ProcessError::MetricsUnavailable),
    };
    Ok(ProcessMetrics {
        cpu_percent,
        working_set_bytes,
    })
}

fn query_job_accounting(
    job: HANDLE,
) -> Result<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, ProcessError> {
    // SAFETY: zero is a valid initial state for this output structure.
    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: caller owns a live job handle and info is writable, correctly sized output storage.
    if unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            &mut info as *mut _ as _,
            std::mem::size_of_val(&info) as u32,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(ProcessError::MetricsUnavailable);
    }
    Ok(info)
}

fn job_working_set(job: HANDLE) -> Result<u64, ProcessError> {
    let mut capacity = 64_usize;
    loop {
        let slots = capacity
            .checked_add(2)
            .ok_or(ProcessError::MetricsUnavailable)?;
        let bytes = slots
            .checked_mul(std::mem::size_of::<usize>())
            .and_then(|bytes| u32::try_from(bytes).ok())
            .ok_or(ProcessError::MetricsUnavailable)?;
        // usize storage provides the alignment required by the variable-length PID-list structure.
        let mut storage = vec![0_usize; slots];
        // SAFETY: storage is suitably aligned, writable, and large enough for its header and PID slots.
        let list = unsafe { &mut *(storage.as_mut_ptr() as *mut JOBOBJECT_BASIC_PROCESS_ID_LIST) };
        list.NumberOfAssignedProcesses =
            u32::try_from(capacity).map_err(|_| ProcessError::MetricsUnavailable)?;
        // SAFETY: job is live; list points to writable storage with its declared byte size.
        if unsafe {
            QueryInformationJobObject(
                job,
                JobObjectBasicProcessIdList,
                list as *mut _ as _,
                bytes,
                ptr::null_mut(),
            )
        } == 0
        {
            // SAFETY: capture GetLastError immediately after the failed query.
            let error = unsafe { GetLastError() };
            if error != ERROR_MORE_DATA {
                return Err(ProcessError::MetricsUnavailable);
            }
            capacity = (capacity
                .checked_mul(2)
                .ok_or(ProcessError::MetricsUnavailable)?)
            .max(list.NumberOfAssignedProcesses as usize);
            continue;
        }
        let assigned = list.NumberOfAssignedProcesses as usize;
        if assigned > capacity {
            capacity = assigned;
            continue;
        }

        let list_count = list.NumberOfProcessIdsInList as usize;
        if list_count > capacity {
            capacity = list_count;
            continue;
        }
        // SAFETY: the queried count is bounded by the allocated PID slots in storage.
        let process_ids =
            unsafe { std::slice::from_raw_parts(list.ProcessIdList.as_ptr(), list_count) };
        let mut total = 0_u64;
        for &pid in process_ids {
            // SAFETY: pid came from the live job's process list; this requests read/query access only.
            let process =
                unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid as u32) };
            if process.is_null() {
                // INVALID_PARAMETER means the listed process exited before it could be opened.
                // Other failures (including access denied) make this total incomplete.
                // SAFETY: capture GetLastError immediately after OpenProcess failed.
                if unsafe { GetLastError() } == ERROR_INVALID_PARAMETER {
                    continue;
                }
                return Err(ProcessError::MetricsUnavailable);
            }
            // SAFETY: OpenProcess returned a uniquely owned live handle.
            let process = unsafe { OwnedHandle::from_raw_handle(process as _) };
            let mut in_job = 0;
            // SAFETY: both handles are live and in_job is writable output storage.
            if unsafe { IsProcessInJob(process.as_raw_handle() as HANDLE, job, &mut in_job) } == 0 {
                // The process may have exited after the PID list was queried.
                // SAFETY: capture GetLastError immediately after IsProcessInJob failed.
                if matches!(
                    unsafe { GetLastError() },
                    ERROR_INVALID_HANDLE | ERROR_INVALID_PARAMETER
                ) {
                    continue;
                }
                return Err(ProcessError::MetricsUnavailable);
            }
            if in_job == 0 {
                // The PID may have been reused after the listed process exited.
                continue;
            }
            let mut counters = PROCESS_MEMORY_COUNTERS {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ..Default::default()
            };
            // SAFETY: process is live; counters is writable and its cb declares its size.
            if unsafe {
                GetProcessMemoryInfo(
                    process.as_raw_handle() as HANDLE,
                    &mut counters,
                    std::mem::size_of_val(&counters) as u32,
                )
            } != 0
            {
                total = total.saturating_add(counters.WorkingSetSize as u64);
            } else {
                // An exited process can disappear between membership validation and sampling.
                // Other failures mean the whole-job working set cannot be reported accurately.
                // SAFETY: capture GetLastError immediately after GetProcessMemoryInfo failed.
                if !matches!(
                    unsafe { GetLastError() },
                    ERROR_INVALID_HANDLE | ERROR_INVALID_PARAMETER
                ) {
                    return Err(ProcessError::MetricsUnavailable);
                }
            }
        }
        return Ok(total);
    }
}

static CONSOLE_OPERATION_LOCK: Mutex<()> = Mutex::new(());

fn send_ctrl_break(run: &WindowsRun) -> bool {
    let _console_lock = match CONSOLE_OPERATION_LOCK.lock() {
        Ok(lock) => lock,
        Err(poisoned) => poisoned.into_inner(),
    };
    let process = run._process.as_raw_handle() as HANDLE;
    // SAFETY: process is the live process handle owned by this run.
    let pid = unsafe { GetProcessId(process) };
    // SAFETY: GetCurrentProcessId has no preconditions.
    let host_pid = unsafe { GetCurrentProcessId() };
    // SAFETY: process is live; zero timeout checks that it has not exited.
    if pid == 0 || pid == host_pid || unsafe { WaitForSingleObject(process, 0) } != WAIT_TIMEOUT {
        return false;
    }

    let mut clients = [0_u32; 64];
    // SAFETY: SetLastError has no preconditions.
    unsafe { SetLastError(ERROR_SUCCESS) };
    // SAFETY: clients is writable for its declared capacity.
    let host_console_clients =
        unsafe { GetConsoleProcessList(clients.as_mut_ptr(), clients.len() as u32) };
    // SAFETY: retrieve the error immediately after GetConsoleProcessList.
    let host_console_error = unsafe { GetLastError() };
    if host_console_clients != 0
        || !matches!(
            host_console_error,
            ERROR_INVALID_PARAMETER | ERROR_INVALID_HANDLE
        )
    {
        return false;
    }

    // SAFETY: these are documented standard-handle identifiers.
    let standard_handles = unsafe {
        [
            GetStdHandle(STD_INPUT_HANDLE),
            GetStdHandle(STD_OUTPUT_HANDLE),
            GetStdHandle(STD_ERROR_HANDLE),
        ]
    };
    // SAFETY: pid was read from this run's live process handle.
    if unsafe { AttachConsole(pid) } == 0 {
        return false;
    }
    let mut attachment = AttachedConsole::new(standard_handles);

    let mut target_in_job = 0;
    // SAFETY: both handles belong to this run; target_in_job is writable output storage.
    let isolated = unsafe {
        IsProcessInJob(
            process,
            run.job.as_raw_handle() as HANDLE,
            &mut target_in_job,
        )
    } != 0
        && target_in_job != 0;
    // SAFETY: clients is writable for its declared capacity.
    let client_count = if isolated {
        unsafe { GetConsoleProcessList(clients.as_mut_ptr(), clients.len() as u32) }
    } else {
        0
    };
    let mut contains_host = false;
    let mut contains_target = false;
    let mut verified = isolated && client_count > 0 && client_count < clients.len() as u32;
    if verified {
        // SAFETY: the API returned a count strictly within the allocated array.
        for client_pid in &clients[..client_count as usize] {
            if *client_pid == host_pid {
                contains_host = true;
            } else if *client_pid == pid {
                contains_target = true;
            } else {
                // SAFETY: open only the enumerated console client for job-membership verification.
                let client =
                    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, *client_pid) };
                if client.is_null() {
                    verified = false;
                    break;
                }
                let mut client_in_job = 0;
                // SAFETY: client and run.job are live handles; output is writable.
                let in_job = unsafe {
                    IsProcessInJob(
                        client,
                        run.job.as_raw_handle() as HANDLE,
                        &mut client_in_job,
                    )
                } != 0
                    && client_in_job != 0;
                // SAFETY: client is the owned handle returned by OpenProcess.
                unsafe { CloseHandle(client) };
                if !in_job {
                    verified = false;
                    break;
                }
            }
        }
    }
    // SAFETY: process is still owned by this run; zero timeout checks liveness.
    let target_live = unsafe { WaitForSingleObject(process, 0) } == WAIT_TIMEOUT;
    // SAFETY: process is the same handle used to obtain pid.
    let target_pid_matches = unsafe { GetProcessId(process) } == pid;
    let sent = verified
        && contains_host
        && contains_target
        && target_live
        && target_pid_matches
        && pid != 0
        // SAFETY: the nonzero process group was verified as isolated to this job.
        && unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) } != 0;
    attachment.restore() && sent
}

struct AttachedConsole {
    standard_handles: [HANDLE; 3],
    attached: bool,
}

impl AttachedConsole {
    fn new(standard_handles: [HANDLE; 3]) -> Self {
        Self {
            standard_handles,
            attached: true,
        }
    }

    fn restore(&mut self) -> bool {
        if !self.attached {
            return true;
        }
        // SAFETY: this guard owns the temporary console attachment.
        let detached = unsafe { FreeConsole() } != 0;
        let restore_results = [
            // SAFETY: restore the exact standard handles captured before attachment.
            unsafe { SetStdHandle(STD_INPUT_HANDLE, self.standard_handles[0]) },
            // SAFETY: restore the exact standard handles captured before attachment.
            unsafe { SetStdHandle(STD_OUTPUT_HANDLE, self.standard_handles[1]) },
            // SAFETY: restore the exact standard handles captured before attachment.
            unsafe { SetStdHandle(STD_ERROR_HANDLE, self.standard_handles[2]) },
        ];
        let restored = restore_results.into_iter().all(|result| result != 0);
        self.attached = false;
        detached && restored
    }
}

impl Drop for AttachedConsole {
    fn drop(&mut self) {
        self.restore();
    }
}

#[cfg(test)]
fn launch(instance: &Instance, events: Sender<ProcessEvent>) -> Result<WindowsRun, ProcessError> {
    launch_with_host(instance, events, None)
}

fn launch_with_host(
    instance: &Instance,
    events: Sender<ProcessEvent>,
    host: Option<&Path>,
) -> Result<WindowsRun, ProcessError> {
    launch_with_assignment_and_events(
        instance,
        |process, job| {
            // SAFETY: launch supplies valid handles; assignment happens while process remains suspended.
            unsafe { AssignProcessToJobObject(job, process) }
        },
        Some((events, instance.id.clone())),
        host,
    )
}

#[cfg(test)]
fn launch_with_assignment<F>(instance: &Instance, assign: F) -> Result<WindowsRun, ProcessError>
where
    F: FnOnce(HANDLE, HANDLE) -> windows_sys::core::BOOL,
{
    launch_with_assignment_and_events(instance, assign, None, None)
}

fn launch_with_assignment_and_events<F>(
    instance: &Instance,
    assign: F,
    events: Option<(Sender<ProcessEvent>, crate::model::InstanceId)>,
    host: Option<&Path>,
) -> Result<WindowsRun, ProcessError>
where
    F: FnOnce(HANDLE, HANDLE) -> windows_sys::core::BOOL,
{
    let mut stdout_read = ptr::null_mut();
    let mut stdout_write = ptr::null_mut();
    let mut stderr_read = ptr::null_mut();
    let mut stderr_write = ptr::null_mut();
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: output pointers and attributes point to initialized writable storage.
    if unsafe { CreatePipe(&mut stdout_read, &mut stdout_write, &attrs, 0) } == 0 {
        return Err(last_launch_error());
    }
    // SAFETY: output pointers and attributes point to initialized writable storage.
    if unsafe { CreatePipe(&mut stderr_read, &mut stderr_write, &attrs, 0) } == 0 {
        close(stdout_read);
        close(stdout_write);
        return Err(last_launch_error());
    }
    // SAFETY: write handles are valid pipe handles; clearing inheritance keeps child-side readers private.
    let handles_ok = unsafe {
        SetHandleInformation(stdout_read, HANDLE_FLAG_INHERIT, 0) != 0
            && SetHandleInformation(stderr_read, HANDLE_FLAG_INHERIT, 0) != 0
    };
    if !handles_ok {
        close(stdout_read);
        close(stdout_write);
        close(stderr_read);
        close(stderr_write);
        return Err(last_launch_error());
    }
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        close(stdout_read);
        close(stdout_write);
        close(stderr_read);
        close(stderr_write);
        return Err(last_launch_error());
    }
    // SAFETY: zero is the valid initial state for this Win32 input structure.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: limits has the exact structure and length required for extended job limits.
    if unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &mut limits as *mut _ as _,
            std::mem::size_of_val(&limits) as u32,
        )
    } == 0
    {
        close(job);
        close(stdout_read);
        close(stdout_write);
        close(stderr_read);
        close(stderr_write);
        return Err(last_launch_error());
    }
    let mut cwd: Vec<u16> = instance
        .working_dir
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let mut env = std::env::vars_os().collect::<Vec<_>>();
    for (key, value) in &instance.environment {
        if let Some((_, existing)) = env
            .iter_mut()
            .find(|(existing, _)| existing.to_string_lossy().eq_ignore_ascii_case(key))
        {
            *existing = value.into();
        } else {
            env.push((key.into(), value.into()));
        }
    }
    env.sort_by(|(a, _), (b, _)| {
        a.to_string_lossy()
            .to_lowercase()
            .cmp(&b.to_string_lossy().to_lowercase())
    });
    let executable = match resolve_executable(
        instance.command.executable.as_os_str(),
        &instance.working_dir,
        &env,
    ) {
        Ok(executable) => executable,
        Err(error) => {
            close(job);
            close(stdout_read);
            close(stdout_write);
            close(stderr_read);
            close(stderr_write);
            return Err(ProcessError::Launch(error));
        }
    };
    if executable
        .extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("bat"))
    {
        close(job);
        close(stdout_read);
        close(stdout_write);
        close(stderr_read);
        close(stderr_write);
        return Err(ProcessError::Launch(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            ".bat launchers are unsupported",
        )));
    }
    let is_cmd = executable
        .extension()
        .is_some_and(|extension| extension.to_string_lossy().eq_ignore_ascii_case("cmd"));
    let application = if is_cmd {
        match system_cmd() {
            Ok(path) => path,
            Err(error) => {
                close(job);
                close(stdout_read);
                close(stdout_write);
                close(stderr_read);
                close(stderr_write);
                return Err(ProcessError::Launch(error));
            }
        }
    } else {
        executable.clone()
    };
    let mut command = Vec::new();
    if is_cmd {
        let values = std::iter::once(executable.as_os_str())
            .chain(instance.command.args.iter().map(OsStr::new))
            .chain(instance.flags.iter().map(OsStr::new));
        if values.clone().any(|value| !safe_cmd_argument(value)) {
            close(job);
            close(stdout_read);
            close(stdout_write);
            close(stderr_read);
            close(stderr_write);
            return Err(ProcessError::Launch(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "unsafe argument for .cmd launcher",
            )));
        }
        quote(&mut command, application.as_os_str());
        command.extend(" /d /s /v:off /c \"\"".encode_utf16());
        command.extend(executable.as_os_str().encode_wide());
        command.push(b'"' as u16);
        for value in instance.command.args.iter().chain(&instance.flags) {
            command.push(b' ' as u16);
            quote(&mut command, OsStr::new(value));
        }
        command.push(b'"' as u16);
    } else {
        quote(&mut command, application.as_os_str());
        for value in instance.command.args.iter().chain(&instance.flags) {
            command.push(b' ' as u16);
            quote(&mut command, OsStr::new(value));
        }
    }
    command.push(0);
    let mut envblock = Vec::new();
    for (key, value) in env {
        envblock.extend(key.encode_wide());
        envblock.push(b'=' as u16);
        envblock.extend(value.encode_wide());
        envblock.push(0);
    }
    envblock.push(0);
    let control = if host.is_some() {
        match control_pipe() {
            Ok(pipe) => Some(pipe),
            Err(error) => {
                close(job);
                close(stdout_read);
                close(stdout_write);
                close(stderr_read);
                close(stderr_write);
                return Err(ProcessError::Launch(error));
            }
        }
    } else {
        None
    };
    let mut inherited = vec![stdout_write, stderr_write];
    if let Some((_, write)) = &control {
        inherited.push(write.as_raw_handle());
    }
    let mut attributes = match super::cargo_terminal::Attributes::new(&inherited) {
        Ok(attributes) => attributes,
        Err(error) => {
            close(job);
            close(stdout_read);
            close(stdout_write);
            close(stderr_read);
            close(stderr_write);
            return Err(ProcessError::Launch(error));
        }
    };
    // SAFETY: STARTUPINFOEXW is a plain Win32 structure whose unspecified fields must be zero.
    let mut si: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
    si.StartupInfo.dwFlags = 0x100;
    si.StartupInfo.hStdOutput = stdout_write;
    si.StartupInfo.hStdError = stderr_write;
    si.StartupInfo.hStdInput = control
        .as_ref()
        .map_or(ptr::null_mut(), |(_, write)| write.as_raw_handle());
    si.lpAttributeList = attributes.as_mut_ptr().cast();
    let launch_application = host.unwrap_or(&application);
    if let Some(host) = host {
        let child_command = OsString::from_wide(&command[..command.len() - 1]);
        command.clear();
        for value in [
            host.as_os_str(),
            OsStr::new("--stackpad-cargo-terminal-helper"),
            OsStr::new("1"),
            application.as_os_str(),
            child_command.as_os_str(),
        ] {
            if !command.is_empty() {
                command.push(b' ' as u16);
            }
            quote(&mut command, value);
        }
        command.push(0);
    }
    // SAFETY: PROCESS_INFORMATION is an output structure initialized by CreateProcessW.
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: buffers are NUL-terminated and writable where required; handles are inheritable pipe ends.
    let created = unsafe {
        CreateProcessW(
            launch_application
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<_>>()
                .as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            CREATE_SUSPENDED
                | CREATE_UNICODE_ENVIRONMENT
                | if host.is_some() {
                    DETACHED_PROCESS
                } else {
                    CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
                }
                | EXTENDED_STARTUPINFO_PRESENT,
            envblock.as_mut_ptr() as _,
            cwd.as_mut_ptr(),
            &si.StartupInfo,
            &mut pi,
        )
    };
    let creation_error = (created == 0).then(last_launch_error);
    close(stdout_write);
    close(stderr_write);
    let mut control = control.map(|(read, write)| {
        drop(write);
        read
    });
    if let Some(error) = creation_error {
        close(job);
        close(stdout_read);
        close(stderr_read);
        return Err(error);
    }
    // SAFETY: pi handles are valid outputs from successful CreateProcessW.
    let process = unsafe { OwnedHandle::from_raw_handle(pi.hProcess as _) };
    // SAFETY: thread handle is valid output from successful CreateProcessW.
    let thread = unsafe { OwnedHandle::from_raw_handle(pi.hThread as _) };
    // SAFETY: suspended process and job are valid; assignment occurs before resume.
    if assign(pi.hProcess, job) == 0 {
        // SAFETY: GetLastError is captured immediately after the failed assignment callback.
        let assignment_error = unsafe { GetLastError() };
        // SAFETY: pi.hProcess is the live suspended child created above.
        let terminated = unsafe { TerminateProcess(pi.hProcess, 1) };
        let terminate_error = if terminated == 0 {
            // SAFETY: capture the failure from TerminateProcess before waiting.
            Some(unsafe { GetLastError() })
        } else {
            None
        };
        // SAFETY: pi.hProcess remains open and waiting here prevents a child from escaping cleanup.
        let wait = unsafe { WaitForSingleObject(pi.hProcess, u32::MAX) };
        let cleanup_error = if let Some(error) = terminate_error {
            Some(error)
        } else if wait != WAIT_OBJECT_0 {
            // SAFETY: capture the failure from WaitForSingleObject.
            Some(unsafe { GetLastError() })
        } else {
            None
        };
        close(job);
        close(stdout_read);
        close(stderr_read);
        return Err(ProcessError::Launch(std::io::Error::from_raw_os_error(
            cleanup_error.unwrap_or(assignment_error) as i32,
        )));
    }
    let interactive = host.is_some();
    let (readers, completion_events, completion_id) = if let Some((events, id)) = events {
        let mut readers = Vec::new();
        // SAFETY: these pipe handles are transferred once into owned File handles.
        let stdout = File::from(unsafe { OwnedHandle::from_raw_handle(stdout_read as _) });
        // SAFETY: these pipe handles are transferred once into owned File handles.
        let stderr = File::from(unsafe { OwnedHandle::from_raw_handle(stderr_read as _) });
        let stdout_events = events.clone();
        let stdout_id = id.clone();
        let stdout_reader =
            thread::Builder::new()
                .name("stackpad-stdout".into())
                .spawn(move || {
                    stream_pipe(
                        stdout,
                        stdout_events,
                        stdout_id,
                        crate::model::OutputStream::Stdout,
                        interactive,
                    )
                });
        let stdout_reader = match stdout_reader {
            Ok(reader) => reader,
            Err(error) => {
                stop_failed_readers(job, pi.hProcess, Vec::new());
                return Err(ProcessError::Launch(error));
            }
        };
        readers.push(stdout_reader);
        let stderr_events = events.clone();
        let stderr_id = id.clone();
        let stderr_reader =
            thread::Builder::new()
                .name("stackpad-stderr".into())
                .spawn(move || {
                    stream_pipe(
                        stderr,
                        stderr_events,
                        stderr_id,
                        crate::model::OutputStream::Stderr,
                        interactive,
                    )
                });
        match stderr_reader {
            Ok(reader) => readers.push(reader),
            Err(error) => {
                stop_failed_readers(job, pi.hProcess, readers);
                return Err(ProcessError::Launch(error));
            }
        }
        (readers, Some(events), Some(id))
    } else {
        close(stdout_read);
        close(stderr_read);
        (Vec::new(), None, None)
    };
    let readers = Arc::new(ReaderGroup(Mutex::new(readers)));
    // SAFETY: thread is the valid primary thread created suspended above.
    if unsafe { ResumeThread(pi.hThread) } == u32::MAX {
        let error = last_launch_error();
        stop_failed_readers(job, pi.hProcess, take_readers(&readers));
        return Err(error);
    }
    drop(thread);
    let requested_stop = Arc::new(AtomicBool::new(false));
    if let Some(control) = &mut control
        && let Err(error) = handshake(control, &requested_stop)
    {
        stop_failed_readers(job, pi.hProcess, take_readers(&readers));
        return Err(ProcessError::Launch(error));
    }
    let mut monitor_process = ptr::null_mut();
    // SAFETY: duplicate the live process handle for a completion worker with identical access.
    if unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            pi.hProcess,
            GetCurrentProcess(),
            &mut monitor_process,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        let error = last_launch_error();
        stop_failed_readers(job, pi.hProcess, take_readers(&readers));
        return Err(error);
    }
    // SAFETY: DuplicateHandle succeeded and transferred a unique process-handle ownership.
    let monitor_process = unsafe { OwnedHandle::from_raw_handle(monitor_process as _) };
    let mut monitor_job = ptr::null_mut();
    // SAFETY: duplicate the live job handle for a completion worker.
    if unsafe {
        DuplicateHandle(
            GetCurrentProcess(),
            job,
            GetCurrentProcess(),
            &mut monitor_job,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        )
    } == 0
    {
        let error = last_launch_error();
        stop_failed_readers(job, pi.hProcess, take_readers(&readers));
        return Err(error);
    }
    // SAFETY: DuplicateHandle succeeded and transferred unique job-handle ownership.
    let monitor_job = unsafe { OwnedHandle::from_raw_handle(monitor_job as _) };
    let monitor_readers = Arc::clone(&readers);
    let monitor_requested_stop = Arc::clone(&requested_stop);
    let forced_stop = Arc::new(AtomicBool::new(false));
    let monitor_forced_stop = Arc::clone(&forced_stop);
    let report_exit = Arc::new(AtomicBool::new(true));
    let monitor_report_exit = Arc::clone(&report_exit);
    let completion_error: Arc<Mutex<Option<i32>>> = Arc::new(Mutex::new(None));
    let monitor_completion_error = Arc::clone(&completion_error);
    let completion = thread::Builder::new()
        .name("stackpad-process-exit".into())
        .spawn(move || {
            monitor_completion_with_control(
                (monitor_process, monitor_job),
                control,
                monitor_readers,
                completion_events,
                completion_id,
                monitor_requested_stop,
                monitor_forced_stop,
                (monitor_report_exit, monitor_completion_error),
            );
        });
    let completion = match completion {
        Ok(worker) => worker,
        Err(error) => {
            stop_failed_readers(job, pi.hProcess, take_readers(&readers));
            return Err(ProcessError::Launch(error));
        }
    };
    Ok(WindowsRun {
        _process: process,
        // SAFETY: job and pipe handles are valid, uniquely owned handles.
        // SAFETY: these handles are each valid and transferred into unique ownership.
        job: unsafe { OwnedHandle::from_raw_handle(job as _) },
        readers,
        completion: Mutex::new(Some(completion)),
        requested_stop,
        forced_stop,
        report_exit,
        completion_error,
        metrics_sample: Mutex::new(None),
    })
}

fn stop_failed_readers(job: HANDLE, process: HANDLE, readers: Vec<JoinHandle<()>>) {
    // SAFETY: job and process are live handles from this launch; job close enforces kill-on-close.
    unsafe {
        TerminateJobObject(job, 1);
    }
    close(job);
    // SAFETY: process is still owned by the launch; wait until the child can no longer hold pipes.
    unsafe {
        WaitForSingleObject(process, u32::MAX);
    }
    for reader in readers {
        let _ = reader.join();
    }
}

fn control_pipe() -> std::io::Result<(File, File)> {
    let attrs = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    let mut read = ptr::null_mut();
    let mut write = ptr::null_mut();
    // SAFETY: output pointers and attributes are valid.
    if unsafe { CreatePipe(&mut read, &mut write, &attrs, 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: successful CreatePipe returned distinct owned handles.
    let (read, write) = unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) };
    // SAFETY: read is a live owned handle.
    if unsafe { SetHandleInformation(read.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok((read, write))
}

fn handshake(control: &mut File, requested_stop: &AtomicBool) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    for _ in 0..2 {
        loop {
            let mut available = 0;
            // SAFETY: control is a live pipe and available is writable.
            if unsafe {
                PeekNamedPipe(
                    control.as_raw_handle(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut available,
                    ptr::null_mut(),
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error());
            }
            if available >= 5 {
                let mut frame = [0; 5];
                control.read_exact(&mut frame)?;
                let value = u32::from_le_bytes([frame[1], frame[2], frame[3], frame[4]]);
                if frame[0] == 3 && value == 0 {
                    requested_stop.store(true, Ordering::Release);
                    continue;
                }
                if frame[0] == 0 && value == 0 {
                    break;
                }
                return Err(if frame[0] == 1 && value != 0 {
                    std::io::Error::from_raw_os_error(value as i32)
                } else {
                    std::io::Error::other("invalid or failed helper startup frame")
                });
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "helper startup timed out",
                ));
            }
            thread::sleep(Duration::from_millis(10).min(remaining));
        }
    }
    Ok(())
}

fn take_readers(readers: &ReaderGroup) -> Vec<JoinHandle<()>> {
    readers
        .lock()
        .map(|mut readers| std::mem::take(&mut *readers))
        .unwrap_or_default()
}

#[cfg(test)]
fn monitor_completion(
    handles: (OwnedHandle, OwnedHandle),
    readers: Arc<ReaderGroup>,
    events: Option<Sender<ProcessEvent>>,
    instance_id: Option<crate::model::InstanceId>,
    requested_stop: Arc<AtomicBool>,
    forced_stop: Arc<AtomicBool>,
    completion_state: (Arc<AtomicBool>, Arc<Mutex<Option<i32>>>),
) {
    monitor_completion_with_control(
        handles,
        None,
        readers,
        events,
        instance_id,
        requested_stop,
        forced_stop,
        completion_state,
    );
}

#[allow(clippy::too_many_arguments)]
fn monitor_completion_with_control(
    handles: (OwnedHandle, OwnedHandle),
    mut control: Option<File>,
    readers: Arc<ReaderGroup>,
    events: Option<Sender<ProcessEvent>>,
    instance_id: Option<crate::model::InstanceId>,
    requested_stop: Arc<AtomicBool>,
    forced_stop: Arc<AtomicBool>,
    completion_state: (Arc<AtomicBool>, Arc<Mutex<Option<i32>>>),
) {
    let (process, job) = handles;
    let (report_exit, completion_error) = completion_state;
    let handle = process.as_raw_handle() as HANDLE;
    let mut root_code = None;
    if let Some(control) = &mut control {
        let mut deadline = None;
        loop {
            let mut available = 0;
            // SAFETY: control is owned and available points to writable storage.
            let ok = unsafe {
                PeekNamedPipe(
                    control.as_raw_handle(),
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    &mut available,
                    ptr::null_mut(),
                )
            };
            if ok != 0 && available >= 5 {
                let mut frame = [0u8; 5];
                if control.read_exact(&mut frame).is_err() {
                    break;
                }
                let value = u32::from_le_bytes([frame[1], frame[2], frame[3], frame[4]]);
                match (frame[0], value) {
                    (2, code) if root_code.is_none() => {
                        root_code = Some(code);
                        deadline = Some(Instant::now() + Duration::from_millis(500));
                    }
                    (3, 0) => requested_stop.store(true, Ordering::Release),
                    _ => break,
                }
                continue;
            }
            // SAFETY: process is a live owned handle.
            let exited = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
            if exited && ok != 0 {
                // SAFETY: recheck after process exit so a final frame cannot race the first peek.
                let peek = unsafe {
                    PeekNamedPipe(
                        control.as_raw_handle(),
                        ptr::null_mut(),
                        0,
                        ptr::null_mut(),
                        &mut available,
                        ptr::null_mut(),
                    )
                };
                if peek != 0 && available >= 5 {
                    continue;
                }
            }
            if ok == 0 || exited || deadline.is_some_and(|end| Instant::now() >= end) {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        // A root exit, broken protocol, or helper exit must not leave owned descendants.
        // SAFETY: job is a duplicate of this run's job, never a global process target.
        if unsafe { TerminateJobObject(job.as_raw_handle() as HANDLE, 1) } == 0 {
            // SAFETY: immediately capture the termination error.
            if let Ok(mut slot) = completion_error.lock() {
                *slot = Some(unsafe { GetLastError() } as i32);
            }
            return;
        }
    }
    // SAFETY: worker owns a live duplicated handle for the launched process.
    unsafe {
        WaitForSingleObject(handle, u32::MAX);
    }
    let mut failures = 0;
    loop {
        match job_active_processes_handle(job.as_raw_handle() as HANDLE) {
            Ok(0) => break,
            Ok(_) => {
                failures = 0;
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                failures += 1;
                if failures == 5 {
                    // SAFETY: job is the run's owned duplicate; never affect unrelated processes.
                    if unsafe { TerminateJobObject(job.as_raw_handle() as HANDLE, 1) } == 0 {
                        // SAFETY: capture the Win32 error immediately after failed termination.
                        let os_error =
                            std::io::Error::from_raw_os_error(unsafe { GetLastError() } as i32);
                        if let Ok(mut slot) = completion_error.lock() {
                            *slot = Some(os_error.raw_os_error().unwrap_or(1));
                        }
                    } else if let Ok(mut slot) = completion_error.lock() {
                        *slot = Some(match error {
                            ProcessError::Stop(error) => error.raw_os_error().unwrap_or(1),
                            _ => 1,
                        });
                    }
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    let mut code = u32::MAX;
    // SAFETY: handle is live and code is writable output storage.
    unsafe {
        GetExitCodeProcess(handle, &mut code);
    }
    if let Some(root_code) = root_code {
        code = root_code;
    }
    if let Ok(mut readers) = readers.lock() {
        for reader in readers.drain(..) {
            let _ = reader.join();
        }
    }
    if report_exit.load(Ordering::Acquire)
        && completion_error.lock().is_ok_and(|error| error.is_none())
        && let (Some(events), Some(instance_id)) = (events, instance_id)
    {
        let requested = requested_stop.load(Ordering::Acquire);
        let forced = requested && forced_stop.load(Ordering::Acquire);
        let _ = events.send(ProcessEvent::Exited {
            instance_id,
            exit: crate::model::ProcessExit {
                code,
                forced,
                cause: if requested {
                    crate::model::ProcessExitCause::RequestedStop
                } else {
                    crate::model::ProcessExitCause::Unrequested
                },
            },
        });
    }
}

fn stream_pipe(
    mut pipe: File,
    events: Sender<ProcessEvent>,
    id: crate::model::InstanceId,
    stream: crate::model::OutputStream,
    interactive: bool,
) {
    const PREVIEW_LIMIT: usize = 1024;
    const LINE_LIMIT: usize = 2 * 1024 * 1024;
    const OMITTED: &[u8] = b"[output line omitted: exceeds 2 MiB]";
    let mut pending = Vec::new();
    let mut omitted = false;
    let mut preview_len = 0;
    let mut preview_frozen = false;
    let mut buffer = [0; 4096];
    loop {
        match pipe.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => {
                for part in buffer[..count].split_inclusive(|byte| *byte == b'\n') {
                    let newline = part.last() == Some(&b'\n');
                    let bytes = if newline {
                        &part[..part.len() - 1]
                    } else {
                        part
                    };
                    if !omitted {
                        if interactive && pending.len() + bytes.len() > LINE_LIMIT + 1 {
                            pending.clear();
                            omitted = true;
                        } else {
                            pending.extend_from_slice(bytes);
                        }
                    }
                    if newline {
                        if pending.last() == Some(&b'\r') {
                            pending.pop();
                        }
                        if omitted || (interactive && pending.len() > LINE_LIMIT) {
                            send_line(&events, &id, stream, OMITTED);
                        } else {
                            send_line(&events, &id, stream, &pending);
                        }
                        pending.clear();
                        omitted = false;
                        preview_len = 0;
                        preview_frozen = false;
                    }
                }
                if interactive && !omitted && !preview_frozen && !pending.is_empty() {
                    let prefix = &pending[..pending.len().min(PREVIEW_LIMIT)];
                    let mut complete = 0;
                    while complete < prefix.len() {
                        match std::str::from_utf8(&prefix[complete..]) {
                            Ok(_) => {
                                complete = prefix.len();
                            }
                            Err(error) => {
                                complete += error.valid_up_to();
                                if let Some(invalid) = error.error_len() {
                                    complete += invalid;
                                } else {
                                    break;
                                }
                            }
                        }
                    }
                    if complete > 0 && prefix[complete - 1] == b'\r' {
                        complete -= 1;
                    }
                    if complete > preview_len {
                        let _ = events.send(ProcessEvent::LogPreview {
                            instance_id: id.clone(),
                            line: crate::model::LogLine {
                                stream,
                                text: String::from_utf8_lossy(&prefix[..complete]).into_owned(),
                            },
                        });
                        preview_len = complete;
                    }
                    preview_frozen = pending.len() >= PREVIEW_LIMIT;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    if omitted || (interactive && pending.len() > LINE_LIMIT) {
        send_line(&events, &id, stream, OMITTED);
    } else if !pending.is_empty() {
        send_line(&events, &id, stream, &pending);
    }
}

fn send_line(
    events: &Sender<ProcessEvent>,
    id: &crate::model::InstanceId,
    stream: crate::model::OutputStream,
    bytes: &[u8],
) {
    let _ = events.send(ProcessEvent::Line {
        instance_id: id.clone(),
        line: crate::model::LogLine {
            stream,
            text: String::from_utf8_lossy(bytes).into_owned(),
        },
    });
}

fn resolve_executable(
    requested: &OsStr,
    working_dir: &Path,
    environment: &[(OsString, OsString)],
) -> std::io::Result<PathBuf> {
    let requested_path = Path::new(requested);
    let extension = requested_path.extension();
    if extension.is_some_and(|value| value.to_string_lossy().eq_ignore_ascii_case("bat")) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            ".bat launchers are unsupported",
        ));
    }
    let explicit = requested_path.is_absolute()
        || requested
            .to_string_lossy()
            .chars()
            .any(|character| matches!(character, '\\' | '/'));
    if !explicit && requested.to_string_lossy().contains(':') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "drive-relative executable paths are unsupported",
        ));
    }
    let cwd = if working_dir.is_absolute() {
        working_dir.to_path_buf()
    } else {
        std::env::current_dir()?.join(working_dir)
    };
    if explicit {
        let base = if requested_path.is_absolute() {
            requested_path.to_path_buf()
        } else {
            cwd.join(requested_path)
        };
        let candidates = if extension.is_some() {
            vec![base.clone()]
        } else {
            vec![base.with_extension("cmd"), base.with_extension("exe"), base]
        };
        for candidate in candidates {
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    } else {
        let candidates = executable_candidates(requested_path);
        let path = environment
            .iter()
            .find(|(key, _)| key.to_string_lossy().eq_ignore_ascii_case("PATH"))
            .map(|(_, value)| value.as_os_str())
            .unwrap_or_else(|| OsStr::new(""));
        for directory in std::env::split_paths(path) {
            let directory = if directory.is_absolute() {
                directory
            } else if directory.as_os_str().is_empty() {
                cwd.clone()
            } else {
                cwd.join(directory)
            };
            for name in &candidates {
                let candidate = directory.join(name);
                if candidate.is_file() {
                    return Ok(candidate);
                }
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        format!("executable not found: {}", requested.to_string_lossy()),
    ))
}

fn executable_candidates(requested: &Path) -> Vec<OsString> {
    if requested.extension().is_some() {
        return vec![requested.as_os_str().to_os_string()];
    }
    let mut cmd = requested.as_os_str().to_os_string();
    cmd.push(".cmd");
    let mut exe = requested.as_os_str().to_os_string();
    exe.push(".exe");
    vec![cmd, exe, requested.as_os_str().to_os_string()]
}

fn system_cmd() -> std::io::Result<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "SystemRoot is unavailable")
        })?;
    let path = PathBuf::from(root).join("System32").join("cmd.exe");
    if path.is_file() {
        Ok(path)
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "system cmd.exe not found",
        ))
    }
}

fn safe_cmd_argument(value: &OsStr) -> bool {
    !value.encode_wide().any(|unit| {
        unit == 0
            || unit < 32
            || unit == 127
            || matches!(unit, 34 | 37 | 38 | 33 | 40 | 41 | 124 | 60 | 62 | 94)
    })
}

fn quote(out: &mut Vec<u16>, value: &OsStr) {
    let s: Vec<u16> = value.encode_wide().collect();
    out.push(b'"' as u16);
    let mut slashes = 0;
    for c in s {
        if c == b'\\' as u16 {
            slashes += 1;
        } else {
            if c == b'"' as u16 {
                out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
            } else {
                out.extend(std::iter::repeat_n(b'\\' as u16, slashes));
            }
            slashes = 0;
            out.push(c);
        }
    }
    out.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    out.push(b'"' as u16);
}
fn close(handle: HANDLE) {
    if !handle.is_null() {
        // SAFETY: handle is an owned raw handle from a successful Win32 creation call.
        unsafe {
            CloseHandle(handle);
        }
    }
}
fn last_launch_error() -> ProcessError {
    // SAFETY: GetLastError is thread-local and called immediately after failed Win32 operation.
    ProcessError::Launch(std::io::Error::from_raw_os_error(
        unsafe { GetLastError() } as i32
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        os::windows::io::IntoRawHandle,
        time::{Duration, SystemTime, UNIX_EPOCH},
    };
    use windows_sys::Win32::{
        Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle, SetLastError, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, GetCurrentProcess, GetProcessId, TerminateProcess, WaitForSingleObject,
        },
    };

    #[test]
    fn interactive_long_line_has_bounded_previews_and_one_complete_line() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "stackpad-stream-pipe-{}-{unique}",
            std::process::id()
        ));
        let text = "x".repeat(128 * 1024);
        std::fs::write(&path, &text).unwrap();
        let file = File::open(&path).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        stream_pipe(
            file,
            sender,
            crate::model::InstanceId::new("interactive".into()).unwrap(),
            crate::model::OutputStream::Stdout,
            true,
        );
        std::fs::remove_file(path).unwrap();
        let mut previews = Vec::new();
        let mut lines = Vec::new();
        for event in receiver {
            match event {
                ProcessEvent::LogPreview { line, .. } => previews.push(line.text),
                ProcessEvent::Line { line, .. } => lines.push(line.text),
                _ => panic!("unexpected event"),
            }
        }
        assert_eq!(lines, vec![text]);
        assert!(!previews.is_empty());
        assert!(
            previews.len() <= 1024,
            "too many previews: {}",
            previews.len()
        );
        assert!(
            previews.iter().all(|preview| preview.len() <= 1024),
            "preview exceeds 1024 bytes: {}",
            previews.iter().map(String::len).max().unwrap()
        );
        assert!(
            previews.windows(2).all(|pair| pair[0] != pair[1]),
            "repeated identical clipped preview"
        );
    }

    #[test]
    fn assignment_failure_terminates_suspended_child() {
        let helper = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("deps directory")
            .parent()
            .expect("profile directory")
            .join("stackpad-testhelper.exe");
        assert!(
            helper.is_file(),
            "build stackpad-testhelper before this test"
        );
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let cwd = std::env::temp_dir().join(format!(
            "stackpad-assignment-failure-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&cwd).expect("create working directory");
        let instance = Instance {
            id: crate::model::InstanceId::new("assignment-failure".into()).unwrap(),
            name: "assignment failure".into(),
            working_dir: cwd,
            stack: crate::model::DetectedStack::Unknown,
            command: crate::model::Command {
                executable: helper,
                args: vec!["launch-check".into(), "hold".into()],
            },
            flags: Vec::new(),
            environment: BTreeMap::new(),
            manual_url: None,
        };

        let mut retained_process = ptr::null_mut();
        let mut pid = 0;
        let result = launch_with_assignment(&instance, |process, _job| {
            // SAFETY: callback receives the live process handle from successful CreateProcessW.
            pid = unsafe { GetProcessId(process) };
            // SAFETY: duplicate the live process handle into this process with identical rights.
            assert_ne!(
                unsafe {
                    DuplicateHandle(
                        GetCurrentProcess(),
                        process,
                        GetCurrentProcess(),
                        &mut retained_process,
                        0,
                        0,
                        DUPLICATE_SAME_ACCESS,
                    )
                },
                0,
                "retain process handle for post-launch wait"
            );
            // SAFETY: setting the calling thread's last-error value is valid.
            unsafe { SetLastError(1234) };
            0
        });
        assert!(
            result.is_err(),
            "injected assignment failure must fail launch"
        );
        assert_ne!(pid, 0, "capture created process ID");

        assert!(!retained_process.is_null(), "retain process handle");
        // SAFETY: retained_process remains valid; finite timeout bounds termination checking.
        let mut wait = unsafe {
            WaitForSingleObject(retained_process, Duration::from_secs(5).as_millis() as u32)
        };
        if wait != WAIT_OBJECT_0 {
            // SAFETY: retained_process is the created child process, retained by this test.
            unsafe { TerminateProcess(retained_process, 1) };
            // SAFETY: second bounded wait ensures cleanup before closing our retained handle.
            wait = unsafe {
                WaitForSingleObject(retained_process, Duration::from_secs(5).as_millis() as u32)
            };
        }
        // SAFETY: retained_process was duplicated by this test and is closed exactly once.
        unsafe { CloseHandle(retained_process) };
        assert_eq!(
            wait, WAIT_OBJECT_0,
            "failed assignment must terminate child"
        );
    }

    #[test]
    fn completion_monitor_stops_on_permanent_job_accounting_failure() {
        let helper = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("deps directory")
            .parent()
            .expect("profile directory")
            .join("stackpad-testhelper.exe");
        assert!(
            helper.is_file(),
            "build stackpad-testhelper before this test"
        );

        let mut child = std::process::Command::new(helper)
            .args(["exit", "0"])
            .spawn()
            .expect("start exited helper");
        let status = child.wait().expect("wait for helper");
        assert!(status.success(), "helper must exit successfully");
        let process = unsafe { OwnedHandle::from_raw_handle(child.into_raw_handle()) };
        // SAFETY: CreateEventW returns an owned kernel handle; intentionally not a job.
        let event = unsafe { CreateEventW(ptr::null(), 0, 0, ptr::null()) };
        assert!(!event.is_null(), "create wrong-kind accounting handle");
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        let readers = Arc::new(ReaderGroup(Mutex::new(Vec::new())));
        let (events, received) = std::sync::mpsc::channel();
        let _monitor = thread::spawn(move || {
            monitor_completion(
                (process, event),
                readers,
                Some(events),
                Some(crate::model::InstanceId::new("accounting-failure".into()).unwrap()),
                Arc::new(AtomicBool::new(false)),
                Arc::new(AtomicBool::new(false)),
                (Arc::new(AtomicBool::new(true)), Arc::new(Mutex::new(None))),
            )
        });

        assert!(
            matches!(
                received.recv_timeout(Duration::from_secs(2)),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
            ),
            "monitor must disconnect without emitting Exited"
        );
        drop(received);
    }

    #[test]
    fn stop_all_does_not_terminate_previously_stopped_run() {
        let backend = WindowsBackend {
            runs: Arc::new(Mutex::new(HashMap::new())),
        };
        let helper = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("stackpad-testhelper.exe");
        assert!(
            helper.is_file(),
            "build stackpad-testhelper before this test"
        );
        let instance = Instance {
            id: crate::model::InstanceId::new("stop-all-repeat".into()).unwrap(),
            name: "stop all repeat".into(),
            working_dir: std::env::temp_dir(),
            stack: crate::model::DetectedStack::Unknown,
            command: crate::model::Command {
                executable: helper,
                args: vec!["exit".into(), "0".into()],
            },
            flags: Vec::new(),
            environment: BTreeMap::new(),
            manual_url: None,
        };
        let (events, _received) = std::sync::mpsc::channel();
        let token = backend.start(&instance, events).expect("start exit helper");
        backend.stop(&*token).expect("stop completed helper");
        let mut calls = 0;
        backend
            .stop_all_with(|_| {
                calls += 1;
                Ok(())
            })
            .expect("stop_all");
        assert_eq!(calls, 0, "stop_all must skip an already-stopped run");
    }

    #[test]
    fn stop_all_attempts_every_run_outside_registry_lock_and_returns_first_error() {
        let helper = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("deps directory")
            .parent()
            .expect("profile directory")
            .join("stackpad-testhelper.exe");
        assert!(
            helper.is_file(),
            "build stackpad-testhelper before this test"
        );
        let backend = WindowsBackend {
            runs: Arc::new(Mutex::new(HashMap::new())),
        };
        let mut tokens = Vec::new();
        for index in 0..2 {
            let unique = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos();
            let cwd = std::env::temp_dir().join(format!(
                "stackpad-stop-all-{}-{index}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&cwd).expect("create working directory");
            let instance = Instance {
                id: crate::model::InstanceId::new(format!("stop-all-{index}")).unwrap(),
                name: format!("stop all {index}"),
                working_dir: cwd,
                stack: crate::model::DetectedStack::Unknown,
                command: crate::model::Command {
                    executable: helper.clone(),
                    args: vec!["launch-check".into(), "hold".into()],
                },
                flags: Vec::new(),
                environment: BTreeMap::new(),
                manual_url: None,
            };
            let (events, _received) = std::sync::mpsc::channel();
            tokens.push(backend.start(&instance, events).expect("start held helper"));
        }
        let retained_runs = {
            let registry = backend.runs.lock().expect("lock run registry");
            tokens
                .iter()
                .map(|token| {
                    let key = (&**token as *const dyn ProcessHandle as *const ()) as usize;
                    registry
                        .get(&key)
                        .and_then(|(run, _)| run.upgrade())
                        .expect("retain registered run")
                })
                .collect::<Vec<_>>()
        };

        let mut calls = 0;
        let result = backend.stop_all_with(|run| {
            assert!(
                backend.runs.try_lock().is_ok(),
                "registry lock must not be held during termination or reader joins"
            );
            // SAFETY: run.job is a live job owned by this run; terminate it before joining readers.
            assert_ne!(
                unsafe { TerminateJobObject(run.job.as_raw_handle() as HANDLE, 1) },
                0,
                "terminate held helper"
            );
            calls += 1;
            Err(ProcessError::Stop(std::io::Error::other(if calls == 1 {
                "first injected stop error"
            } else {
                "second injected stop error"
            })))
        });
        assert_eq!(
            calls, 2,
            "attempt termination and reader joins for every run"
        );
        for run in &retained_runs {
            assert!(
                run.readers.lock().expect("lock reader list").is_empty(),
                "stop_all_with must join every run's readers"
            );
        }
        match result {
            Err(ProcessError::Stop(error)) => {
                assert_eq!(error.to_string(), "first injected stop error")
            }
            _ => panic!("return the first injected stop error"),
        }
        drop(tokens);
    }

    #[test]
    fn stopping_already_exited_run_preserves_unrequested_exit_cause() {
        let helper = std::env::current_exe()
            .expect("test executable path")
            .parent()
            .expect("deps directory")
            .parent()
            .expect("profile directory")
            .join("stackpad-testhelper.exe");
        assert!(
            helper.is_file(),
            "build stackpad-testhelper before this test"
        );
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let cwd = std::env::temp_dir().join(format!(
            "stackpad-already-exited-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir_all(&cwd).expect("create working directory");
        let instance = Instance {
            id: crate::model::InstanceId::new("already-exited".into()).unwrap(),
            name: "already exited".into(),
            working_dir: cwd,
            stack: crate::model::DetectedStack::Unknown,
            command: crate::model::Command {
                executable: helper,
                args: vec!["exit".into(), "23".into()],
            },
            flags: Vec::new(),
            environment: BTreeMap::new(),
            manual_url: None,
        };
        let (events, received) = std::sync::mpsc::channel();
        let run = launch(&instance, events).expect("launch exit helper");
        // SAFETY: run owns a live process handle; bounded wait observes natural process exit.
        assert_eq!(
            unsafe {
                WaitForSingleObject(
                    run._process.as_raw_handle() as HANDLE,
                    Duration::from_secs(5).as_millis() as u32,
                )
            },
            WAIT_OBJECT_0,
            "helper must exit naturally before stop"
        );

        let mut cleanup_called = false;
        stop_run_with(&run, false, |_run| {
            cleanup_called = true;
            Ok(())
        })
        .expect("cleanup already-exited run");
        assert!(cleanup_called, "stop must still perform cleanup");
        assert!(
            !run.requested_stop.load(Ordering::Acquire),
            "natural exit must not be reclassified as requested stop"
        );

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        match received.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
            Ok(ProcessEvent::Exited { instance_id, exit }) => {
                assert_eq!(instance_id, instance.id);
                assert_eq!(exit.code, 23);
                assert!(!exit.forced);
                assert_eq!(exit.cause, crate::model::ProcessExitCause::Unrequested);
            }
            Ok(ProcessEvent::Line { .. }) => panic!("exit helper emitted unexpected output"),
            Ok(ProcessEvent::LogPreview { line, .. }) => panic!("unexpected preview: {line:?}"),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("natural exit event not received before deadline")
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                panic!("event channel closed before natural exit event")
            }
        }
    }
}
