use stackpad_core::classify::is_error_looking;

#[test]
fn recognizes_error_tokens_case_insensitively() {
    for line in [
        "error: failed",
        "2 ERRORS found",
        "ERR! missing module",
        "Traceback (most recent call last)",
        "npm install failed; npm ERR!",
    ] {
        assert!(is_error_looking(line), "{line}");
    }
}

#[test]
fn rejects_benign_summaries_and_nonmatching_boundaries() {
    for line in [
        "0 errors",
        "No errors found",
        "[0 errors]",
        "[no errors]",
        "Build complete",
        "terror errorless",
        "0 errors, 0 warnings; no\terrors",
        "ERR !",
        "error_code",
        "error2",
        "2error",
        "tracebacks",
        "ERRx!",
    ] {
        assert!(!is_error_looking(line), "{line}");
    }
}

#[test]
fn actual_errors_after_benign_matches_still_classify_as_errors() {
    assert!(is_error_looking("0 errors; error: failed"));
    assert!(is_error_looking(
        "0 errors, 0 warnings; no errors; Traceback occurred"
    ));
    assert!(is_error_looking("no errors\nERROR: failed"));
}

#[test]
fn token_boundaries_use_ascii_word_bytes_and_whitespace() {
    for line in [
        "ERROR:", " error:", "\terror:", "\rerror:", "\nerror:", "_error", "error_", "9error",
        "error9",
    ] {
        assert_eq!(
            is_error_looking(line),
            matches!(
                line,
                "ERROR:" | " error:" | "\terror:" | "\rerror:" | "\nerror:"
            ),
            "{line:?}"
        );
    }
}

#[test]
fn ansi_sequences_are_not_stripped_before_classification() {
    assert!(!is_error_looking("\x1b[31merror: failed"));
}
