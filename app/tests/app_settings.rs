use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use stackpad_app::AppState;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("stackpad-app-settings-{}-{id}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn default_add_project_folder_persists_and_can_be_cleared() {
    let temp = TempDir::new();
    let store_path = temp.0.join("profile").join("projects.json");
    let selected = temp.0.join("chosen-folder");
    fs::create_dir(&selected).unwrap();

    let state = AppState::open(store_path.clone());
    state
        .app_settings_set_default_add_project_folder(Some(selected.clone()))
        .unwrap();
    assert_eq!(
        state.app_settings_get().unwrap().default_add_project_folder,
        Some(selected.clone())
    );
    drop(state);

    let state = AppState::open(store_path.clone());
    assert_eq!(
        state.app_settings_get().unwrap().default_add_project_folder,
        Some(selected)
    );
    state
        .app_settings_set_default_add_project_folder(None)
        .unwrap();
    drop(state);

    assert_eq!(
        AppState::open(store_path)
            .app_settings_get()
            .unwrap()
            .default_add_project_folder,
        None
    );
}

#[test]
fn invalid_default_add_project_folder_is_rejected_without_replacing_saved_value() {
    let temp = TempDir::new();
    let store_path = temp.0.join("profile").join("projects.json");
    let selected = temp.0.join("chosen-folder");
    fs::create_dir(&selected).unwrap();
    let state = AppState::open(store_path);
    state
        .app_settings_set_default_add_project_folder(Some(selected.clone()))
        .unwrap();

    assert!(
        state
            .app_settings_set_default_add_project_folder(Some(temp.0.join("missing")))
            .is_err()
    );
    assert_eq!(
        state.app_settings_get().unwrap().default_add_project_folder,
        Some(selected)
    );
}

#[test]
fn open_logs_folder_uses_the_configured_stackpad_logs_directory() {
    let temp = TempDir::new();
    let store_path = temp.0.join("profile").join("projects.json");
    let expected_logs = store_path.with_extension("logs");
    let opened = Arc::new(Mutex::new(Vec::<PathBuf>::new()));
    let opened_by_callback = opened.clone();
    let state = AppState::open(store_path);

    state
        .open_logs_folder(move |path| {
            opened_by_callback.lock().unwrap().push(path.to_path_buf());
            Ok(())
        })
        .unwrap();

    assert_eq!(*opened.lock().unwrap(), [expected_logs]);
}
