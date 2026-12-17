use super::{StartupError, StartupOutput};

const HEADING: &[u8] = b"2026-12-13T01:00:00Z INF | Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |";
const URL_ROW: &[u8] = b"2026-12-13T01:00:00Z INF |  https://preview.trycloudflare.com     |";
const BORDER: &[u8] = b"2026-12-13T01:00:00Z INF +-----------------------------------+";
const REGISTRATION: &[u8] = b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic";
const CONFIRMED_URL: &str = "https://preview.trycloudflare.com";

#[test]
fn returns_url_once_after_announcement_and_registration() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    assert_eq!(output.observe(BORDER), Ok(None));
    assert_eq!(output.observe(REGISTRATION), Ok(Some(CONFIRMED_URL)));
    assert_eq!(
        output.observe(b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=0 connection=01234567-89ab-cdef-0123-456789abcdef event=0 ip=192.0.2.1 location=lhr02 protocol=http2"),
        Ok(None)
    );
    assert_eq!(output.observe(REGISTRATION), Ok(None));
}

#[test]
fn rejects_tunnelmole_domain_from_quick_announcement() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    let candidate = b"2026-12-13T01:00:00Z INF |  https://preview.tunnelmole.net     |";
    assert_eq!(
        output.observe(candidate),
        Err(StartupError::InvalidAnnouncement)
    );
    assert_eq!(
        output.observe(BORDER),
        Err(StartupError::InvalidAnnouncement)
    );
    assert_eq!(
        output.observe(REGISTRATION),
        Err(StartupError::InvalidAnnouncement)
    );
}

#[test]
fn accepts_terminal_cr_when_registration_arrives_first() {
    let mut output = StartupOutput::default();
    let with_cr = |line: &[u8]| [line, b"\r"].concat();
    assert_eq!(output.observe(&with_cr(REGISTRATION)), Ok(None));
    assert_eq!(output.observe(&with_cr(REGISTRATION)), Ok(None));
    assert_eq!(output.observe(&with_cr(HEADING)), Ok(None));
    assert_eq!(output.observe(&with_cr(URL_ROW)), Ok(None));
    assert_eq!(output.observe(&with_cr(BORDER)), Ok(Some(CONFIRMED_URL)));
    assert_eq!(output.observe(&with_cr(REGISTRATION)), Ok(None));
}

#[test]
fn registration_first_without_an_info_closing_border_never_reports_url() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(REGISTRATION), Ok(None));
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    assert_eq!(
        output.observe(b"2026-12-13T01:00:00Z INF +------------------------------------"),
        Ok(None)
    );
    assert_eq!(
        output.observe(b"2026-12-13T01:00:00Z ERR +-----------------------------------+"),
        Ok(None)
    );
    assert_eq!(output.observe(REGISTRATION), Ok(None));
}

#[test]
fn registration_inside_the_banner_waits_for_its_closing_border() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    assert_eq!(output.observe(REGISTRATION), Ok(None));
    assert_eq!(output.observe(BORDER), Ok(Some(CONFIRMED_URL)));
    assert_eq!(output.observe(REGISTRATION), Ok(None));
}

#[test]
fn registration_first_rejects_an_extra_banner_row_without_reporting_url() {
    let bad_rows: &[(&[u8], StartupError)] = &[
        (URL_ROW, StartupError::DuplicateAnnouncement),
        (
            b"2026-12-13T01:00:00Z INF | malformed extra row |",
            StartupError::InvalidAnnouncement,
        ),
    ];
    for &(row, error) in bad_rows {
        let mut output = StartupOutput::default();
        let results = [REGISTRATION, HEADING, URL_ROW, row, BORDER, REGISTRATION]
            .map(|line| output.observe(line).map(|url| url.is_some()));
        assert_eq!(
            results,
            [
                Ok(false),
                Ok(false),
                Ok(false),
                Err(error),
                Err(error),
                Err(error),
            ],
            "{error:?} must be sticky and no step may expose a URL"
        );
    }
}

#[test]
fn malformed_extra_row_is_terminal_before_registration() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    for line in [
        b"2026-12-13T01:00:00Z INF | malformed extra row |".as_slice(),
        BORDER,
        REGISTRATION,
    ] {
        assert_eq!(output.observe(line), Err(StartupError::InvalidAnnouncement));
    }
}

