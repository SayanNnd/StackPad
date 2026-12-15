const MAX_LINE_BYTES: usize = 4096;
const HEADING: &str =
    "Your quick Tunnel has been created! Visit it at (it may take some time to be reachable):";

#[derive(Default)]
pub(super) struct StartupOutput {
    announcement: Announcement,
    registered: bool,
    reported: bool,
}

#[derive(Default)]
enum Announcement {
    #[default]
    WaitingForHeading,
    WaitingForUrl,
    WaitingForClosingBorder(String),
    Complete(String),
    Rejected(StartupError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StartupError {
    InvalidAnnouncement,
    DuplicateAnnouncement,
    OversizeLine,
}

impl StartupOutput {
    pub(super) fn observe(&mut self, line: &[u8]) -> Result<Option<&str>, StartupError> {
        if let Announcement::Rejected(error) = self.announcement {
            return Err(error);
        }
        if let Err(error) = self.record(line) {
            self.announcement = Announcement::Rejected(error);
            return Err(error);
        }
        if self.registered
            && !self.reported
            && let Announcement::Complete(url) = &self.announcement
        {
            self.reported = true;
            return Ok(Some(url));
        }
        Ok(None)
    }

    fn record(&mut self, line: &[u8]) -> Result<(), StartupError> {
        if line.len() > MAX_LINE_BYTES {
            return Err(StartupError::OversizeLine);
        }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(message) = info_message(line) else {
            return Ok(());
        };
        if let Some(row) = message.strip_prefix(b"|") {
            // Check the framing before decoding so invalid bytes in a candidate fail closed.
            let body = row
                .strip_suffix(b"|")
                .and_then(|body| std::str::from_utf8(body).ok())
                .map(|body| body.trim_matches(' '));
            if body == Some(HEADING) {
                if !matches!(self.announcement, Announcement::WaitingForHeading) {
                    return Err(StartupError::DuplicateAnnouncement);
                }
                self.announcement = Announcement::WaitingForUrl;
            } else if matches!(
                self.announcement,
                Announcement::WaitingForUrl | Announcement::WaitingForClosingBorder(_)
            ) {
                let url = body
                    .and_then(|body| super::public_preview_url(body).ok())
                    .ok_or(StartupError::InvalidAnnouncement)?;
                if matches!(self.announcement, Announcement::WaitingForClosingBorder(_)) {
                    return Err(StartupError::DuplicateAnnouncement);
                }
                self.announcement = Announcement::WaitingForClosingBorder(url.to_owned());
            }
        } else if is_banner_border(message) {
            match &mut self.announcement {
                Announcement::WaitingForUrl => return Err(StartupError::InvalidAnnouncement),
                Announcement::WaitingForClosingBorder(url) => {
                    self.announcement = Announcement::Complete(std::mem::take(url));
                }
                _ => {}
            }
        } else if is_registration(message) {
            self.registered = true;
        }
        Ok(())
    }
}

fn is_banner_border(message: &[u8]) -> bool {
    message
        .strip_prefix(b"+")
        .and_then(|rest| rest.strip_suffix(b"+"))
        .is_some_and(|dashes| !dashes.is_empty() && dashes.iter().all(|&byte| byte == b'-'))
}

fn info_message(line: &[u8]) -> Option<&[u8]> {
    let timestamp_format = b"0000-00-00T00:00:00Z";
    let (timestamp, rest) = line.split_at_checked(timestamp_format.len())?;
    timestamp
        .iter()
        .zip(timestamp_format)
        .all(|(actual, expected)| {
            if *expected == b'0' {
                actual.is_ascii_digit()
            } else {
                actual == expected
            }
        })
        .then_some(())?;
    rest.strip_prefix(b" INF ")
}

fn is_registration(message: &[u8]) -> bool {
    let Some(fields) = message
        .strip_prefix(b"Registered tunnel connection connIndex=0 connection=")
        .and_then(|fields| std::str::from_utf8(fields).ok())
    else {
        return false;
    };
    let Some((connection, fields)) = fields.split_once(' ') else {
        return false;
    };
    let uuid_format = b"00000000-0000-0000-0000-000000000000";
    if connection.len() != uuid_format.len()
        || !connection
            .bytes()
            .zip(uuid_format)
            .all(|(actual, expected)| {
                if *expected == b'-' {
                    actual == b'-'
                } else {
                    actual.is_ascii_hexdigit()
                }
            })
    {
        return false;
    }
    let fields = if let Some(fields) = fields.strip_prefix("event=0 ip=") {
        let Some((ip, fields)) = fields.split_once(' ') else {
            return false;
        };
        if ip.parse::<std::net::IpAddr>().is_err() {
            return false;
        }
        fields
    } else {
        fields
    };
    let Some((location, protocol)) = fields
        .strip_prefix("location=")
        .and_then(|fields| fields.split_once(" protocol="))
    else {
        return false;
    };
    !location.is_empty()
        && location
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && matches!(protocol, "quic" | "http2")
}

#[cfg(test)]
#[path = "../../tests/support/share_startup_cases.rs"]
mod tests;
