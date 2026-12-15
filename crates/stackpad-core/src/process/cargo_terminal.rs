use super::ProcessError;
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    marker::PhantomData,
    mem::{size_of, zeroed},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, BorrowedHandle, FromRawHandle, IntoRawHandle, OwnedHandle},
    },
    ptr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicPtr, AtomicU8, Ordering},
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{GetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
    System::{
        Console::{AllocConsole, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler},
        Pipes::{CreatePipe, GetNamedPipeInfo, PIPE_SERVER_END, PIPE_TYPE_MESSAGE},
        Threading::{
            CREATE_SUSPENDED, CreateEventW, CreateProcessW, DeleteProcThreadAttributeList,
            EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, GetStartupInfoW,
            InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
            SetEvent, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
        },
    },
};

// Private v1 protocol, arguments after argv[0]: discriminator, "1", resolved
// application path, complete command line. STARTF_USESTDHANDLES supplies ready,
// stdout and stderr CreatePipe write handles as hStdInput, hStdOutput, hStdError.
// The parent starts detached, with exactly these three inheritable handles and the
// intended environment and working directory. Control frames are five bytes:
// 0 + zero u32 LE = success, 1 + Win32 error u32 LE = failure (0 if unavailable),
// 2 + child exit code u32 LE = root exited. Parent requires two success frames:
// preflight (child suspended), then resume result. Failure can replace either.
// Root exit is sent before waiting for output EOF. EOF, malformed/missing frames,
// or any startup failure requires the parent to terminate its entire owned job;
// helper cleanup alone cannot terminate descendants. Only parent owns the job.
// Input echo is console-managed and is not captured in the output pipes.
// Original startup handles stay open until helper exit, so output EOF alone is
// not a root-exit signal. The parent must observe the root-exit control frame.
pub fn run_cargo_terminal_helper(args: &[OsString]) -> Result<Option<u32>, ProcessError> {
    if args
        .first()
        .is_none_or(|arg| arg != "--stackpad-cargo-terminal-helper")
    {
        return Ok(None);
    }
    run(args).map(Some).map_err(ProcessError::Launch)
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "invalid cargo terminal helper protocol",
    )
}

