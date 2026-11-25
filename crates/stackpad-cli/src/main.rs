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
