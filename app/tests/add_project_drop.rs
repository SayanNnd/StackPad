use std::path::{Path, PathBuf};

use stackpad_app::{CommandError, detect_dropped_project, detect_project};

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tests/fixtures")
        .join(path)
}

#[test]
fn one_folder_drop_uses_the_same_detection_as_browse() {
    let folder = fixture("vite-react");

    let dropped = detect_dropped_project(std::slice::from_ref(&folder)).unwrap();
    let browsed = detect_project(&folder).unwrap();

    assert_eq!(dropped, browsed);
}

#[test]
fn dropped_file_is_rejected_with_clear_message() {
    let file = fixture("vite-react/package.json");

    let error = detect_dropped_project(std::slice::from_ref(&file)).unwrap_err();
    let error: &CommandError = &error;

    assert_eq!(error.code, "invalid_request");
    assert_eq!(error.message, "Drop exactly one project folder.");
}

#[test]
fn multiple_dropped_items_are_rejected_with_clear_message() {
    let folders = [fixture("vite-react"), fixture("unknown")];

    let error = detect_dropped_project(&folders).unwrap_err();
    let error: &CommandError = &error;

    assert_eq!(error.code, "invalid_request");
    assert_eq!(error.message, "Drop exactly one project folder.");
}
