use std::path::PathBuf;

// Five ancestors reach the profile directory from `build/<crate>/<hash>/out`.
const SEARCH_ANCESTORS: usize = 5;

pub fn resolve() -> PathBuf {
    let executable = std::env::current_exe().expect("test executable path");
    for directory in executable.ancestors().skip(1).take(SEARCH_ANCESTORS) {
        let candidate = directory.join("stackpad-testhelper.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    panic!(
        "stackpad-testhelper.exe not found in the test executable's {SEARCH_ANCESTORS} nearest parent directories (test executable: {})",
        executable.display()
    );
}
