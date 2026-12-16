use std::process;

fn invalid() -> ! {
    eprintln!("testhelper: invalid command or arguments");
    process::exit(2);
}

fn package_command(args: &[String]) -> i32 {
    use std::io::Write;
    use std::time::{Duration, Instant};

    if args.len() != 4 || args[2] != "run" || args[3] != "dev" {
        eprintln!("testhelper: invalid package command arguments");
        return 2;
    }

    let cwd = match std::env::current_dir() {
        Ok(path) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned()),
        Err(_) => None,
    };
    let Some(cwd) = cwd.filter(|name| name == "frontend" || name == "backend") else {
        eprintln!("testhelper: unexpected package working directory");
        return 2;
    };

    if !std::path::Path::new("skip-peer-wait").exists() {
        let peer = if cwd == "frontend" {
            "backend"
        } else {
            "frontend"
        };
        if std::fs::File::create("ready").is_err() {
            return 2;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !std::path::Path::new("..").join(peer).join("ready").exists() {
            if Instant::now() >= deadline {
                eprintln!("testhelper: timed out waiting for {peer}");
                return 2;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    println!("draft={cwd} cwd={cwd}");
    println!("{cwd} package stdout");
    eprintln!("{cwd} package stderr");

    #[cfg(windows)]
    if std::path::Path::new("hold").exists() {
        let Ok(mut pid) = std::fs::File::create("worker.pid") else {
            return 2;
        };
        if write!(pid, "{}", process::id()).is_err() {
            return 2;
        }
        println!("held");
        if std::io::stdout().flush().is_err() {
            return 2;
        }
        while std::path::Path::new("hold").exists() {
            std::thread::sleep(Duration::from_millis(1));
        }
        return 0;
    }

    let code = std::fs::read_to_string("exit-code")
        .ok()
        .and_then(|marker| marker.split_whitespace().next()?.parse::<i32>().ok());
    match code {
        Some(code @ 0..=255) => code,
        _ => {
            eprintln!("testhelper: missing or invalid exit-code marker");
            2
        }
    }
}

fn launch_check(expected_value: &str) -> std::io::Result<()> {
    use std::io::IsTerminal;
    #[cfg(windows)]
    use std::os::windows::ffi::OsStrExt;

    let cwd = std::env::current_dir()?;
    let mut encoded: Vec<u16> = cwd.as_os_str().encode_wide().collect();
    if encoded.get(1) == Some(&(b':' as u16)) {
        encoded.splice(
            0..0,
            [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16],
        );
    } else if encoded.starts_with(&[b'\\' as u16, b'\\' as u16]) {
        encoded.splice(
            0..2,
            [
                b'\\' as u16,
                b'\\' as u16,
                b'?' as u16,
                b'\\' as u16,
                b'U' as u16,
                b'N' as u16,
                b'C' as u16,
                b'\\' as u16,
            ],
        );
    }
    let length = u32::try_from(encoded.len())
        .map_err(|_| std::io::Error::other("working directory too long"))?;
    let mut marker = Vec::with_capacity(4 + (encoded.len() + 1) * 2 + 20);
    marker.extend_from_slice(&length.to_le_bytes());
    for unit in encoded.iter().copied().chain(std::iter::once(0)) {
        marker.extend_from_slice(&unit.to_le_bytes());
    }
    marker.extend_from_slice(&std::process::id().to_le_bytes());

    #[cfg(windows)]
    let distinct_handles = {
        use std::os::windows::io::AsRawHandle;
        (std::io::stdout().as_raw_handle() != std::io::stderr().as_raw_handle()) as u32
    };
    #[cfg(not(windows))]
    let distinct_handles = 1;

    let flags = [
        (!std::io::stdout().is_terminal()) as u32,
        (!std::io::stderr().is_terminal()) as u32,
        distinct_handles,
        (std::env::var_os("STACKPAD_PROCESS_TEST_VALUE").as_deref()
            == Some(std::ffi::OsStr::new(expected_value))
            && std::env::var_os("STACKPAD_PRESERVE_TEST_VALUE").as_deref()
                == Some(std::ffi::OsStr::new("preserved-value"))) as u32,
    ];
    for flag in flags {
        marker.extend_from_slice(&flag.to_le_bytes());
    }

    let mut file = std::fs::File::create("launch.marker.tmp")?;
    use std::io::Write;
    file.write_all(&marker)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename("launch.marker.tmp", "launch.marker")
}

#[cfg(windows)]
static COOPERATIVE_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
static QUICK_STOP_EVENT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
#[cfg(windows)]
static QUICK_STOP_CALLBACKS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(windows)]
static DESCENDANT_ACK_EVENT: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
#[cfg(windows)]
static DESCENDANT_RELEASE_EVENT: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
#[cfg(windows)]
static DESCENDANT_DONE_EVENT: std::sync::atomic::AtomicIsize =
    std::sync::atomic::AtomicIsize::new(0);
#[cfg(windows)]
static DESCENDANT_CALLBACKS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(windows)]
unsafe extern "system" fn on_quick_stop(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;
    QUICK_STOP_CALLBACKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if event != CTRL_BREAK_EVENT {
        QUICK_STOP_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return 0;
    }
    let handle = QUICK_STOP_EVENT.load(std::sync::atomic::Ordering::SeqCst) as *mut _;
    // SAFETY: handle is a live event handle until this handler is unregistered.
    let result = unsafe { windows_sys::Win32::System::Threading::SetEvent(handle) };
    QUICK_STOP_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    result
}

#[cfg(windows)]
unsafe extern "system" fn on_graceful_descendant_stop(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;
    DESCENDANT_CALLBACKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if event != CTRL_BREAK_EVENT {
        DESCENDANT_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return 0;
    }
    let ack = DESCENDANT_ACK_EVENT.load(std::sync::atomic::Ordering::SeqCst) as *mut _;
    let done = DESCENDANT_DONE_EVENT.load(std::sync::atomic::Ordering::SeqCst) as *mut _;
    // SAFETY: both handles remain owned by the descendant until its handler is unregistered.
    if unsafe { windows_sys::Win32::System::Threading::SetEvent(ack) } == 0 {
        DESCENDANT_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return 0;
    }
    let release =
        DESCENDANT_RELEASE_EVENT.load(std::sync::atomic::Ordering::SeqCst) as *mut std::ffi::c_void;
    if release.is_null() {
        std::thread::sleep(std::time::Duration::from_millis(100));
    } else {
        // SAFETY: release remains owned by the descendant until its handler is unregistered.
        if unsafe {
            windows_sys::Win32::System::Threading::WaitForSingleObject(
                release,
                windows_sys::Win32::System::Threading::INFINITE,
            )
        } != windows_sys::Win32::Foundation::WAIT_OBJECT_0
        {
            DESCENDANT_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return 0;
        }
    }
    // SAFETY: done remains owned until the handler is unregistered.
    let result = unsafe { windows_sys::Win32::System::Threading::SetEvent(done) };
    DESCENDANT_CALLBACKS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    result
}

#[cfg(windows)]
fn wait_for_callbacks(callbacks: &std::sync::atomic::AtomicUsize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while callbacks.load(std::sync::atomic::Ordering::SeqCst) != 0 {
        if std::time::Instant::now() >= deadline {
            process::exit(1);
        }
        std::thread::yield_now();
    }
}

#[cfg(windows)]
fn quick_stop_with_grandchild(root_first: bool) -> std::io::Result<i32> {
    use std::io::Write;
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use std::process::Stdio;
    use windows_sys::Win32::Foundation::{
        HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Console::{
        AllocConsole, GetConsoleProcessList, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        SetConsoleCtrlHandler,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};

    let pid = process::id();
    if root_first {
        for std_handle in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: these are the inherited stdout/stderr handles supplied by the process host.
            let handle = unsafe { GetStdHandle(std_handle) };
            if handle.is_null() {
                continue;
            }
            // SAFETY: modifies only the inherit flag on a valid standard pipe handle.
            if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let mut console_processes = [0];
        // SAFETY: console_processes is writable for its one-element capacity.
        if unsafe { GetConsoleProcessList(console_processes.as_mut_ptr(), 1) } == 0 {
            // SAFETY: AllocConsole has no pointer arguments or preconditions beyond process state.
            if unsafe { AllocConsole() } == 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
    }
    let event_name = |kind: &str| {
        format!("Local\\StackPad-6-3-{kind}-{pid}\0")
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let create = |name: &[u16]| -> std::io::Result<OwnedHandle> {
        // SAFETY: name is nul-terminated; default security attributes and manual-reset event are valid.
        let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: CreateEventW returned a new owned kernel handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    };
    let ready = create(&event_name("ready"))?;
    let ack = create(&event_name("ack"))?;
    let _done = create(&event_name("done"))?;
    let _release = root_first
        .then(|| create(&event_name("release")))
        .transpose()?;
    let stop = create(&[0])?;
    QUICK_STOP_EVENT.store(
        std::os::windows::io::AsRawHandle::as_raw_handle(&stop) as isize,
        std::sync::atomic::Ordering::SeqCst,
    );
    // SAFETY: callback has system ABI and static lifetime.
    if unsafe { SetConsoleCtrlHandler(Some(on_quick_stop), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let spawned = (|| -> std::io::Result<process::Child> {
        let mut command = process::Command::new(std::env::current_exe()?);
        command.arg("--graceful-descendant").arg(pid.to_string());
        if root_first {
            command.arg("root-first");
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    })();
    let mut child = match spawned {
        Ok(child) => child,
        Err(error) => {
            // SAFETY: unregisters the callback registered above.
            if unsafe { SetConsoleCtrlHandler(Some(on_quick_stop), 0) } == 0 {
                process::exit(1);
            }
            wait_for_callbacks(&QUICK_STOP_CALLBACKS);
            QUICK_STOP_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
            return Err(error);
        }
    };
    // Ensure every subsequent error terminates and reaps the child.
    let setup = (|| -> std::io::Result<()> {
        // SAFETY: ready is a live event handle; bounded wait avoids an unresponsive helper hang.
        if unsafe {
            WaitForSingleObject(
                std::os::windows::io::AsRawHandle::as_raw_handle(&ready) as _,
                5000,
            )
        } != WAIT_OBJECT_0
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "descendant did not become ready",
            ));
        }
        let mut stdout = std::io::stdout().lock();
        if root_first {
            writeln!(stdout, "{pid}")?;
        }
        writeln!(stdout, "{}", child.id())?;
        stdout.flush()?;
        // Keep ack alive alongside ready/done through targeted stop.
        let _ = &ack;
        // SAFETY: stop is live and waits until Ctrl+Break callback signals it.
        if unsafe {
            WaitForSingleObject(
                std::os::windows::io::AsRawHandle::as_raw_handle(&stop) as _,
                INFINITE,
            )
        } != WAIT_OBJECT_0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    })();
    if let Err(error) = setup {
        let _ = child.kill();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                _ => process::exit(1),
            }
        }
        // SAFETY: unregisters callback before dropping its event handle.
        if unsafe { SetConsoleCtrlHandler(Some(on_quick_stop), 0) } == 0 {
            process::exit(1);
        }
        wait_for_callbacks(&QUICK_STOP_CALLBACKS);
        QUICK_STOP_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
        return Err(error);
    }
    // SAFETY: unregisters callback before dropping its event handle.
    if unsafe { SetConsoleCtrlHandler(Some(on_quick_stop), 0) } == 0 {
        process::exit(1);
    }
    wait_for_callbacks(&QUICK_STOP_CALLBACKS);
    QUICK_STOP_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
    if root_first {
        // Wait for the descendant to acknowledge Ctrl+Break, then exit while it remains gated.
        if unsafe {
            WaitForSingleObject(
                std::os::windows::io::AsRawHandle::as_raw_handle(&ack) as _,
                INFINITE,
            )
        } != WAIT_OBJECT_0
        {
            return Err(std::io::Error::last_os_error());
        }
    } else {
        let _ = child.wait()?;
    }
    Ok(37)
}

#[cfg(windows)]
fn graceful_descendant(parent_pid: &str, root_first: bool) -> std::io::Result<i32> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    use windows_sys::Win32::System::Threading::{
        CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, WaitForSingleObject,
    };
    const SYNCHRONIZE_ACCESS: u32 = 0x0010_0000; // Win32 SYNCHRONIZE event access right.
    let pid = parent_pid
        .parse::<u32>()
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid parent pid"))?;
    let name = |kind: &str| {
        format!("Local\\StackPad-6-3-{kind}-{pid}\0")
            .encode_utf16()
            .collect::<Vec<_>>()
    };
    let open = |kind: &str, access| -> std::io::Result<OwnedHandle> {
        // SAFETY: name is nul-terminated and access requests only the rights used by the caller.
        let handle = unsafe { OpenEventW(access, 0, name(kind).as_ptr()) };
        if handle.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: OpenEventW returned an owned kernel handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    };
    let ack = open("ack", EVENT_MODIFY_STATE)?;
    let release = root_first
        .then(|| open("release", SYNCHRONIZE_ACCESS))
        .transpose()?;
    // SAFETY: name is nul-terminated; creates/opens a manual-reset event.
    let done_raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, name("done").as_ptr()) };
    if done_raw.is_null() {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: CreateEventW returned an owned kernel handle.
    let done = unsafe { OwnedHandle::from_raw_handle(done_raw) };
    DESCENDANT_ACK_EVENT.store(
        std::os::windows::io::AsRawHandle::as_raw_handle(&ack) as isize,
        std::sync::atomic::Ordering::SeqCst,
    );
    DESCENDANT_RELEASE_EVENT.store(
        release
            .as_ref()
            .map(|handle| std::os::windows::io::AsRawHandle::as_raw_handle(handle) as isize)
            .unwrap_or(0),
        std::sync::atomic::Ordering::SeqCst,
    );
    DESCENDANT_DONE_EVENT.store(
        std::os::windows::io::AsRawHandle::as_raw_handle(&done) as isize,
        std::sync::atomic::Ordering::SeqCst,
    );
    // SAFETY: callback has system ABI and static lifetime.
    if unsafe { SetConsoleCtrlHandler(Some(on_graceful_descendant_stop), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let result = (|| -> std::io::Result<()> {
        let ready = open("ready", EVENT_MODIFY_STATE)?;
        // SAFETY: ready is a live event handle.
        if unsafe {
            windows_sys::Win32::System::Threading::SetEvent(
                std::os::windows::io::AsRawHandle::as_raw_handle(&ready) as _,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: done remains live until after wait.
        if unsafe {
            WaitForSingleObject(
                std::os::windows::io::AsRawHandle::as_raw_handle(&done) as _,
                INFINITE,
            )
        } != WAIT_OBJECT_0
        {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    })();
    // SAFETY: unregister callback before dropping referenced handles.
    if unsafe { SetConsoleCtrlHandler(Some(on_graceful_descendant_stop), 0) } == 0 {
        process::exit(1);
    }
    wait_for_callbacks(&DESCENDANT_CALLBACKS);
    DESCENDANT_ACK_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
    DESCENDANT_RELEASE_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
    DESCENDANT_DONE_EVENT.store(0, std::sync::atomic::Ordering::SeqCst);
    result?;
    Ok(49)
}

#[cfg(windows)]
fn console_cooperative_stop(ready_path: &str, ack_path: &str) -> std::io::Result<i32> {
    use std::{
        sync::atomic::Ordering,
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::Console::{
        AllocConsole, GetConsoleProcessList, SetConsoleCtrlHandler,
    };

    let mut process_ids = [0];
    // SAFETY: process_ids is writable for the one-element capacity.
    if unsafe { GetConsoleProcessList(process_ids.as_mut_ptr(), process_ids.len() as u32) } == 0 {
        // SAFETY: AllocConsole has no pointer arguments or preconditions beyond process state.
        if unsafe { AllocConsole() } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    COOPERATIVE_STOP.store(false, Ordering::SeqCst);
    // SAFETY: callback has the required system ABI and static lifetime.
    if unsafe { SetConsoleCtrlHandler(Some(on_cooperative_stop), 1) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let result = (|| -> std::io::Result<i32> {
        std::fs::write(ready_path, process::id().to_string())?;
        let deadline = Instant::now() + Duration::from_secs(30);
        while !COOPERATIVE_STOP.load(Ordering::SeqCst) {
            if Instant::now() >= deadline {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "console stop was not received",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
        std::fs::write(ack_path, "ack")?;
        Ok(37)
    })();
    // SAFETY: removes the callback registered above.
    let removed = unsafe { SetConsoleCtrlHandler(Some(on_cooperative_stop), 0) } != 0;
    if !removed {
        return Err(std::io::Error::last_os_error());
    }
    result
}

#[cfg(windows)]
unsafe extern "system" fn on_cooperative_stop(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;

    if event != CTRL_BREAK_EVENT {
        return 0;
    }
    COOPERATIVE_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    1
}

#[cfg(windows)]
unsafe extern "system" fn on_console_event(event: u32) -> i32 {
    use windows_sys::Win32::System::Console::CTRL_BREAK_EVENT;

    if event != CTRL_BREAK_EVENT {
        return 0;
    }
    use std::io::Write;
    let stdout = std::io::stdout();
    let mut stdout = stdout.lock();
    if writeln!(stdout, "ack").is_err() || stdout.flush().is_err() {
        return 0;
    }
    1
}

#[cfg(windows)]
fn relay_origin_echo(marker: &str, release: &str, family: Option<&str>) -> std::io::Result<()> {
    use std::{
        io::{self, Read, Write},
        net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, SocketAddrV6, TcpListener},
        path::Path,
        thread,
        time::{Duration, Instant},
    };

    let origin = match family {
        Some("ipv6") => SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::LOCALHOST, 0, 0, 0)),
        _ => SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)),
    };
    let listener = TcpListener::bind(origin)?;
    listener.set_nonblocking(true)?;
    println!(
        "relay-origin-ready {} {}",
        process::id(),
        listener.local_addr()?
    );
    io::stdout().flush()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::park_timeout(Duration::from_millis(1));
            }
            Err(error) => return Err(error),
        }
    };
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut request = vec![0; marker.len()];
    stream.read_exact(&mut request)?;
    if request != marker.as_bytes() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.write_all(&request)?;
    if stream.read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    drop(stream);
    let release = Path::new(release);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !release.try_exists()? {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::park_timeout(Duration::from_millis(1));
    }
    drop(listener);
    println!("relay-origin-released {}", process::id());
    io::stdout().flush()?;

    // Keep this child alive for the foreign rebind and the test's explicit job stop.
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        thread::park_timeout(remaining);
    }
    Ok(())
}

#[cfg(windows)]
fn provider_workspace_probe(cwd: &str, config: &str) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;

    let workspace = Path::new(cwd);
    if std::env::current_dir()?.canonicalize()? != workspace.canonicalize()?
        || workspace.join("cloudflared.yml").as_os_str() != OsStr::new(config)
        || std::env::var_os("HOME").as_deref() != Some(workspace.as_os_str())
        || std::env::var_os("TEMP").as_deref() != Some(workspace.as_os_str())
        || std::env::var_os("PATH").is_some()
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    let mut contents = String::new();
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(config)?
        .read_to_string(&mut contents)?;
    if contents.trim() != "{}" {
        return Err(io::ErrorKind::InvalidData.into());
    }
    io::stdout().write_all(b"provider-workspace-ok\n")
}

