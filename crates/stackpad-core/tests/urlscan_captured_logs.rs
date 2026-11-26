use stackpad_core::urlscan::UrlScanner;
use std::{fs, path::PathBuf};

fn fixture_lines(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/logs")
        .join(name);
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(str::to_owned)
        .collect()
}

fn scan_fixture(name: &str, scanner: &mut UrlScanner) -> bool {
    let mut changed = false;
    for line in fixture_lines(name) {
        changed = scanner.scan(&line).is_some() || changed;
    }
    changed
}

#[test]
fn captured_vite_log_scans_local_browser_url() {
    let mut scanner = UrlScanner::new(None);
    assert!(scan_fixture("vite.log", &mut scanner));
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
}

#[test]
fn captured_next_log_scans_local_browser_url() {
    let mut scanner = UrlScanner::new(None);
    assert!(scan_fixture("next.log", &mut scanner));
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:3000")
    );
}

#[test]
fn captured_expo_log_scans_expo_address() {
    let mut scanner = UrlScanner::new(None);
    assert!(scan_fixture("expo.log", &mut scanner));
    assert_eq!(
        scanner.current().expo.as_deref(),
        Some("exp://192.168.1.10:19000")
    );
}

#[test]
fn captured_node_log_scans_ephemeral_loopback_url() {
    let mut scanner = UrlScanner::new(None);
    assert!(scan_fixture("node.log", &mut scanner));
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://127.0.0.1:60753/")
    );
}