#[test]
fn ignores_urls_outside_an_announcement_and_false_registrations() {
    let mut output = StartupOutput::default();
    let unrelated_lines: &[&[u8]] = &[
        b"2026-12-13T01:00:00Z INF For help visit https://example.com/private-value",
        b"2026-12-13T01:00:00Z INF Captured message=\"https://preview.trycloudflare.com\"",
        b"2026-12-13T01:00:00Z ERR | https://preview.trycloudflare.com |",
        b"2026-12-13T01:00:00Z ERR | Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |",
        b"2026-12-13T01:00:00Z INF Captured message=\"| Your quick Tunnel has been created! Visit it at (it may take some time to be reachable): |\"",
        URL_ROW,
        CONFIRMED_URL.as_bytes(),
    ];
    for (index, line) in unrelated_lines.iter().enumerate() {
        assert!(
            matches!(output.observe(line), Ok(None)),
            "unrelated line {index} must produce no value or error"
        );
    }

    assert_eq!(output.observe(HEADING), Ok(None));
    assert!(matches!(
        output.observe(b"2026-12-13T01:00:00Z ERR | https://example.com/private-value |"),
        Ok(None)
    ));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    let false_registrations: &[&[u8]] = &[
        b"2026-12-13T01:00:00Z INF Captured message=\"Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic\"",
        b"2026-12-13T01:00:00Z ERR Registered tunnel connection connIndex=0 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic",
        b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=1 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic",
        b"2026-12-13T01:00:00Z INF Registered tunnel connection connIndex=01 connection=00000000-0000-0000-0000-000000000000 location=lhr01 protocol=quic",
    ];
    for (index, line) in false_registrations.iter().enumerate() {
        assert!(
            matches!(output.observe(line), Ok(None)),
            "false registration {index} must produce no value or error"
        );
    }
    assert_eq!(output.observe(BORDER), Ok(None));
    assert_eq!(output.observe(REGISTRATION), Ok(Some(CONFIRMED_URL)));
}

#[test]
fn rejects_a_second_framed_announcement() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    assert_eq!(output.observe(BORDER), Ok(None));

    let duplicate = match output.observe(HEADING) {
        Ok(None) => {
            output.observe(b"2026-12-13T01:00:00Z INF | https://second.trycloudflare.com |")
        }
        result => result,
    };
    assert!(
        matches!(duplicate, Err(StartupError::DuplicateAnnouncement)),
        "second announcement must return a typed error without its URL"
    );
    assert_eq!(
        output.observe(REGISTRATION),
        Err(StartupError::DuplicateAnnouncement)
    );
}

#[test]
fn rejects_malformed_announcement_candidates_without_leaking_values() {
    let invalid_rows: &[&[u8]] = &[
        b"2026-12-13T01:00:00Z INF |  https://example.com/private-value   |",
        b"2026-12-13T01:00:00Z INF |  https://preview.trycloudflare.com.evil.test   |",
        b"2026-12-13T01:00:00Z INF |  https://preview.trycloudflare.com?token=private-value   |",
        b"2026-12-13T01:00:00Z INF |  https://preview.trycloudflare.com",
    ];
    for (index, line) in invalid_rows.iter().enumerate() {
        let mut output = StartupOutput::default();
        assert_eq!(output.observe(HEADING), Ok(None));
        assert!(
            matches!(output.observe(line), Err(StartupError::InvalidAnnouncement)),
            "invalid candidate {index} must return a typed error without its contents"
        );
        assert_eq!(
            output.observe(REGISTRATION),
            Err(StartupError::InvalidAnnouncement)
        );
    }
}

#[test]
fn rejects_invalid_utf8_in_an_announcement_candidate() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert!(
        matches!(
            output
                .observe(b"2026-12-13T01:00:00Z INF |  https://pre\xffview.trycloudflare.com   |"),
            Err(StartupError::InvalidAnnouncement)
        ),
        "invalid UTF-8 candidate must return a typed error without its contents"
    );
}

#[test]
fn rejects_oversized_lines_even_outside_an_announcement() {
    let mut output = StartupOutput::default();
    let mut line = vec![b'x'; 4096];
    assert_eq!(output.observe(&line), Ok(None));
    line.push(b'x');
    assert!(
        matches!(output.observe(&line), Err(StartupError::OversizeLine)),
        "4097-byte line must return a typed error without its contents"
    );
    for line in [HEADING, URL_ROW, BORDER, REGISTRATION] {
        assert_eq!(output.observe(line), Err(StartupError::OversizeLine));
    }
}

#[test]
fn closing_border_rejects_an_announcement_missing_its_url() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    for (line, message) in [
        (BORDER, "closing border must reject a banner without a URL"),
        (URL_ROW, "a later framed URL must not reopen the banner"),
        (REGISTRATION, "registration must not expose a later URL"),
    ] {
        assert!(
            matches!(output.observe(line), Err(StartupError::InvalidAnnouncement)),
            "{message}"
        );
    }
}

#[test]
fn rejects_a_second_url_in_the_same_announcement() {
    let mut output = StartupOutput::default();
    assert_eq!(output.observe(HEADING), Ok(None));
    assert_eq!(output.observe(URL_ROW), Ok(None));
    assert!(
        matches!(
            output.observe(URL_ROW),
            Err(StartupError::DuplicateAnnouncement)
        ),
        "two URL rows in one banner must return a typed error"
    );
    assert!(
        matches!(
            output.observe(REGISTRATION),
            Err(StartupError::DuplicateAnnouncement)
        ),
        "registration must not expose either URL after rejection"
    );
}