#[cfg(windows)]
fn teardown_listener(
    gate: &std::path::Path,
    name: &str,
    relay: Option<std::net::SocketAddrV4>,
) -> std::io::Result<std::net::TcpListener> {
    use std::net::{Ipv4Addr, TcpListener};

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let mut ready = format!("{} {}", process::id(), listener.local_addr()?);
    if let Some(relay) = relay {
        ready.push_str(&format!(" {relay}"));
    }
    let temporary = gate.join(format!("{name}.tmp"));
    std::fs::write(&temporary, ready)?;
    std::fs::rename(temporary, gate.join(name))?;
    Ok(listener)
}

#[cfg(windows)]
fn hold_teardown_listener(
    gate: &std::path::Path,
    echo: Option<&std::net::TcpListener>,
) -> std::io::Result<()> {
    use std::io::{self, Read, Write};
    use std::time::{Duration, Instant};

    if let Some(listener) = echo {
        listener.set_nonblocking(true)?;
    }
    let mut _echoed_connection = None;
    let deadline = Instant::now() + Duration::from_secs(45);
    while gate.try_exists()? && !gate.join("stop").try_exists()? {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if let Some(listener) = echo {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false)?;
                    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut byte = [0];
                    if stream.read(&mut byte)? != 0 {
                        stream.write_all(&byte)?;
                        _echoed_connection = Some(stream);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(error) => return Err(error),
            }
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
    Ok(())
}

#[cfg(windows)]
fn lock_teardown_fixture(gate: &std::path::Path, name: &str) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .write(true)
        .share_mode(0)
        .open(gate.join(format!("{name}.lock")))
}

