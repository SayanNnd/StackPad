use super::*;
use stackpad_core::{
    model::{LogLine, OutputStream, ProcessExit, ProcessMetrics},
    process::{ProcessBackend, ProcessError, ProcessEvent, ProcessHandle},
};
use std::sync::mpsc::Sender;

struct DiagnosticBackend {
    diagnostic: &'static str,
}

struct DiagnosticHandle;

impl ProcessHandle for DiagnosticHandle {}

impl ProcessBackend for DiagnosticBackend {
    fn start(
        &self,
        instance: &Instance,
        events: Sender<ProcessEvent>,
    ) -> Result<Box<dyn ProcessHandle>, ProcessError> {
        let line = LogLine {
            stream: OutputStream::Stderr,
            text: self.diagnostic.to_owned(),
        };
        let _ = events.send(ProcessEvent::Line {
            instance_id: instance.id.clone(),
            line: line.clone(),
        });
        let _ = events.send(ProcessEvent::LogPreview {
            instance_id: instance.id.clone(),
            line,
        });
        let _ = events.send(ProcessEvent::Exited {
            instance_id: instance.id.clone(),
            exit: ProcessExit {
                code: 128,
                forced: false,
                cause: ProcessExitCause::Unrequested,
            },
        });
        Ok(Box::new(DiagnosticHandle))
    }

    fn stop(&self, _run: &dyn ProcessHandle) -> Result<(), ProcessError> {
        Ok(())
    }

    fn stop_all(&self) -> Result<(), ProcessError> {
        Ok(())
    }

    fn sample_metrics(&self, _run: &dyn ProcessHandle) -> Result<ProcessMetrics, ProcessError> {
        Err(ProcessError::MetricsUnavailable)
    }
}

#[test]
fn clone_diagnostics_classify_auth_repository_and_network_failures() {
    let diagnostics = [
        (
            "remote: Invalid username or token. Password authentication is not supported for Git operations.",
            "clone_auth_required",
        ),
        (
            "fatal: repository 'https://github.com/acme/missing.git/' not found",
            "clone_repository_unavailable",
        ),
        (
            "fatal: unable to access 'https://github.com/acme/widget.git/': Could not resolve host: github.com",
            "clone_network_unavailable",
        ),
    ];

    for (diagnostic, expected_code) in diagnostics {
        let backend = DiagnosticBackend { diagnostic };
        let error = run_installed_git_clone(
            &backend,
            &std::env::temp_dir().join("git.exe"),
            "https://github.com/acme/widget.git",
            None,
            Path::new("C:/clone-staging/widget"),
            &AtomicBool::new(false),
        )
        .unwrap_err();

        assert_eq!(
            error.code, expected_code,
            "diagnostic should map to typed completion: {diagnostic}"
        );
    }
}
