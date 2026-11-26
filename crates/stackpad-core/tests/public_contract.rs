use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::SystemTime;

use stackpad_core::{classify, detect, logstore, model, process, session, store, urlscan};

fn assert_send_sync<T: Send + Sync>() {}

fn assert_error<E: Error + 'static>() {}

fn assert_display<T: std::fmt::Display>() {}

fn public_contract_types_compile_and_construct(
    project_id: model::ProjectId,
    instance_id: model::InstanceId,
) {
    assert_send_sync::<Box<dyn process::ProcessHandle>>();
    assert_send_sync::<Box<dyn process::ProcessBackend>>();
    assert_error::<detect::DetectError>();
    assert_error::<process::ProcessError>();
    assert_error::<logstore::LogStoreError>();
    assert_error::<store::StoreError>();
    assert_error::<session::SessionError>();
    assert_error::<model::IdError>();
    assert_display::<model::ProjectId>();
    assert_display::<model::InstanceId>();

    let command = model::Command {
        executable: PathBuf::from("npm"),
        args: vec!["run".into(), "dev".into()],
    };
    let instance = model::Instance {
        id: instance_id.clone(),
        name: "dev".into(),
        working_dir: PathBuf::from("."),
        stack: model::DetectedStack::Vite,
        command: command.clone(),
        flags: vec!["--host".into()],
        environment: BTreeMap::from([("MODE".into(), "test".into())]),
        manual_url: Some("http://localhost:5173".into()),
    };
    let project = model::Project {
        id: project_id.clone(),
        name: "project".into(),
        root: PathBuf::from("."),
        instances: vec![instance.clone()],
        last_run: Some(SystemTime::now()),
    };
    let _ = (
        model::DetectedStack::Unknown,
        model::DetectedStack::Node,
        model::DetectedStack::Expo,
        model::InstanceState::Idle,
        model::InstanceState::Starting,
        model::InstanceState::Running,
        model::InstanceState::Exited,
        model::InstanceState::Failed,
        model::InstanceState::Stopped,
        model::OutputStream::Stdout,
        model::OutputStream::Stderr,
        model::LogLine {
            stream: model::OutputStream::Stdout,
            text: String::new(),
        },
        model::ProcessExitCause::Unrequested,
        model::ProcessExitCause::RequestedStop,
        model::ProcessExit {
            code: 0,
            forced: false,
            cause: model::ProcessExitCause::Unrequested,
        },
        model::ProcessMetrics {
            cpu_percent: None,
            working_set_bytes: 0,
        },
        project,
    );

    // Public status is intentionally observable but not caller-constructible.
    fn status_accessors(status: &model::InstanceStatus) {
        let _: model::InstanceState = status.state();
        let _: Option<&model::ProcessExit> = status.exit();
    }
    let _ = status_accessors;

    let _ = (
        detect::PackageManager::Npm,
        detect::PackageManager::Pnpm,
        detect::PackageManager::Yarn,
        detect::PackageManager::Bun,
        detect::Detection {
            stack: model::DetectedStack::Unknown,
            command: None,
        },
    );
    let _ = detect::Detector;

    let (sender, _receiver) = mpsc::channel::<process::ProcessEvent>();
    let _ = sender;
    let _ = process::ProcessEvent::Line {
        instance_id: instance_id.clone(),
        line: model::LogLine {
            stream: model::OutputStream::Stderr,
            text: "line".into(),
        },
    };
    let _ = process::ProcessEvent::Exited {
        instance_id: instance_id.clone(),
        exit: model::ProcessExit {
            code: 1,
            forced: true,
            cause: model::ProcessExitCause::RequestedStop,
        },
    };

    let _ = model::LogLine {
        stream: model::OutputStream::Stdout,
        text: "line".into(),
    };
    let _ = store::ProjectSummary {
        project: model::Project {
            id: project_id,
            name: String::new(),
            root: PathBuf::new(),
            instances: Vec::new(),
            last_run: None,
        },
        has_saved_overrides: BTreeMap::new(),
    };
    let _ = urlscan::InstanceUrls {
        browser: None,
        expo: None,
    };
    let _ = session::SessionLogLine {
        line: model::LogLine {
            stream: model::OutputStream::Stdout,
            text: String::new(),
        },
        error_looking: false,
        save_error: None,
    };
    let _ = instance_id;
}

fn public_event_and_error_surfaces(
    instance_id: model::InstanceId,
    status: model::InstanceStatus,
    line: session::SessionLogLine,
    warning: session::LogOpenWarning,
    urls: urlscan::InstanceUrls,
) {
    let _ = session::SessionEventData::Status(status);
    let _ = session::SessionEventData::Log(line);
    let _ = session::SessionEventData::Urls(urls);
    let _ = session::SessionEvent {
        instance_id,
        data: session::SessionEventData::LogOpenWarning(warning),
    };
}

