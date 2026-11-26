pub fn is_error_looking(line: &str) -> bool {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if i > 0 && is_word(bytes[i - 1]) {
            i += 1;
            continue;
        }

        if token_matches(bytes, i, b"traceback") {
            return true;
        }
        if token_matches(bytes, i, b"err") && bytes.get(i + 3) == Some(&b'!') {
            return true;
        }

        let is_error = token_matches(bytes, i, b"error");
        let is_errors = token_matches(bytes, i, b"errors");
        if is_error || is_errors {
            let end = i + if is_errors { 6 } else { 5 };
            let mut previous_end = i;
            while previous_end > 0 && is_space(bytes[previous_end - 1]) {
                previous_end -= 1;
            }
            let separated = previous_end < i;
            let mut previous_start = previous_end;
            while previous_start > 0 && is_word(bytes[previous_start - 1]) {
                previous_start -= 1;
            }
            let previous = &bytes[previous_start..previous_end];
            let benign = separated
                && (previous == b"0"
                    || (previous.len() == 2
                        && previous[0].eq_ignore_ascii_case(&b'n')
                        && previous[1].eq_ignore_ascii_case(&b'o')));
            if !benign {
                return true;
            }
            i = end;
        } else {
            i += 1;
        }
    }
    false
}

fn token_matches(line: &[u8], start: usize, token: &[u8]) -> bool {
    let end = start + token.len();
    end <= line.len()
        && line[start..end]
            .iter()
            .zip(token)
            .all(|(byte, expected)| byte.eq_ignore_ascii_case(expected))
        && (end == line.len() || !is_word(line[end]))
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}
