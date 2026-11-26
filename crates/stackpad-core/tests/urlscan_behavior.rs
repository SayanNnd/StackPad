use stackpad_core::urlscan::UrlScanner;

#[test]
fn scans_local_http_hosts_and_valid_ports() {
    for host in ["localhost", "127.0.0.1"] {
        for port in [1, 80, 65535] {
            let url = format!("http://{host}:{port}/path");
            let mut scanner = UrlScanner::new(None);
            assert!(scanner.scan(&url).is_some(), "{url}");
            assert_eq!(scanner.current().browser.as_deref(), Some(url.as_str()));
        }
    }

    let mut uppercase = UrlScanner::new(None);
    assert!(uppercase.scan("HTTP://LOCALHOST:3000/").is_some());
    assert_eq!(
        uppercase.current().browser.as_deref(),
        Some("HTTP://LOCALHOST:3000/")
    );
}

#[test]
fn rejects_nonlocal_hosts_and_invalid_ports() {
    for url in [
        "http://192.168.1.2:3000/",
        "http://localhost/",
        "http://localhost:0/",
        "http://localhost:65536/",
        "http://localhost:text/",
        "http://localhost:5173:9000/",
        "http://localhost:+3000/",
        "http://localhost:99999999999999999999999/",
    ] {
        let mut scanner = UrlScanner::new(None);
        assert!(scanner.scan(url).is_none(), "{url}");
        assert!(scanner.current().browser.is_none(), "{url}");
    }
}

#[test]
fn scans_local_https_and_trims_trailing_wrappers_and_punctuation() {
    let mut scanner = UrlScanner::new(None);
    let url = "https://localhost:8443/app?q=ok#view";
    assert!(
        scanner
            .scan("URL: (https://localhost:8443/app?q=ok#view).")
            .is_some()
    );
    assert_eq!(scanner.current().browser.as_deref(), Some(url));

    let mut quoted = UrlScanner::new(None);
    assert!(
        quoted
            .scan("URL: \"https://localhost:8443/a?b=2#c\"")
            .is_some()
    );
    assert_eq!(
        quoted.current().browser.as_deref(),
        Some("https://localhost:8443/a?b=2#c")
    );
}

#[test]
fn strips_ansi_csi_from_urls() {
    let mut scanner = UrlScanner::new(None);
    assert!(
        scanner
            .scan("\x1b[38:2::255:0:0mhttp://localhost:5173/\x1b[?25l")
            .is_some()
    );
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
}

#[test]
fn nested_url_text_does_not_create_a_false_local_match() {
    let mut path = UrlScanner::new(None);
    let url = "http://localhost:3000/path/https://localhost:4000/inner";
    assert!(path.scan(url).is_some());
    assert_eq!(path.current().browser.as_deref(), Some(url));

    let mut query = UrlScanner::new(None);
    assert!(
        query
            .scan("https://example.org/?next=http://localhost:3000")
            .is_none()
    );
    assert!(query.current().browser.is_none());
}

#[test]
fn url_boundaries_follow_legacy_bytewise_ascii_behavior() {
    let mut utf8_prefix = UrlScanner::new(None);
    assert!(utf8_prefix.scan("éhttp://localhost:3000/").is_some());
    assert_eq!(
        utf8_prefix.current().browser.as_deref(),
        Some("http://localhost:3000/")
    );

    for line in ["nothttp://localhost:3000/", "http://localhost:3000é"] {
        let mut scanner = UrlScanner::new(None);
        assert!(scanner.scan(line).is_none(), "{line}");
        assert!(scanner.current().browser.is_none(), "{line}");
    }
}

#[test]
fn local_beats_network_on_same_line_and_across_lines() {
    let mut same_line = UrlScanner::new(None);
    assert!(
        same_line
            .scan("Network: http://127.0.0.1:3000/ Local: http://localhost:5173/")
            .is_some()
    );
    assert_eq!(
        same_line.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );

    let mut across_lines = UrlScanner::new(None);
    assert!(
        across_lines
            .scan("Network: http://127.0.0.1:3000/")
            .is_some()
    );
    assert_eq!(
        across_lines.current().browser.as_deref(),
        Some("http://127.0.0.1:3000/")
    );
    assert!(across_lines.scan("Local: http://localhost:5173/").is_some());
    assert_eq!(
        across_lines.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
}

#[test]
fn unlabeled_url_upgrades_network_and_first_equal_priority_wins() {
    let mut scanner = UrlScanner::new(None);
    assert!(scanner.scan("Network: http://127.0.0.1:3000/").is_some());
    assert!(scanner.scan("http://localhost:4000/").is_some());
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:4000/")
    );

    let mut equal = UrlScanner::new(None);
    assert!(
        equal
            .scan("http://localhost:3000/first, then http://localhost:4000/second")
            .is_some()
    );
    assert_eq!(
        equal.current().browser.as_deref(),
        Some("http://localhost:3000/first")
    );
}

#[test]
fn same_value_local_upgrade_does_not_notify() {
    let mut scanner = UrlScanner::new(None);
    assert!(scanner.scan("Network: http://localhost:5173/").is_some());
    assert!(scanner.scan("Local: http://localhost:5173/").is_none());
    assert!(scanner.scan("http://127.0.0.1:3000/").is_none());
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
}