#[cfg(windows)]
fn synthetic_tunnel(args: &[String]) -> std::io::Result<()> {
    use std::io::{self, Write};
    use std::net::{Ipv4Addr, SocketAddrV4};
    use std::path::Path;
    use std::time::{Duration, Instant};

    let [
        config_flag,
        config,
        url_flag,
        url,
        metrics_flag,
        metrics,
        update_flag,
        host_flag,
        host,
    ] = args
    else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let parse_loopback = |address: &str| {
        address
            .parse::<SocketAddrV4>()
            .ok()
            .filter(|address| *address.ip() == Ipv4Addr::LOCALHOST && address.port() != 0)
    };
    let relay = url.strip_prefix("http://").and_then(parse_loopback);
    let origin = parse_loopback(host);
    if [
        config_flag,
        url_flag,
        metrics_flag,
        metrics,
        update_flag,
        host_flag,
    ] != [
        "--config",
        "--url",
        "--metrics",
        "127.0.0.1:0",
        "--no-autoupdate",
        "--http-host-header",
    ] || relay.is_none()
        || (origin.is_none()
            && !host
                .strip_prefix("localhost:")
                .and_then(|port| port.parse::<u16>().ok())
                .is_some_and(|port| port != 0))
        || relay == origin
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let workspace = Path::new(config)
        .parent()
        .and_then(Path::to_str)
        .ok_or(io::ErrorKind::InvalidInput)?;
    provider_workspace_probe(workspace, config)?;

    let gate = Path::new(workspace)
        .parent()
        .ok_or(io::ErrorKind::InvalidInput)?
        .join("teardown-fixture");
    if gate.join("expected-host").is_file() {
        let expected = std::fs::read_to_string(gate.join("expected-host"))?;
        if expected != *host {
            return Err(io::Error::other("unexpected --http-host-header"));
        }
    } else if origin.is_none() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let teardown = if gate.is_dir() {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let lock = lock_teardown_fixture(&gate, "root")?;
        if gate.join("stop").try_exists()? {
            return Ok(());
        }
        let listener = teardown_listener(&gate, "root", relay)?;
        let leaf = process::Command::new(std::env::current_exe()?)
            .arg("teardown-listener")
            .arg(&gate)
            .arg("leaf")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Some((lock, listener, leaf))
    } else {
        None
    };

    let mut stderr = io::stderr().lock();
    stderr.write_all(concat!(
        "2026-12-13T01:00:00Z INF +-----------------------------------+\n",
        "2026-12-13T01:00:00Z INF | Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |\n",
        "2026-12-13T01:00:00Z INF |  https://offline-preview.trycloudflare.com     |\n",
        "2026-12-13T01:00:00Z INF +-----------------------------------+\n",
        "2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic\n",
    ).as_bytes())?;
    stderr.flush()?;

    if let Some((_lock, _listener, mut leaf)) = teardown {
        hold_teardown_listener(&gate, None)?;
        if leaf.wait()?.success() {
            return Ok(());
        }
        return Err(io::Error::other("synthetic provider descendant failed"));
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        std::thread::park_timeout(remaining);
    }
    Ok(())
}