fn error_sources(
    detect_error: &detect::DetectError,
    process_error: &process::ProcessError,
    log_error: &logstore::LogStoreError,
    store_error: &store::StoreError,
    session_error: &session::SessionError,
) {
    let _: Option<&(dyn Error + 'static)> = detect_error.source();
    let _: Option<&(dyn Error + 'static)> = process_error.source();
    let _: Option<&(dyn Error + 'static)> = log_error.source();
    let _: Option<&(dyn Error + 'static)> = store_error.source();
    let _: Option<&(dyn Error + 'static)> = session_error.source();
}

fn public_error_variants() {
    let _ = model::IdError::Empty;
    let _ = detect::DetectError::Io {
        path: PathBuf::new(),
        source: std::io::Error::other(""),
    };
    let _ = logstore::LogStoreError::Io(std::io::Error::other(""));
    let _ = (
        process::ProcessError::Launch(std::io::Error::other("")),
        process::ProcessError::Stop(std::io::Error::other("")),
        process::ProcessError::InvalidRunToken,
        process::ProcessError::RunEnded,
        process::ProcessError::MetricsUnavailable,
    );
    let _ = session::SessionError::Unsupported;
    let _ = (
        store::StoreError::Io(std::io::Error::other("")),
        store::StoreError::VaultLocked,
        store::StoreError::NotFound,
        store::StoreError::AlreadyExists,
        store::StoreError::InvalidProject,
        store::StoreError::CorruptFile { backup: None },
        store::StoreError::UnsupportedVersion {
            backup: PathBuf::new(),
        },
        store::StoreError::VaultAuthenticationFailed,
        store::StoreError::CryptoFailure,
    );
}

fn public_method_signatures(
    project: model::Project,
    id: model::InstanceId,
    backend: &dyn process::ProcessBackend,
    logs: &logstore::LogStore,
    store: &mut store::ProjectStore,
    events: Sender<session::SessionEvent>,
    receiver: Receiver<session::SessionEvent>,
) {
    let mut session: session::Session<'_> =
        session::Session::new(project, backend, logs, store, events);
    let _: Result<(), session::SessionError> = session.run_all();
    let _: Result<(), session::SessionError> = session.stop_all();
    let _: Result<(), session::SessionError> = session.start(&id);
    let _: Result<(), session::SessionError> = session.stop(&id);
    let _: Result<(), session::SessionError> = session.restart(&id);
    let instance = model::Instance {
        id: id.clone(),
        name: String::new(),
        working_dir: PathBuf::new(),
        stack: model::DetectedStack::Unknown,
        command: model::Command {
            executable: PathBuf::new(),
            args: Vec::new(),
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    };
    let _: Result<(), session::SessionError> = session.add_instance(instance.clone());
    let _: Result<(), session::SessionError> = session.update_instance(instance);
    let _: Option<&model::InstanceStatus> = session.status(&id);
    let _: Option<&std::path::Path> = session.log_path(&id);
    let _: Option<model::ProcessMetrics> = session.metrics(&id);
    let _: Option<session::SessionEvent> = receiver.try_recv().ok();
}

fn process_trait_object_signatures(
    backend: &dyn process::ProcessBackend,
    instance: &model::Instance,
    handle: &dyn process::ProcessHandle,
    events: Sender<process::ProcessEvent>,
) {
    let _: Result<Box<dyn process::ProcessHandle>, process::ProcessError> =
        backend.start(instance, events);
    let _: Result<(), process::ProcessError> = backend.stop(handle);
    let _: Result<(), process::ProcessError> = backend.stop_all();
    let _: Result<model::ProcessMetrics, process::ProcessError> = backend.sample_metrics(handle);
}

fn store_and_scanner_signatures(
    store: &mut store::ProjectStore,
    project_id: &model::ProjectId,
    project: &model::Project,
    instance: &model::Instance,
    scanner: &mut urlscan::UrlScanner,
    line: &str,
) {
    let _: bool = store.is_unlocked();
    let _: Result<(), store::StoreError> = store.unlock("placeholder");
    let _: () = store.lock();
    let _: Result<Vec<store::ProjectSummary>, store::StoreError> = store.list();
    let _: Result<Vec<model::Project>, store::StoreError> = store.list_unlocked();
    let _: Result<(), store::StoreError> = store.add(project);
    let _: Result<(), store::StoreError> = store.add_metadata(project);
    let _: Result<(), store::StoreError> = store.add_instance_metadata(project_id, instance);
    let _: Result<(), store::StoreError> = store.update(project);
    let _: Result<(), store::StoreError> = store.update_metadata(project);
    let _: Result<(), store::StoreError> = store.remove(project_id);
    let _: &urlscan::InstanceUrls = scanner.current();
    let _: Option<urlscan::InstanceUrls> = scanner.scan(line);
}

fn detection_and_log_signatures(
    detector: &detect::Detector,
    folder: &std::path::Path,
    project_id: &model::ProjectId,
    instance_id: &model::InstanceId,
    line: &model::LogLine,
) {
    let _: Result<detect::Detection, detect::DetectError> = detector.detect(folder);
    let _: Result<detect::PackageManager, detect::DetectError> = detector.package_manager(folder);
    let _: Result<Vec<model::DetectedInstanceDraft>, detect::DetectError> =
        detector.suggest_instances(folder);
    let _: fn(PathBuf) -> logstore::LogStore = logstore::LogStore::new;
    let _: for<'a> fn(
        &'a logstore::LogStore,
        &'a model::ProjectId,
        &'a model::InstanceId,
    ) -> Result<logstore::LogFile, logstore::LogStoreError> = logstore::LogStore::open;
    let _: for<'a> fn(&'a logstore::LogFile) -> &'a std::path::Path = logstore::LogFile::path;
    let _: for<'a, 'b> fn(
        &'a mut logstore::LogFile,
        &'b model::LogLine,
    ) -> Result<(), logstore::LogStoreError> = logstore::LogFile::append;
    let _ = (project_id, instance_id, line);
}

fn scanner_classification_signatures(scanner: &mut urlscan::UrlScanner, line: &str) {
    let _: &urlscan::InstanceUrls = scanner.current();
    let _: Option<urlscan::InstanceUrls> = scanner.scan(line);
    let _: bool = classify::is_error_looking(line);
}

fn id_constructor_signatures() {
    let _: fn(String) -> Result<model::ProjectId, model::IdError> = model::ProjectId::new;
    let _: fn(String) -> Result<model::InstanceId, model::IdError> = model::InstanceId::new;
    let _: fn(&model::ProjectId) -> &str = model::ProjectId::as_str;
    let _: fn(&model::InstanceId) -> &str = model::InstanceId::as_str;
}

fn constructor_signatures() {
    let _: fn(PathBuf) -> store::ProjectStore = store::ProjectStore::open;
    let _: fn(Option<String>) -> urlscan::UrlScanner = urlscan::UrlScanner::new;
}

#[test]
#[allow(clippy::type_complexity)]
fn public_contract_helpers_compile() {
    let _: fn(model::ProjectId, model::InstanceId) = public_contract_types_compile_and_construct;
    let _: fn(
        model::InstanceId,
        model::InstanceStatus,
        session::SessionLogLine,
        session::LogOpenWarning,
        urlscan::InstanceUrls,
    ) = public_event_and_error_surfaces;
    let _: for<'a> fn(
        &'a detect::DetectError,
        &'a process::ProcessError,
        &'a logstore::LogStoreError,
        &'a store::StoreError,
        &'a session::SessionError,
    ) = error_sources;
    let _: fn() = public_error_variants;
    let _: fn(
        model::Project,
        model::InstanceId,
        &dyn process::ProcessBackend,
        &logstore::LogStore,
        &mut store::ProjectStore,
        Sender<session::SessionEvent>,
        Receiver<session::SessionEvent>,
    ) = public_method_signatures;
    let _: for<'a, 'b, 'c> fn(
        &'a dyn process::ProcessBackend,
        &'b model::Instance,
        &'c dyn process::ProcessHandle,
        Sender<process::ProcessEvent>,
    ) = process_trait_object_signatures;
    let _: for<'a, 'b, 'c, 'd> fn(
        &'a mut store::ProjectStore,
        &'b model::ProjectId,
        &'c model::Project,
        &'c model::Instance,
        &'d mut urlscan::UrlScanner,
        &'c str,
    ) = store_and_scanner_signatures;
    let _: for<'a, 'b, 'c> fn(
        &'a detect::Detector,
        &'b std::path::Path,
        &'c model::ProjectId,
        &'c model::InstanceId,
        &'c model::LogLine,
    ) = detection_and_log_signatures;
    let _: for<'a, 'b> fn(&'a mut urlscan::UrlScanner, &'b str) = scanner_classification_signatures;
    let _: fn() = id_constructor_signatures;
    let _: fn() = constructor_signatures;
}