#[test]
fn manual_browser_url_is_case_insensitive_and_preserves_original_text() {
    let mut scanner = UrlScanner::new(Some("HTTP://localhost:8080/Original".into()));
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("HTTP://localhost:8080/Original")
    );
    assert!(scanner.scan("http://localhost:3000/").is_none());
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("HTTP://localhost:8080/Original")
    );
}

#[test]
fn invalid_urls_do_not_leak_labels_to_later_valid_urls() {
    let mut scanner = UrlScanner::new(None);
    let invalid_tokens = format!(
        "{}Local: http://localhost:5173/ready",
        "http://localhost:invalid ".repeat(4096)
    );
    assert!(scanner.scan(&invalid_tokens).is_some());
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/ready")
    );

    let mut invalid_then_network = UrlScanner::new(None);
    assert!(
        invalid_then_network
            .scan("Local: http://localhost:invalid Network: http://127.0.0.1:3000/")
            .is_some()
    );
    assert_eq!(
        invalid_then_network.current().browser.as_deref(),
        Some("http://127.0.0.1:3000/")
    );

    let mut invalid_then_unlabeled = UrlScanner::new(None);
    assert!(
        invalid_then_unlabeled
            .scan("Local: http://localhost:invalid http://127.0.0.1:3000/")
            .is_some()
    );
    assert_eq!(
        invalid_then_unlabeled.current().browser.as_deref(),
        Some("http://127.0.0.1:3000/")
    );
    assert!(
        invalid_then_unlabeled
            .scan("Local: http://localhost:4000/")
            .is_some()
    );
    assert_eq!(
        invalid_then_unlabeled.current().browser.as_deref(),
        Some("http://localhost:4000/")
    );
}

#[test]
fn label_and_url_tokens_require_legacy_boundaries() {
    let mut scanner = UrlScanner::new(None);
    assert!(
        scanner
            .scan("Networked: http://localhost:3000/ Locality: http://localhost:4000/")
            .is_some()
    );
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:3000/")
    );

    let mut embedded = UrlScanner::new(None);
    assert!(embedded.scan("prefixhttp://localhost:3000/").is_none());
    assert!(embedded.current().browser.is_none());
}

#[test]
fn expo_is_first_wins_and_independent_of_browser() {
    let mut scanner = UrlScanner::new(None);
    assert!(
        scanner
            .scan("Metro waiting on exp://192.168.1.4:8081")
            .is_some()
    );
    assert_eq!(
        scanner.current().expo.as_deref(),
        Some("exp://192.168.1.4:8081")
    );
    assert!(scanner.scan("http://localhost:5173/").is_some());
    assert!(scanner.scan("exp://192.168.1.5:8082").is_none());
    assert_eq!(
        scanner.current().expo.as_deref(),
        Some("exp://192.168.1.4:8081")
    );
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
}

#[test]
fn selects_browser_and_expo_urls_from_one_line() {
    let mut scanner = UrlScanner::new(None);
    let snapshot = scanner
        .scan("Local: http://localhost:5173/ Metro: exp://192.168.1.4:8081")
        .expect("line should update both URL slots");
    assert_eq!(snapshot.browser.as_deref(), Some("http://localhost:5173/"));
    assert_eq!(snapshot.expo.as_deref(), Some("exp://192.168.1.4:8081"));
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );
    assert_eq!(
        scanner.current().expo.as_deref(),
        Some("exp://192.168.1.4:8081")
    );
}

#[test]
fn manual_url_overrides_only_its_matching_slot_and_preserves_original_case() {
    let mut manual_browser = UrlScanner::new(Some("HTTP://localhost:8080/Manual".into()));
    assert!(
        manual_browser
            .scan("https://localhost:3000/ http://localhost:4000/ exp://192.168.1.3:8081")
            .is_some()
    );
    assert_eq!(
        manual_browser.current().browser.as_deref(),
        Some("HTTP://localhost:8080/Manual")
    );
    assert_eq!(
        manual_browser.current().expo.as_deref(),
        Some("exp://192.168.1.3:8081")
    );

    let mut manual_expo = UrlScanner::new(Some("EXP://192.168.1.9:8081".into()));
    assert!(manual_expo.scan("http://127.0.0.1:3000/").is_some());
    assert!(manual_expo.scan("exp://192.168.1.3:8081").is_none());
    assert_eq!(
        manual_expo.current().browser.as_deref(),
        Some("http://127.0.0.1:3000/")
    );
    assert_eq!(
        manual_expo.current().expo.as_deref(),
        Some("EXP://192.168.1.9:8081")
    );
}

#[test]
fn expo_rejects_empty_authority() {
    let mut scanner = UrlScanner::new(None);
    assert!(scanner.scan("exp:///path").is_none());
    assert!(scanner.current().expo.is_none());
}

#[test]
fn expo_consumes_local_label_before_following_unlabeled_browser_url() {
    let mut scanner = UrlScanner::new(None);
    assert!(
        scanner
            .scan("Local: exp://192.168.1.4:8081 http://localhost:5173/")
            .is_some()
    );
    assert_eq!(
        scanner.current().expo.as_deref(),
        Some("exp://192.168.1.4:8081")
    );
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:5173/")
    );

    assert!(scanner.scan("Local: http://localhost:4173/").is_some());
    assert_eq!(
        scanner.current().browser.as_deref(),
        Some("http://localhost:4173/")
    );
}
