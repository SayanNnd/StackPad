pub struct InstanceUrls {
    pub browser: Option<String>,
    pub expo: Option<String>,
}

pub struct UrlScanner {
    current: InstanceUrls,
    browser_priority: u8,
}

impl UrlScanner {
    pub fn new(manual_url: Option<String>) -> Self {
        let (browser, expo, browser_priority) = match manual_url {
            Some(url)
                if starts_ascii_case_insensitive(url.as_bytes(), b"http://")
                    || starts_ascii_case_insensitive(url.as_bytes(), b"https://") =>
            {
                (Some(url), None, 3)
            }
            Some(url) if starts_ascii_case_insensitive(url.as_bytes(), b"exp://") => {
                (None, Some(url), 0)
            }
            _ => (None, None, 0),
        };
        Self {
            current: InstanceUrls { browser, expo },
            browser_priority,
        }
    }

    pub fn current(&self) -> &InstanceUrls {
        &self.current
    }

    pub fn scan(&mut self, line: &str) -> Option<InstanceUrls> {
        let text = strip_ansi(line);
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut label_priority = 2;
        let mut has_label = false;
        let mut changed = false;
        while i < bytes.len() {
            let at_boundary = i == 0 || !is_word_byte(bytes[i - 1]);
            if at_boundary && starts_ascii_case_insensitive(&bytes[i..], b"local:") {
                label_priority = 3;
                has_label = true;
                i += 6;
                continue;
            }
            if at_boundary && starts_ascii_case_insensitive(&bytes[i..], b"network:") {
                label_priority = 1;
                has_label = true;
                i += 8;
                continue;
            }
            let (scheme_len, is_expo) = if starts_ascii_case_insensitive(&bytes[i..], b"exp://") {
                (6, true)
            } else if starts_ascii_case_insensitive(&bytes[i..], b"http://") {
                (7, false)
            } else if starts_ascii_case_insensitive(&bytes[i..], b"https://") {
                (8, false)
            } else {
                i += 1;
                continue;
            };

            if i > 0
                && (is_word_byte(bytes[i - 1])
                    || (!has_label && matches!(bytes[i - 1], b':' | b'/')))
            {
                i += scheme_len;
                continue;
            }

            let start = i;
            let mut end = i;
            while end < bytes.len() && !matches!(bytes[end], b' ' | b'\t' | b'\r' | b'\n') {
                end += 1;
            }
            i = end;

            let mut candidate_end = end;
            while candidate_end > start
                && matches!(
                    bytes[candidate_end - 1],
                    b'.' | b',' | b';' | b')' | b']' | b'}' | b'"' | b'\'' | b'>'
                )
            {
                candidate_end -= 1;
            }
            let candidate = &text[start..candidate_end];
            let priority = label_priority;
            has_label = false;
            label_priority = 2;
            let authority_start = start + scheme_len;
            let authority_end = bytes[authority_start..candidate_end]
                .iter()
                .position(|byte| matches!(byte, b'/' | b'?' | b'#'))
                .map_or(candidate_end, |offset| authority_start + offset);
            let authority = &text[authority_start..authority_end];
            if is_expo {
                if !authority.is_empty() && self.current.expo.is_none() {
                    self.current.expo = Some(candidate.to_owned());
                    changed = true;
                }
            } else if (valid_port(authority, "localhost")
                || valid_port(authority, "127.0.0.1")
                || valid_port(authority, "[::1]"))
                && priority > self.browser_priority
            {
                self.browser_priority = priority;
                if self.current.browser.as_deref() != Some(candidate) {
                    self.current.browser = Some(candidate.to_owned());
                    changed = true;
                }
            }
        }
        changed.then(|| InstanceUrls {
            browser: self.current.browser.clone(),
            expo: self.current.expo.clone(),
        })
    }
}

fn strip_ansi(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut output = String::with_capacity(line.len());
    let mut i = 0;
    let mut copied_until = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b && bytes.get(i + 1) == Some(&b'[') {
            output.push_str(&line[copied_until..i]);
            i += 2;
            while i < bytes.len() && (0x30..=0x3f).contains(&bytes[i]) {
                i += 1;
            }
            while i < bytes.len() && (0x20..=0x2f).contains(&bytes[i]) {
                i += 1;
            }
            if i < bytes.len() && (0x40..=0x7e).contains(&bytes[i]) {
                i += 1;
            }
            copied_until = i;
        } else {
            i += 1;
        }
    }
    output.push_str(&line[copied_until..]);
    output
}

fn starts_ascii_case_insensitive(text: &[u8], prefix: &[u8]) -> bool {
    text.len() >= prefix.len()
        && text[..prefix.len()]
            .iter()
            .zip(prefix)
            .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn valid_port(authority: &str, host: &str) -> bool {
    if authority.len() <= host.len()
        || !authority.is_char_boundary(host.len())
        || !authority[..host.len()].eq_ignore_ascii_case(host)
        || authority.as_bytes()[host.len()] != b':'
    {
        return false;
    }
    let port = &authority[host.len() + 1..];
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    port.parse::<u32>()
        .is_ok_and(|port| (1..=65535).contains(&port))
}