fn run(args: &[OsString]) -> io::Result<u32> {
    if args.len() != 4 || args[1] != "1" || args[2].is_empty() || args[3].is_empty() {
        return Err(invalid());
    }
    // SAFETY: zero is valid initialization; GetStartupInfoW fills the structure.
    let mut startup: STARTUPINFOW = unsafe { zeroed() };
    // SAFETY: startup points to writable storage for the process startup information.
    unsafe { GetStartupInfoW(&mut startup) };
    if startup.dwFlags & STARTF_USESTDHANDLES == 0 {
        return Err(invalid());
    }
    let handles = [startup.hStdInput, startup.hStdOutput, startup.hStdError];
    if handles[0] == handles[1] || handles[0] == handles[2] || handles[1] == handles[2] {
        return Err(invalid());
    }
    for handle in handles {
        let mut flags = 0;
        // SAFETY: both functions validate the borrowed handle; flags is writable.
        if unsafe { GetFileType(handle) } != FILE_TYPE_PIPE
            || unsafe { GetHandleInformation(handle, &mut flags) } == 0
            || flags & HANDLE_FLAG_INHERIT == 0
        {
            return Err(invalid());
        }
        let mut pipe_flags = 0;
        // SAFETY: handle was validated as a pipe; optional outputs may be null.
        if unsafe {
            GetNamedPipeInfo(
                handle,
                &mut pipe_flags,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if pipe_flags & (PIPE_SERVER_END | PIPE_TYPE_MESSAGE) != 0 {
            return Err(invalid());
        }
    }
    // SAFETY: validated startup handles remain live for the process lifetime;
    // cloning creates independent, non-inheritable owned handles.
    let duplicate = |handle: HANDLE| {
        unsafe { BorrowedHandle::borrow_raw(handle) }
            .try_clone_to_owned()
            .map(File::from)
    };
    let ready = Arc::new(Mutex::new(duplicate(handles[0])?));
    let out = duplicate(handles[1])?;
    let err = duplicate(handles[2])?;
    let mut stage = 0;
    let mut handler_installed = false;
    let result = launch(
        &args[2],
        &args[3],
        out,
        err,
        Arc::clone(&ready),
        &mut stage,
        &mut handler_installed,
    );
    if let Err(error) = &result
        && stage < 2
    {
        let _ = frame(&ready, 1, error.raw_os_error().unwrap_or(0) as u32);
    }
    if handler_installed {
        if stage >= 2 {
            wait_for_close_observation();
        }
        if CLOSE_ORDER.finish() {
            wait_for_close_ack();
        }
    }
    result
}

fn frame(control: &Mutex<File>, kind: u8, value: u32) -> io::Result<()> {
    let mut message = [0u8; 5];
    message[0] = kind;
    message[1..].copy_from_slice(&value.to_le_bytes());
    control
        .lock()
        .map_err(|_| io::Error::other("control lock poisoned"))?
        .write_all(&message)
}

static CLOSE_EVENT: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static CLOSE_ACK: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(ptr::null_mut());
static CLOSE_ORDER: CloseOrder = CloseOrder::new();
const CLOSE_CALLBACK_DRAIN_MS: u32 = 400;

struct CloseOrder(AtomicU8);

impl CloseOrder {
    const fn new() -> Self {
        Self(AtomicU8::new(0))
    }

    fn request(&self) -> bool {
        self.0
            .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn finish(&self) -> bool {
        self.0.fetch_or(2, Ordering::AcqRel) & 1 != 0
    }
}

fn wait_for_close_ack() {
    let ack = CLOSE_ACK.load(Ordering::Acquire);
    if !ack.is_null() {
        // SAFETY: published event remains valid until helper process exit.
        unsafe { WaitForSingleObject(ack, 2000) };
    }
}

fn wait_for_close_observation() {
    let event = CLOSE_EVENT.load(Ordering::Acquire);
    if !event.is_null() {
        // The parent allows 500 ms after the root-exit frame for owned-job drain.
        // Leave margin for the monitor to receive a close frame before it drains the job.
        // SAFETY: the event remains valid for the helper process lifetime.
        unsafe { WaitForSingleObject(event, CLOSE_CALLBACK_DRAIN_MS) };
    }
}

unsafe extern "system" fn console_close(kind: u32) -> i32 {
    if kind != CTRL_CLOSE_EVENT {
        return 0;
    }
    if CLOSE_ORDER.request() {
        let event = CLOSE_EVENT.load(Ordering::Acquire);
        // SAFETY: handler is registered only after the event is published and retained.
        unsafe { SetEvent(event) };
    }
    if CLOSE_ORDER.0.load(Ordering::Acquire) & 1 != 0 {
        wait_for_close_ack();
    }
    1
}

fn install_close_handler(control: Arc<Mutex<File>>) -> io::Result<()> {
    // SAFETY: unnamed events are private to this helper and intentionally live until process exit.
    let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if event.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateEventW returned a unique owned handle.
    let event = unsafe { OwnedHandle::from_raw_handle(event) };
    // SAFETY: same private lifetime as the close event.
    let ack = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if ack.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateEventW returned a unique owned handle.
    let ack = unsafe { OwnedHandle::from_raw_handle(ack) };
    CLOSE_EVENT.store(event.as_raw_handle(), Ordering::Release);
    CLOSE_ACK.store(ack.as_raw_handle(), Ordering::Release);
    if let Err(error) = thread::Builder::new()
        .name("stackpad-console-close".into())
        .spawn(move || {
            let event = CLOSE_EVENT.load(Ordering::Acquire);
            let ack = CLOSE_ACK.load(Ordering::Acquire);
            // SAFETY: both events remain valid for the helper process lifetime.
            if unsafe { WaitForSingleObject(event, u32::MAX) } == 0 {
                let _ = frame(&control, 3, 0);
                // SAFETY: ack remains valid for the helper process lifetime.
                unsafe { SetEvent(ack) };
            }
        })
    {
        CLOSE_EVENT.store(ptr::null_mut(), Ordering::Release);
        CLOSE_ACK.store(ptr::null_mut(), Ordering::Release);
        return Err(error);
    }
    // The notifier and callback may run until process exit; never close their handles.
    let _ = event.into_raw_handle();
    let _ = ack.into_raw_handle();
    // SAFETY: callback uses only process-lifetime events and bounded waiting.
    if unsafe { SetConsoleCtrlHandler(Some(console_close), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn wide(value: &OsString) -> io::Result<Vec<u16>> {
    let mut value: Vec<u16> = value.encode_wide().collect();
    if value.contains(&0) {
        return Err(invalid());
    }
    value.push(0);
    Ok(value)
}

fn pipe() -> io::Result<(File, File)> {
    let mut read = ptr::null_mut();
    let mut write = ptr::null_mut();
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: ptr::null_mut(),
        bInheritHandle: 1,
    };
    // SAFETY: output pointers and security attributes are valid.
    if unsafe { CreatePipe(&mut read, &mut write, &attributes, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreatePipe returned distinct owned handles.
    let (read, write) = unsafe { (File::from_raw_handle(read), File::from_raw_handle(write)) };
    // SAFETY: read is a valid owned handle; only the write end may be inherited.
    if unsafe { SetHandleInformation(read.as_raw_handle(), HANDLE_FLAG_INHERIT, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((read, write))
}

pub(super) struct Attributes<'a>(Vec<usize>, PhantomData<&'a [HANDLE]>);

impl<'a> Attributes<'a> {
    pub(super) fn new(handles: &'a [HANDLE]) -> io::Result<Self> {
        let mut attributes = Self::with_capacity(1)?;
        // SAFETY: HANDLE_LIST takes an array of handles; callers keep them open through launch.
        unsafe { attributes.set_handles(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, handles)? };
        Ok(attributes)
    }

    pub(super) fn with_capacity(count: u32) -> io::Result<Self> {
        let mut bytes = 0usize;
        // SAFETY: null list queries the required allocation size.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        // SAFETY: storage is aligned and contains at least the requested bytes.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(storage, PhantomData))
    }

    /// # Safety
    /// The attribute must accept the supplied handle layout; handles must stay live through launch.
    pub(super) unsafe fn set_handles(
        &mut self,
        attribute: u32,
        handles: &'a [HANDLE],
    ) -> io::Result<()> {
        // SAFETY: the list is initialized, the slice outlives it, and the caller checks the layout.
        if unsafe {
            UpdateProcThreadAttribute(
                self.0.as_mut_ptr().cast(),
                0,
                attribute as usize,
                handles.as_ptr().cast(),
                std::mem::size_of_val(handles),
                ptr::null_mut(),
                ptr::null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub(super) fn as_mut_ptr(&mut self) -> *mut std::ffi::c_void {
        self.0.as_mut_ptr().cast()
    }
}

struct ChildGuard {
    process: File,
    running: bool,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if self.running {
            // SAFETY: this owns the process handle; cleanup wait is bounded.
            unsafe {
                TerminateProcess(self.process.as_raw_handle(), 1);
                WaitForSingleObject(self.process.as_raw_handle(), 1000);
            }
        }
    }
}

impl Drop for Attributes<'_> {
    fn drop(&mut self) {
        // SAFETY: this list was successfully initialized and remains allocated.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

fn launch(
    application: &OsString,
    command: &OsString,
    out: File,
    err: File,
    ready: Arc<Mutex<File>>,
    stage: &mut u8,
    handler_installed: &mut bool,
) -> io::Result<u32> {
    let application = wide(application)?;
    let mut command = wide(command)?;
    // SAFETY: helper is launched detached and owns its new console.
    if unsafe { AllocConsole() } == 0 {
        return Err(io::Error::last_os_error());
    }
    install_close_handler(Arc::clone(&ready))?;
    *handler_installed = true;
    let input = OpenOptions::new()
        .read(true)
        .write(true)
        .open(r"\\.\CONIN$")?;
    let console = Arc::new(Mutex::new(
        OpenOptions::new().write(true).open(r"\\.\CONOUT$")?,
    ));
    // SAFETY: input is a valid owned console handle.
    if unsafe {
        SetHandleInformation(
            input.as_raw_handle(),
            HANDLE_FLAG_INHERIT,
            HANDLE_FLAG_INHERIT,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let (out_read, out_write) = pipe()?;
    let (err_read, err_write) = pipe()?;
    let inherited = [
        input.as_raw_handle(),
        out_write.as_raw_handle(),
        err_write.as_raw_handle(),
    ];
    let mut attributes = Attributes::new(&inherited)?;
    // SAFETY: zero is valid initialization for these Win32 output structures.
    let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[2];
    startup.lpAttributeList = attributes.as_mut_ptr().cast();
    // SAFETY: zero is valid initialization for the process output structure.
    let mut process: PROCESS_INFORMATION = unsafe { zeroed() };
    // SAFETY: all pointers and the explicit handle allowlist remain valid for the call.
    if unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED,
            ptr::null(),
            ptr::null(),
            &startup.StartupInfo,
            &mut process,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful CreateProcessW returned owned process and thread handles.
    let mut process_handle = ChildGuard {
        // SAFETY: successful CreateProcessW returned an owned process handle.
        process: unsafe { File::from_raw_handle(process.hProcess) },
        running: true,
    };
    // SAFETY: the thread handle is distinct and owned.
    let thread_handle = unsafe { File::from_raw_handle(process.hThread) };
    drop((input, out_write, err_write, attributes));
    let console_out = Arc::clone(&console);
    let stdout = thread::Builder::new().spawn(move || tee(out_read, console_out, out))?;
    let stderr = thread::Builder::new().spawn(move || tee(err_read, console, err))?;
    frame(&ready, 0, 0)?;
    *stage = 1;
    // SAFETY: this is the live primary thread of the suspended child.
    if unsafe { ResumeThread(thread_handle.as_raw_handle()) } == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    drop(thread_handle);
    frame(&ready, 0, 0)?;
    *stage = 2;
    // SAFETY: process handle remains owned and live until after the wait.
    if unsafe { WaitForSingleObject(process_handle.process.as_raw_handle(), u32::MAX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut code = 0;
    // SAFETY: process handle and output pointer are valid.
    if unsafe { GetExitCodeProcess(process_handle.process.as_raw_handle(), &mut code) } == 0 {
        return Err(io::Error::last_os_error());
    }
    process_handle.running = false;
    frame(&ready, 2, code)?;
    stdout
        .join()
        .map_err(|_| io::Error::other("stdout reader panicked"))??;
    stderr
        .join()
        .map_err(|_| io::Error::other("stderr reader panicked"))??;
    Ok(code)
}

fn tee(mut source: File, console: Arc<Mutex<File>>, mut destination: File) -> io::Result<()> {
    let mut buffer = [0u8; 8192];
    let mut failure = None;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            return failure.map_or(Ok(()), Err);
        }
        let console_result = console
            .lock()
            .map_err(|_| io::Error::other("console lock poisoned"))
            .and_then(|mut console| console.write_all(&buffer[..count]));
        for result in [console_result, destination.write_all(&buffer[..count])] {
            if let Err(error) = result {
                failure.get_or_insert(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CloseOrder;

    #[test]
    fn close_order_request_before_finish_waits_for_notifier() {
        let order = CloseOrder::new();
        assert!(order.request());
        assert!(!order.request());
        assert!(order.finish());
        assert!(!order.request());
    }

    #[test]
    fn close_order_finish_before_request_does_not_wait() {
        let order = CloseOrder::new();
        assert!(!order.finish());
        assert!(!order.request());
    }
}
