use stackpad_core::{
    detect::Detector,
    model::{Command as DetectedCommand, DetectedStack},
};
use std::{
    env,
    path::{Path, PathBuf},
    process::ExitCode,
};

const USAGE: &str = "Usage: stackpad-cli detect <directory>";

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

fn run() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(subcommand) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Some(path) = args.next() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    if subcommand != "detect" || args.next().is_some() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }

    let path = PathBuf::from(path);
    if !path.is_dir() {
        eprintln!("Invalid or missing directory: {}", path_text(&path));
        return ExitCode::from(2);
    }

    let detector = Detector;
    let detection = match detector.detect(&path) {
        Ok(detection) => detection,
        Err(error) => {
            eprintln!("Detection failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let drafts = match detector.suggest_instances(&path) {
        Ok(drafts) => drafts,
        Err(error) => {
            eprintln!("Detection failed: {error}");
            return ExitCode::FAILURE;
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
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    run()
}