#[cfg(windows)]
fn synthetic_split_tunnel_output(mode: &str) -> std::io::Result<()> {
    use std::io::{self, Write};
    use std::path::Path;
    use std::time::{Duration, Instant};

    let (prefix, suffix) = match mode {
        "duplicate" => (
            "2026-12-13T01:00:00Z INF | Your quick Tunnel has been created!",
            " Visit it at (it may take some time to be reachable): |\n",
        ),
        "benign" | "truncated" => ("2026-12-13T01:00:00Z INF synthetic ", "diagnostic\n"),
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let wait_for = |marker: &str| -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !Path::new(marker).try_exists()? {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };

    let mut stderr = io::stderr().lock();
    stderr.write_all(concat!(
        "2026-12-13T01:00:00Z INF +-----------------------------------+\n",
        "2026-12-13T01:00:00Z INF | Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |\n",
        "2026-12-13T01:00:00Z INF |  https://offline-preview.trycloudflare.com     |\n",
        "2026-12-13T01:00:00Z INF +-----------------------------------+\n",
        "2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic\n",
    ).as_bytes())?;
    stderr.flush()?;
    stderr.write_all(prefix.as_bytes())?;
    stderr.flush()?;
    std::fs::File::create("prefix-written")?;
    wait_for("release-prefix")?;
    if mode == "truncated" {
        return Ok(());
    }
    stderr.write_all(suffix.as_bytes())?;
    stderr.flush()?;
    std::fs::File::create("suffix-written")?;
    wait_for("finish")
}

#[cfg(windows)]
fn private_child_probe(cwd: &str, payload: &str, empty: &str) -> std::io::Result<()> {
    use std::io::{self, Read, Write};
    use std::path::Path;
    use std::time::{Duration, Instant};

    if std::env::current_dir()?.canonicalize()? != Path::new(cwd).canonicalize()?
        || payload != "two words \"quoted\" café\\"
        || !empty.is_empty()
        || std::env::var_os("STACKPAD_TEST_PRIVATE_EXPLICIT").as_deref()
            != Some(std::ffi::OsStr::new("synthetic"))
        || std::env::var_os("STACKPAD_TEST_PRIVATE_INHERITED_ONLY").is_some()
        || std::env::var_os("PATH").is_some()
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }

    let (sent, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sent.send(io::stdin().read(&mut [0_u8; 1]));
    });
    if !matches!(received.recv_timeout(Duration::from_secs(5)), Ok(Ok(0))) {
        return Err(io::ErrorKind::InvalidData.into());
    }

    let mut stdout = io::stdout().lock();
    stdout.write_all(b"private-stdout ")?;
    stdout.flush()?;
    let mut stderr = io::stderr().lock();
    stderr.write_all(b"private-stderr-\xff\n")?;
    stderr.flush()?;

    let deadline = Instant::now() + Duration::from_secs(10);
    while !Path::new("overflow").exists() {
        if Path::new("stop").exists() || Instant::now() >= deadline {
            return Ok(());
        }
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let mut line = [b'x'; 4098];
    let prefix = b"private-overflow-sentinel";
    line[..prefix.len()].copy_from_slice(prefix);
    line[4097] = b'\n';
    stdout.write_all(&line)?;
    stdout.flush()
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let is_cargo_alias = args
        .first()
        .and_then(|arg| std::path::Path::new(arg).file_stem())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("cargo"));
    if is_cargo_alias {
        if args[1..] != ["run", "--bin", "fixture-single"]
            || !std::path::Path::new("cargo-cwd.marker").is_file()
        {
            eprintln!("testhelper: unexpected cargo arguments or working directory");
            process::exit(2);
        }
        println!("cargo arguments and cwd verified");
        return;
    }
    let is_npm_alias = args
        .first()
        .and_then(|arg| std::path::Path::new(arg).file_stem())
        .is_some_and(|stem| stem.eq_ignore_ascii_case("npm"));
    if is_npm_alias {
        let mut command_args = vec![args[0].clone(), "package-command".into()];
        command_args.extend(args.iter().skip(1).cloned());
        let code = package_command(&command_args);
        if std::fs::write("exited", code.to_string()).is_err() {
            process::exit(2);
        }
        process::exit(code);
    }
    match args.as_slice() {
        [_, command, pid] if command == "send-ctrl-c" => {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn AttachConsole(process_id: u32) -> i32;
                fn GenerateConsoleCtrlEvent(event: u32, process_group_id: u32) -> i32;
                fn SetConsoleCtrlHandler(handler: *mut std::ffi::c_void, add: i32) -> i32;
            }

            let Ok(pid) = pid.parse::<u32>() else {
                process::exit(2);
            };
            // This helper starts detached, so attaching changes only its console membership.
            // SAFETY: pid is supplied by the test for its owned private-console CLI process.
            if unsafe { AttachConsole(pid) } == 0 {
                process::exit(2);
            }
            // Ignore the broadcast in this sender; don't restore it before exiting, avoiding a
            // window where the sender could itself terminate from the Ctrl+C it just sent.
            // SAFETY: a null handler with add=1 installs the documented ignore handler.
            if unsafe { SetConsoleCtrlHandler(std::ptr::null_mut(), 1) } == 0 {
                process::exit(2);
            }
            // SAFETY: event targets all processes attached to the private console just joined.
            if unsafe { GenerateConsoleCtrlEvent(0, 0) } == 0 {
                process::exit(2);
            }
        }
        [_, command, ..] if command == "package-command" => {
            process::exit(package_command(&args));
        }
        [_, command, count] if command == "print-lines" => {
            let Ok(count) = count.parse::<i32>() else {
                invalid();
            };
            if count < 0 {
                invalid();
            }
            for line in 1..=count {
                println!("stdout {line}");
                eprintln!("stderr {line}");
            }
        }
        [_, command, code] if command == "exit" => {
            let Ok(code) = code.parse::<i32>() else {
                invalid();
            };
            if code < 0 {
                invalid();
            }
            process::exit(code);
        }
        [_, command, text] if command == "emit" => println!("{text}"),
        [_, command, first, second] if command == "split-utf8-crlf" => {
            use std::io::Write;
            use std::time::{Duration, Instant};

            let result = (|| -> std::io::Result<()> {
                let mut stdout = std::io::stdout().lock();
                let deadline = Instant::now() + Duration::from_secs(20);
                for (bytes, marker) in [(b"prefix \xe2".as_slice(), first), (b"\x82\xac\r", second)]
                {
                    stdout.write_all(bytes)?;
                    stdout.flush()?;
                    while !std::path::Path::new(marker).try_exists()? {
                        if Instant::now() >= deadline {
                            return Err(std::io::Error::other("marker timeout"));
                        }
                        std::thread::yield_now();
                    }
                }
                stdout.write_all(b"\n")?;
                stdout.flush()
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        [_, command, marker] if command == "console-input-output" => {
            use std::io::{IsTerminal, Write};
            use std::time::{Duration, Instant};

            if !std::io::stdin().is_terminal() {
                eprintln!("stdin is not a terminal");
                process::exit(1);
            }
            let mut stdout = std::io::stdout().lock();
            if write!(stdout, "stdin=terminal prompt>").is_err() || stdout.flush().is_err() {
                process::exit(1);
            }
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                match std::path::Path::new(marker).try_exists() {
                    Ok(true) => break,
                    Ok(false) if Instant::now() < deadline => std::thread::yield_now(),
                    _ => process::exit(1),
                }
            }
            if writeln!(stdout, "child-stdout").is_err()
                || writeln!(std::io::stderr().lock(), "child-stderr").is_err()
            {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, marker]
            if command == "inherited-pipes-root" || command == "inherited-pipes-hold" =>
        {
            use std::io::Write;
            use std::process::Stdio;
            let result = (|| -> std::io::Result<()> {
                let child = process::Command::new(std::env::current_exe()?)
                    .arg("--sleep-child")
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .spawn()?;
                std::fs::write(marker, child.id().to_string())?;
                println!("descendant={}", child.id());
                std::io::stdout().flush()?;
                if command == "inherited-pipes-hold" {
                    loop {
                        std::thread::park_timeout(std::time::Duration::from_secs(60));
                    }
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
            process::exit(37);
        }
        [_, command] if command == "launch-check" => {
            if launch_check("override-value").is_err() {
                process::exit(1);
            }
        }
        [_, command] if command == "stream-lines" => {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(b"out-crlf\r\nout-lf\nout-final").unwrap();
            stdout.flush().unwrap();
            let mut stderr = std::io::stderr().lock();
            stderr.write_all(b"err-crlf\r\nerr-lf\nerr-final").unwrap();
            stderr.flush().unwrap();
        }
        [_, command, value] if command == "launch-check" => {
            if launch_check("override-value").is_err() {
                process::exit(1);
            }
            if value == "hold" {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
        }
        [_, command] if command == "launch-check-unicode" => {
            if launch_check("override-π").is_err() {
                process::exit(1);
            }
        }
        [_, command, value] if command == "launch-check-unicode" => {
            if launch_check("override-π").is_err() {
                process::exit(1);
            }
            if value == "hold" {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
        }
        [_, command, arguments @ ..] if command == "argv-check" => {
            println!("argc={}", args.len() - 1);
            println!(
                "cwd-marker={}",
                if std::path::Path::new("cwd.marker").exists() {
                    "present"
                } else {
                    "missing"
                }
            );
            println!("arg={command}");
            for argument in arguments {
                println!("arg={argument}");
            }
        }
        [_, command, step] if command == "slow-output" && step == "--step" => {
            use std::io::{Read, Write};
            use std::thread;
            use std::time::Duration;

            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            for line in 1..=3 {
                if line > 1 {
                    let mut byte = [0];
                    if std::io::stdin().read_exact(&mut byte).is_err() {
                        process::exit(1);
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                if writeln!(stdout, "stdout {line}").is_err() || stdout.flush().is_err() {
                    process::exit(1);
                }
            }
        }
        [_, command] if command == "slow-output" => {
            use std::io::Write;
            use std::thread;
            use std::time::Duration;

            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            for line in 1..=3 {
                if line > 1 {
                    thread::sleep(Duration::from_millis(100));
                }
                if writeln!(stdout, "stdout {line}").is_err() || stdout.flush().is_err() {
                    process::exit(1);
                }
            }
        }
        #[cfg(windows)]
        [_, command] if command == "spawn-grandchild" => {
            use std::io::Write;
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

            let result = (|| -> std::io::Result<()> {
                let mut child = process::Command::new(std::env::current_exe()?)
                    .arg("--sleep-child")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()?;
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let output_result =
                    writeln!(stdout, "{}", child.id()).and_then(|()| stdout.flush());
                let status = child.wait()?;
                output_result?;
                if !status.success() {
                    process::exit(match status.code() {
                        Some(code) if code != 0 => code,
                        _ => 1,
                    });
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, marker, release, family] if command == "relay-origin-echo" => {
            if let Err(error) = relay_origin_echo(marker, release, Some(family)) {
                eprintln!("relay-origin-echo: {error}");
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, marker, release] if command == "relay-origin-echo" => {
            if let Err(error) = relay_origin_echo(marker, release, None) {
                eprintln!("relay-origin-echo: {error}");
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, cwd, config] if command == "provider-workspace-probe" => {
            if provider_workspace_probe(cwd, config).is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, arguments @ ..] if command == "tunnel" => {
            if synthetic_tunnel(arguments).is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, gate, name, announce @ ..]
            if command == "teardown-listener" && matches!(name.as_str(), "origin" | "leaf") =>
        {
            let result = (|| -> std::io::Result<()> {
                let gate = std::path::Path::new(gate);
                let _lock = if name == "leaf" {
                    let lock = lock_teardown_fixture(gate, name)?;
                    if gate.join("stop").try_exists()? {
                        return Ok(());
                    }
                    Some(lock)
                } else {
                    None
                };
                let listener = teardown_listener(gate, name, None)?;
                if name == "origin" {
                    let host = if announce.first().is_some_and(|value| value == "localhost") {
                        "localhost"
                    } else {
                        "127.0.0.1"
                    };
                    println!("Local: http://{host}:{}", listener.local_addr()?.port());
                }
                hold_teardown_listener(gate, (name == "origin").then_some(&listener))
            })();
            if let Err(error) = result {
                eprintln!("teardown-listener: {error}");
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, mode] if command == "synthetic-split-tunnel-output" => {
            if synthetic_split_tunnel_output(mode).is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command, cwd, payload, empty] if command == "private-child-probe" => {
            if private_child_probe(cwd, payload, empty).is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "crash-tree" || command == "crash-leaf" => {
            use std::os::windows::fs::OpenOptionsExt;
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            use std::time::{Duration, Instant};
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

            let result = (|| -> std::io::Result<()> {
                let name = if command == "crash-tree" {
                    "root"
                } else {
                    "leaf"
                };
                let _witness = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .share_mode(0)
                    .open(name)?;
                if command == "crash-tree" {
                    process::Command::new(std::env::current_exe()?)
                        .arg("crash-leaf")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()?;
                }
                let deadline = Instant::now() + Duration::from_secs(60);
                while !std::path::Path::new("stop").exists() && Instant::now() < deadline {
                    std::thread::park_timeout(Duration::from_millis(10));
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "spawn-cpu-child" => {
            use std::io::Write;
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

            let result = (|| -> std::io::Result<()> {
                let mut child = process::Command::new(std::env::current_exe()?)
                    .arg("--cpu-child")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()?;
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let output_result =
                    writeln!(stdout, "{}", child.id()).and_then(|()| stdout.flush());
                let status = child.wait()?;
                output_result?;
                if !status.success() {
                    process::exit(match status.code() {
                        Some(code) if code != 0 => code,
                        _ => 1,
                    });
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "spawn-memory-grandchild" => {
            use std::io::Write;
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

            let result = (|| -> std::io::Result<()> {
                let mut child = process::Command::new(std::env::current_exe()?)
                    .arg("--memory-child")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()?;
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                let output_result =
                    writeln!(stdout, "{}", child.id()).and_then(|()| stdout.flush());
                let status = child.wait()?;
                output_result?;
                if !status.success() {
                    process::exit(match status.code() {
                        Some(code) if code != 0 => code,
                        _ => 1,
                    });
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "spawn-many-memory-children" => {
            use std::io::Write;
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

            const CHILD_COUNT: usize = 70;
            let result = (|| -> std::io::Result<()> {
                let mut children = Vec::with_capacity(CHILD_COUNT);
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                for _ in 0..CHILD_COUNT {
                    let child = process::Command::new(std::env::current_exe()?)
                        .arg("--small-memory-child")
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn()?;
                    writeln!(stdout, "{}", child.id())?;
                    children.push(child);
                }
                writeln!(stdout, "ready={CHILD_COUNT}")?;
                stdout.flush()?;
                for child in &mut children {
                    let status = child.wait()?;
                    if !status.success() {
                        process::exit(1);
                    }
                }
                Ok(())
            })();
            if result.is_err() {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "--memory-child" => {
            let mut memory = vec![0u8; 64 * 1024 * 1024];
            for page in memory.iter_mut().step_by(4096) {
                *page = 1;
            }
            std::hint::black_box(&memory);
            std::thread::sleep(std::time::Duration::from_secs(30));
            std::hint::black_box(memory);
        }
        #[cfg(windows)]
        [_, command] if command == "--small-memory-child" => {
            let mut memory = vec![0u8; 2 * 1024 * 1024];
            for page in memory.iter_mut().step_by(4096) {
                *page = 1;
            }
            std::hint::black_box(&memory);
            std::thread::sleep(std::time::Duration::from_secs(30));
            std::hint::black_box(memory);
        }
        #[cfg(windows)]
        [_, command] if command == "--cpu-child" => {
            let mut work = 1u64;
            loop {
                for _ in 0..100_000 {
                    work = std::hint::black_box(
                        work.wrapping_mul(1_664_525).wrapping_add(1_013_904_223),
                    );
                }
            }
        }
        #[cfg(windows)]
        [_, command] if command == "--sleep-child" => {
            std::thread::sleep(std::time::Duration::from_secs(30));
        }
        #[cfg(windows)]
        [_, command] if command == "cooperative-stop" => {
            use std::io::Write;
            use std::sync::atomic::Ordering;
            use std::thread;
            use std::time::Duration;
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

            COOPERATIVE_STOP.store(false, Ordering::SeqCst);
            // SAFETY: the callback has the required system ABI and static lifetime.
            if unsafe { SetConsoleCtrlHandler(Some(on_cooperative_stop), 1) } == 0 {
                process::exit(1);
            }
            let result = (|| -> std::io::Result<()> {
                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                writeln!(stdout, "ready")?;
                stdout.flush()?;
                drop(stdout);

                while !COOPERATIVE_STOP.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(10));
                }

                let stdout = std::io::stdout();
                let mut stdout = stdout.lock();
                writeln!(stdout, "ack")?;
                stdout.flush()
            })();
            // SAFETY: removes the same process-lifetime callback registered above.
            let removed = unsafe { SetConsoleCtrlHandler(Some(on_cooperative_stop), 0) } != 0;
            if result.is_err() || !removed {
                process::exit(1);
            }
            process::exit(37);
        }
        #[cfg(windows)]
        [_, command] if command == "ignore-term" || command == "ignore-term-private" => {
            use std::io::Write;
            use windows_sys::Win32::System::Console::{
                AllocConsole, GetConsoleProcessList, SetConsoleCtrlHandler,
            };
            use windows_sys::Win32::System::Threading::{INFINITE, Sleep};

            let mut clients = [0_u32; 64];
            let client_count =
                unsafe { GetConsoleProcessList(clients.as_mut_ptr(), clients.len() as u32) };
            if command == "ignore-term-private" && client_count > 1 {
                eprintln!("private console mode found shared console clients");
                process::exit(1);
            }
            // Create a console when detached; otherwise require this helper to be its sole client.
            if command == "ignore-term-private"
                && client_count == 0
                && unsafe { AllocConsole() } == 0
            {
                process::exit(1);
            }
            if command == "ignore-term-private"
                && unsafe { GetConsoleProcessList(clients.as_mut_ptr(), clients.len() as u32) } != 1
            {
                eprintln!("private console mode could not verify an isolated console");
                process::exit(1);
            }
            // The callback has the required Windows system ABI and remains valid for the process lifetime.
            if unsafe { SetConsoleCtrlHandler(Some(on_console_event), 1) } == 0 {
                process::exit(1);
            }
            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            if writeln!(stdout, "ready").is_err() || stdout.flush().is_err() {
                process::exit(1);
            }
            if command == "ignore-term-private"
                && (writeln!(stdout, "pid={}", process::id()).is_err() || stdout.flush().is_err())
            {
                process::exit(1);
            }
            drop(stdout);
            // INFINITE blocks until the process is terminated externally.
            unsafe { Sleep(INFINITE) };
        }
        [_, command, marker] if command == "callback-lines" => {
            use std::io::Write;
            use std::thread;
            use std::time::{Duration, Instant};

            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            if stdout.write_all(b"live\n").is_err() || stdout.flush().is_err() {
                process::exit(1);
            }

            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match std::path::Path::new(marker).try_exists() {
                    Ok(true) => break,
                    Ok(false) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Ok(false) | Err(_) => process::exit(1),
                }
            }

            if stdout
                .write_all(
                    format!(
                        "stdout-lf\nstdout-crlf\r\n\n{}\nstdout-final",
                        "L".repeat(8192)
                    )
                    .as_bytes(),
                )
                .is_err()
                || std::io::stderr()
                    .lock()
                    .write_all(b"stderr-lf\nstderr-crlf\r\n\nstderr-final")
                    .is_err()
            {
                process::exit(1);
            }
        }
        #[cfg(windows)]
        [_, command] if command == "quick-stop-grandchild" => {
            match quick_stop_with_grandchild(false) {
                Ok(code) => process::exit(code),
                Err(_) => process::exit(1),
            }
        }
        #[cfg(windows)]
        [_, command] if command == "root-first-stop-grandchild" => {
            match quick_stop_with_grandchild(true) {
                Ok(code) => process::exit(code),
                Err(_) => process::exit(1),
            }
        }
        #[cfg(windows)]
        [_, command, parent_pid] if command == "--graceful-descendant" => {
            match graceful_descendant(parent_pid, false) {
                Ok(code) => process::exit(code),
                Err(_) => process::exit(1),
            }
        }
        #[cfg(windows)]
        [_, command, parent_pid, mode]
            if command == "--graceful-descendant" && mode == "root-first" =>
        {
            match graceful_descendant(parent_pid, true) {
                Ok(code) => process::exit(code),
                Err(_) => process::exit(1),
            }
        }
        #[cfg(windows)]
        [_, command, ready_path, ack_path] if command == "console-cooperative-stop" => {
            match console_cooperative_stop(ready_path, ack_path) {
                Ok(code) => process::exit(code),
                Err(_) => process::exit(1),
            }
        }
        [_, command, id, ready, release] if command == "concurrent-lines" => {
            use std::io::Write;
            use std::thread;
            use std::time::{Duration, Instant};

            if id.is_empty() || std::fs::File::create(ready).is_err() {
                process::exit(1);
            }

            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match std::path::Path::new(release).try_exists() {
                    Ok(true) => break,
                    Ok(false) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Ok(false) | Err(_) => process::exit(1),
                }
            }

            let stdout = std::io::stdout();
            let mut stdout = stdout.lock();
            for line in 1..=20 {
                if writeln!(stdout, "{id}:{line}").is_err() {
                    process::exit(1);
                }
            }
        }
        _ => invalid(),
    }
}
