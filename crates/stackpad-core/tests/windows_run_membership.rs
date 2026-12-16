#![cfg_attr(windows, windows_subsystem = "windows")]
#![cfg(windows)]

use std::{
    collections::BTreeMap,
    fs,
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use stackpad_core::{
    logstore::LogStore,
    model::{Command, DetectedStack, Instance, InstanceId, Project, ProjectId},
    process,
    session::{Session, SessionEventData},
    store::ProjectStore,
};

struct TempTree(std::path::PathBuf);

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn helper_exe() -> std::path::PathBuf {
    std::env::current_exe()
        .expect("test executable path")
        .parent()
        .expect("deps directory")
        .parent()
        .expect("profile directory")
        .join("stackpad-testhelper.exe")
}

fn instance(id: InstanceId, helper: &std::path::Path, cwd: &std::path::Path) -> Instance {
    Instance {
        id,
        name: "membership".into(),
        working_dir: cwd.to_path_buf(),
        stack: DetectedStack::Unknown,
        command: Command {
            executable: helper.to_path_buf(),
            args: vec!["spawn-cpu-child".into()],
        },
        flags: Vec::new(),
        environment: BTreeMap::new(),
        manual_url: None,
    }
}

#[test]
fn session_membership_tracks_live_run_job_and_descendant() {
    let helper = helper_exe();
    assert!(
        helper.is_file(),
        "build stackpad-testhelper before this test"
    );
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "stackpad-run-membership-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create temporary test directory");
    let _tree = TempTree(root.clone());
    let cwd = root.join("project");
    let logs_dir = root.join("logs");
    fs::create_dir_all(&cwd).expect("create project directory");
    fs::create_dir_all(&logs_dir).expect("create log directory");

    let target_id = InstanceId::new("membership-target".into()).expect("instance ID");
    let other_id = InstanceId::new("membership-other".into()).expect("other instance ID");
    let target = instance(target_id.clone(), &helper, &cwd);
    let other = instance(other_id.clone(), &helper, &cwd);
    let project = Project {
        id: ProjectId::new("membership-project".into()).expect("project ID"),
        name: "membership".into(),
        root: cwd.clone(),
        instances: vec![target, other],
        last_run: None,
    };
    let logs = LogStore::new(logs_dir);
    let mut store = ProjectStore::open(root.join("store.json"));
    let (events, _received) = mpsc::channel();
    let backend = process::make_windows_backend();
    let mut session = Session::new(project, &*backend, &logs, &mut store, events);

    assert!(
        session.run_process_membership(&target_id).is_none(),
        "membership capability must not exist before start"
    );

    session.start(&target_id).expect("start target");
    session.start(&other_id).expect("start second run");
    let membership = session
        .run_process_membership(&target_id)
        .expect("running session must expose membership predicate");

    let caller_pid = std::process::id();
    let pid_deadline = Instant::now() + Duration::from_secs(10);
    let mut descendant_pid = None;
    let mut other_pid = None;
    while descendant_pid.is_none() || other_pid.is_none() {
        assert!(Instant::now() < pid_deadline, "run PID logs timed out");
        match _received.recv_timeout(pid_deadline.saturating_duration_since(Instant::now())) {
            Ok(event) if event.instance_id == target_id && descendant_pid.is_none() => {
                if let SessionEventData::Log(log) = event.data {
                    descendant_pid = log.line.text.trim().parse::<u32>().ok();
                }
            }
            Ok(event) if event.instance_id == other_id && other_pid.is_none() => {
                if let SessionEventData::Log(log) = event.data {
                    other_pid = log.line.text.trim().parse::<u32>().ok();
                }
            }
            Ok(_) => {}
            Err(error) => panic!("target descendant PID was not logged: {error}"),
        }
    }
    let descendant_pid = descendant_pid.expect("PID received");
    let other_pid = other_pid.expect("second PID received");
    assert_ne!(descendant_pid, caller_pid);
    assert!(
        membership(descendant_pid),
        "live descendant must belong to run"
    );
    assert!(
        !membership(caller_pid),
        "live caller must not belong to run"
    );

    let other_membership = session
        .run_process_membership(&other_id)
        .expect("second running instance must expose membership predicate");
    assert!(
        !membership(other_pid),
        "second run PID must not belong to target"
    );
    assert!(
        other_membership(other_pid),
        "second PID belongs to second run"
    );

    session.stop(&target_id).expect("bounded stop target run");
    assert!(
        !membership(descendant_pid),
        "membership predicate must reject descendant after run stops"
    );
    session.stop(&other_id).expect("bounded stop second run");
}
