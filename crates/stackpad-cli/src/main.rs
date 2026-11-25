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
            model::{Instance, InstanceId},
            process::{self, ProcessEvent},
        };
        use std::{collections::HashMap, io::Write, sync::mpsc};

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

        let mut counts = HashMap::new();
        for draft in &drafts {
            *counts.entry(draft.name.clone()).or_insert(0usize) += 1;
        }
        let mut instances = Vec::with_capacity(drafts.len());
        let mut labels = HashMap::new();
        for (index, draft) in drafts.into_iter().enumerate() {
            let label = if counts.get(&draft.name).copied().unwrap_or(1) == 1 {
                draft.name.clone()
            } else {
                let relative = draft
                    .working_dir
                    .strip_prefix(&root)
                    .unwrap_or(&draft.working_dir);
                format!("{} ({})", draft.name, path_text(relative))
            };
            let id = match InstanceId::new(format!("cli-run-project-{index}")) {
                Ok(id) => id,
                Err(error) => {
                    eprintln!("Cannot create run instance: {error}");
                    return 1;
                }
            };
            labels.insert(id.clone(), label);
            instances.push(Instance {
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

        let backend = process::make_windows_backend();
        let (events, received) = mpsc::channel();
        let mut handles = Vec::new();
        let mut failed = false;
        for instance in &instances {
            match backend.start(instance, events.clone()) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    failed = true;
                    let label = labels.get(&instance.id).map_or("unknown", String::as_str);
                    eprintln!("[{label}] Could not start command: {error}");
                }
            }
        }
        drop(events);
        let mut completed = 0;
        while completed < handles.len() {
            match received.recv() {
                Ok(ProcessEvent::Line { instance_id, line }) => {
                    let label = labels.get(&instance_id).map_or("unknown", String::as_str);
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
                        failed = true;
                        eprintln!("Output forwarding failed: {error}");
                    }
                }
                Ok(ProcessEvent::Exited { exit, .. }) => {
                    completed += 1;
                    if exit.code != 0 {
                        failed = true;
                    }
                }
                Err(error) => {
                    failed = true;
                    eprintln!("Process event channel failed before exit: {error}");
                    break;
                }
            }
        }
        if failed { 1 } else { 0 }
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
