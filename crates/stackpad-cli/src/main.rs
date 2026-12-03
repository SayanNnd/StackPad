use stackpad_core::{
    detect::Detector,
    model::{Command as DetectedCommand, DetectedStack},
};
use std::{
    env,
    path::{Path, PathBuf},
};

const USAGE: &str = "Usage: stackpad-cli detect <directory>";
const RUN_USAGE: &str = "Usage: stackpad-cli run <command> [args...]";
const RUN_PROJECT_USAGE: &str = "Usage: stackpad-cli run-project <directory>";

fn path_text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn stack_name(stack: DetectedStack) -> &'static str {
    match stack {
        DetectedStack::Unknown => "Unknown",
        DetectedStack::Node => "Node",
        DetectedStack::Vite => "Vite",
        DetectedStack::Expo => "Expo",
        DetectedStack::Cargo => "Cargo",
    }
}

fn command_text(command: &DetectedCommand) -> String {
    let mut text = path_text(&command.executable);
    for arg in &command.args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

fn run() -> i32 {
    let mut args = env::args_os().skip(1);
    let Some(subcommand) = args.next() else {
        eprintln!("{USAGE}");
        return 2;
    };
    if subcommand == "run" {
        return run_command(args.collect());
    }
    if subcommand == "run-project" {
        let Some(path) = args.next() else {
            eprintln!("{RUN_PROJECT_USAGE}");
            return 2;
        };
        if args.next().is_some() {
            eprintln!("{RUN_PROJECT_USAGE}");
            return 2;
        }
        return run_project(PathBuf::from(path));
    }
    let Some(path) = args.next() else {
        eprintln!("{USAGE}");
        return 2;
    };
    if subcommand != "detect" || args.next().is_some() {
        eprintln!("{USAGE}");
        return 2;
    }

    let path = PathBuf::from(path);
    if !path.is_dir() {
        eprintln!("Invalid or missing directory: {}", path_text(&path));
        return 2;
    }

    let detector = Detector;
    let detection = match detector.detect(&path) {
        Ok(detection) => detection,
        Err(error) => {
            eprintln!("Detection failed: {error}");
            return 1;
        }
    };
    let drafts = match detector.suggest_instances(&path) {
        Ok(drafts) => drafts,
        Err(error) => {
            eprintln!("Detection failed: {error}");
            return 1;
        }
    };

    println!("Root stack: {}", stack_name(detection.stack));
    for draft in drafts {
        println!(
            "Draft: {}\n  Stack: {}\n  Path: {}\n  Command: {}",
            draft.name,
            stack_name(draft.stack),
            path_text(&draft.working_dir),
            command_text(&draft.command)
        );
    }
    0
}

fn run_project(path: PathBuf) -> i32 {
    if !path.is_dir() {
        eprintln!("Invalid or missing directory: {}", path_text(&path));
        return 2;
    }
    let root = match if path.is_absolute() {
        Ok(path)
    } else {
        std::env::current_dir().map(|cwd| cwd.join(path))
    } {
        Ok(root) => root,
        Err(_) => {
            eprintln!("Invalid or missing directory");
            return 2;
        }
    };

    #[cfg(not(windows))]
    {
        let _ = root;
        eprintln!("stackpad-cli run-project is supported on Windows only");
        2
    }
    #[cfg(windows)]
    {
        use stackpad_core::{
            logstore::LogStore,
            model::{InstanceId, InstanceState, Project, ProjectId},
            process,
            session::{Session, SessionEventData},
            store::ProjectStore,
        };
        use std::{
            collections::{HashMap, HashSet},
            io::Write,
            sync::{
                atomic::{AtomicBool, Ordering},
                mpsc,
            },
            time::{Duration, SystemTime, UNIX_EPOCH},
        };

        static INTERRUPTED: AtomicBool = AtomicBool::new(false);
        unsafe extern "system" fn console_handler(signal: u32) -> i32 {
            if signal == 0 || signal == 1 {
                INTERRUPTED.store(true, Ordering::Relaxed);
                1
            } else {
                0
            }
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetConsoleCtrlHandler(
                handler: Option<unsafe extern "system" fn(u32) -> i32>,
                add: i32,
            ) -> i32;
        }
        struct HandlerRegistration;
        impl Drop for HandlerRegistration {
            fn drop(&mut self) {
                // SAFETY: unregister the same static callback installed by this command.
                unsafe { SetConsoleCtrlHandler(Some(console_handler), 0) };
            }
        }

        let appdata = match env::var_os("APPDATA").filter(|value| !value.is_empty()) {
            Some(path) => PathBuf::from(path),
            None => {
                eprintln!("APPDATA is required");
                return 1;
            }
        };
        let mut store = ProjectStore::open(appdata.join("stackpad").join("projects.json"));
        let saved = match store.list() {
            Ok(projects) => projects,
            Err(error) => {
                eprintln!("Could not read saved projects: {error}");
                return 1;
            }
        };
        let identity = root.canonicalize().unwrap_or_else(|_| root.clone());
        let saved_ids = saved
            .iter()
            .map(|summary| summary.project.id.clone())
            .collect::<Vec<_>>();
        let mut project = saved.into_iter().find_map(|summary| {
            let saved_root = summary.project.root.canonicalize().ok()?;
            (saved_root == identity).then_some(summary.project)
        });
        if project.is_none() {
            let drafts = match Detector.suggest_instances(&root) {
                Ok(drafts) => drafts,
                Err(error) => {
                    eprintln!("Detection failed: {error}");
                    return 1;
                }
            };
            if drafts.is_empty() {
                eprintln!("No runnable project drafts found");
                return 1;
            }
            static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let unique_id = || {
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos();
                format!("cli-{now:x}-{:x}", NEXT_ID.fetch_add(1, Ordering::Relaxed))
            };
            let project_id = loop {
                let id = match ProjectId::new(unique_id()) {
                    Ok(id) => id,
                    Err(error) => {
                        eprintln!("Cannot create project ID: {error}");
                        return 1;
                    }
                };
                if !saved_ids.iter().any(|saved_id| saved_id == &id) {
                    break id;
                }
            };
            let mut instances = Vec::with_capacity(drafts.len());
            for draft in drafts {
                let id = match InstanceId::new(unique_id()) {
                    Ok(id) => id,
                    Err(error) => {
                        eprintln!("Cannot create instance ID: {error}");
                        return 1;
                    }
                };
                instances.push(stackpad_core::model::Instance {
                    id,
                    name: draft.name,
                    working_dir: draft.working_dir,
                    stack: draft.stack,
                    command: draft.command,
                    flags: Vec::new(),
                    environment: Default::default(),
                    manual_url: None,
                });
            }
            let fresh = Project {
                id: project_id,
                name: root
                    .file_name()
                    .filter(|name| !name.is_empty())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path_text(&root)),
                root: identity.clone(),
                instances,
                last_run: None,
            };
            if let Err(error) = store.add_metadata(&fresh) {
                eprintln!("Could not save project metadata: {error}");
                return 1;
            }
            project = Some(fresh);
        }
        let Some(project) = project else {
            eprintln!("Could not load or create project");
            return 1;
        };
        if project.instances.is_empty() {
            eprintln!("No runnable project drafts found");
            return 1;
        }
        let mut counts = HashMap::new();
        for instance in &project.instances {
            *counts.entry(instance.name.clone()).or_insert(0usize) += 1;
        }
        let labels = project
            .instances
            .iter()
            .map(|instance| {
                let label = if counts.get(&instance.name).copied().unwrap_or(1) == 1 {
                    instance.name.clone()
                } else {
                    let canonical_working_dir = instance
                        .working_dir
                        .canonicalize()
                        .unwrap_or_else(|_| instance.working_dir.clone());
                    let relative = canonical_working_dir
                        .strip_prefix(&identity)
                        .unwrap_or(&canonical_working_dir);
                    format!("{} ({})", instance.name, path_text(relative))
                };
                (instance.id.clone(), label)
            })
            .collect::<HashMap<_, _>>();
        let logs = LogStore::new(appdata.join("stackpad").join("logs"));
        let backend = process::make_windows_backend();
        let (sender, receiver) = mpsc::channel();
        let mut session = Session::new(project, backend.as_ref(), &logs, &mut store, sender);
        INTERRUPTED.store(false, Ordering::Relaxed);
        // SAFETY: callback is static, thread-safe, and only sets an atomic flag.
        // CREATE_NEW_PROCESS_GROUP can inherit Ctrl+C disabled; explicitly re-enable it.
        if !unsafe {
            SetConsoleCtrlHandler(None, 0) != 0
                && SetConsoleCtrlHandler(Some(console_handler), 1) != 0
        } {
            eprintln!("Could not register console control handler");
            return 1;
        }
        let _handler = HandlerRegistration;
        let mut failed = session.run_all().is_err();
        let mut terminal = HashSet::new();
        fn forward_event(
            event: stackpad_core::session::SessionEvent,
            labels: &HashMap<InstanceId, String>,
            terminal: &mut HashSet<InstanceId>,
            failed: &mut bool,
        ) {
            let Some(label) = labels.get(&event.instance_id) else {
                return;
            };
            match event.data {
                SessionEventData::Log(line) => {
                    let result = match line.line.stream {
                        stackpad_core::model::OutputStream::Stdout => {
                            write!(std::io::stdout(), "[{label}] {}\r\n", line.line.text)
                                .and_then(|()| std::io::stdout().flush())
                        }
                        stackpad_core::model::OutputStream::Stderr => {
                            write!(std::io::stderr(), "[{label}] {}\r\n", line.line.text)
                                .and_then(|()| std::io::stderr().flush())
                        }
                    };
                    if result.is_err() {
                        *failed = true;
                        eprintln!("Output forwarding failed");
                    }
                    if line.save_error.is_some() {
                        eprintln!("[{label}] Warning: could not save log");
                    }
                }
                SessionEventData::LogOpenWarning(_) => {
                    eprintln!("[{label}] Warning: could not open log");
                }
                SessionEventData::Status(status) => {
                    let state = status.state();
                    if matches!(
                        state,
                        InstanceState::Exited | InstanceState::Failed | InstanceState::Stopped
                    ) {
                        terminal.insert(event.instance_id);
                    }
                    if state == InstanceState::Failed {
                        *failed = true;
                        if status.exit().is_none() {
                            eprintln!("[{label}] Could not start command: launch failed");
                        }
                    }
                }
                SessionEventData::Urls(_) | SessionEventData::LogPreview(_) => {}
            }
        }

        loop {
            if INTERRUPTED.load(Ordering::Relaxed) {
                let stop_failed = session.stop_all().is_err();
                drop(session);
                while let Ok(event) = receiver.recv() {
                    forward_event(event, &labels, &mut terminal, &mut failed);
                }
                return if stop_failed { 1 } else { 130 };
            }
            if terminal.len() == labels.len() {
                break;
            }
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => forward_event(event, &labels, &mut terminal, &mut failed),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    failed = true;
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        drop(session);
        while let Ok(event) = receiver.recv() {
            forward_event(event, &labels, &mut terminal, &mut failed);
        }
        if INTERRUPTED.load(Ordering::Relaxed) {
            130
        } else if failed {
            1
        } else {
            0
        }
    }
}

fn run_command(args: Vec<std::ffi::OsString>) -> i32 {
    let Some(executable) = args.first() else {
        eprintln!("{RUN_USAGE}");
        return 2;
    };
    #[cfg(not(windows))]
    {
        let _ = executable;
        eprintln!("The run subcommand is supported on Windows only.");
        1
    }
    #[cfg(windows)]
    {
        use stackpad_core::{
            model::{Command, DetectedStack, Instance, InstanceId},
            process::{self, ProcessEvent},
        };
        use std::io::Write;

        let executable_path = PathBuf::from(executable);
        let label = executable_path
            .file_stem()
            .unwrap_or(executable)
            .to_string_lossy()
            .into_owned();
        let working_dir = match env::current_dir() {
            Ok(path) => path,
            Err(error) => {
                eprintln!("Cannot get current directory: {error}");
                return 1;
            }
        };
        let instance = Instance {
            id: match InstanceId::new("cli-run".into()) {
                Ok(id) => id,
                Err(error) => {
                    eprintln!("Cannot create run instance: {error}");
                    return 1;
                }
            },
            name: label.clone(),
            working_dir,
            stack: DetectedStack::Unknown,
            command: Command {
                executable: executable_path,
                args: args[1..]
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect(),
            },
            flags: Vec::new(),
            environment: Default::default(),
            manual_url: None,
        };
        let backend = process::make_windows_backend();
        let (events, received) = std::sync::mpsc::channel();
        let _handle = match backend.start(&instance, events) {
            Ok(handle) => handle,
            Err(error) => {
                eprintln!("Process launch failed: {error}");
                return 1;
            }
        };
        loop {
            match received.recv() {
                Ok(ProcessEvent::Line { line, .. }) => {
                    let result = match line.stream {
                        stackpad_core::model::OutputStream::Stdout => {
                            write!(std::io::stdout(), "[{label}] {}\r\n", line.text)
                                .and_then(|()| std::io::stdout().flush())
                        }
                        stackpad_core::model::OutputStream::Stderr => {
                            write!(std::io::stderr(), "[{label}] {}\r\n", line.text)
                                .and_then(|()| std::io::stderr().flush())
                        }
                    };
                    if let Err(error) = result {
                        eprintln!("Output forwarding failed: {error}");
                        return 1;
                    }
                }
                Ok(ProcessEvent::Exited { exit, .. }) => {
                    return exit.code as i32;
                }
                Ok(ProcessEvent::LogPreview { .. }) => {}
                Err(error) => {
                    eprintln!("Process event channel failed before exit: {error}");
                    return 1;
                }
            }
        }
    }
}

fn main() {
    std::process::exit(run())
}
