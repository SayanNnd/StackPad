use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use stackpad_core::{
    logstore::LogStore,
    model::{InstanceId, ProjectId},
};

struct TempDirectory(PathBuf);

impl TempDirectory {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("stackpad-logstore-{}-{unique}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn id<T>(
    value: &str,
    constructor: impl FnOnce(String) -> Result<T, stackpad_core::model::IdError>,
) -> T {
    constructor(value.to_owned()).unwrap()
}

fn hex_id(value: &str) -> String {
    let mut encoded = String::from("x");
    for byte in value.as_bytes() {
        encoded.push_str(&format!("{byte:02x}"));
    }
    encoded
}

fn assert_log_basename(path: &std::path::Path, project: &str, instance: &str) {
    let name = path.file_name().unwrap().to_str().unwrap();
    let stem = name.strip_suffix(".log").unwrap();
    let mut parts = stem.split('_');
    assert_eq!(parts.next(), Some(hex_id(project).as_str()));
    assert_eq!(parts.next(), Some(hex_id(instance).as_str()));

    let timestamp = parts.next().unwrap();
    assert_eq!(timestamp.len(), 19);
    assert_eq!(&timestamp[8..9], "T");
    assert_eq!(&timestamp[18..19], "Z");
    assert!(
        timestamp
            .bytes()
            .enumerate()
            .all(|(index, byte)| index == 8 || index == 18 || byte.is_ascii_digit()),
        "invalid UTC timestamp: {timestamp}"
    );

    let collision_index = parts.next().unwrap();
    assert!(!collision_index.is_empty());
    assert!(collision_index.bytes().all(|byte| byte.is_ascii_digit()));
    assert!(parts.next().is_none());
}

#[test]
fn creates_nested_directory_and_opens_a_real_per_instance_file() {
    let temp = TempDirectory::new();
    let directory = temp.0.join("nested").join("logs");
    let store = LogStore::new(directory.clone());
    let project = id("project", ProjectId::new);
    let first_instance = id("dev", InstanceId::new);
    let second_instance = id("test", InstanceId::new);

    let first = store.open(&project, &first_instance).unwrap();
    let second = store.open(&project, &second_instance).unwrap();

    assert!(directory.is_dir());
    assert!(first.path().is_file());
    assert!(second.path().is_file());
    assert_eq!(first.path().parent(), Some(directory.as_path()));
    assert_eq!(second.path().parent(), Some(directory.as_path()));
    assert_ne!(first.path(), second.path());
    assert_log_basename(first.path(), "project", "dev");
    assert_log_basename(second.path(), "project", "test");
}

#[test]
fn adversarial_ids_remain_encoded_filename_components() {
    let temp = TempDirectory::new();
    let directory = temp.0.join("logs");
    let store = LogStore::new(directory.clone());
    let ids = [
        "../outside",
        "a/b",
        r"a\b",
        "CON",
        "NUL.txt",
        "name:with*reserved?chars",
    ];

    for raw in ids {
        let project = id(raw, ProjectId::new);
        let instance = id(raw, InstanceId::new);
        let file = store.open(&project, &instance).unwrap();
        assert!(file.path().is_file(), "missing log for ID {raw:?}");
        assert_eq!(file.path().parent(), Some(directory.as_path()));
        assert!(file.path().file_name().is_some());
        assert_log_basename(file.path(), raw, raw);
    }
    assert!(!temp.0.join("outside").exists());
}

#[test]
fn same_instance_id_in_different_projects_gets_a_distinct_filename() {
    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let instance = id("shared", InstanceId::new);
    let first_project = id("first", ProjectId::new);
    let second_project = id("second", ProjectId::new);

    let first = store.open(&first_project, &instance).unwrap();
    let second = store.open(&second_project, &instance).unwrap();

    assert_ne!(first.path().file_name(), second.path().file_name());
    assert_log_basename(first.path(), "first", "shared");
    assert_log_basename(second.path(), "second", "shared");
}

#[test]
fn rapid_opens_never_replace_an_existing_log() {
    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let project = id("project", ProjectId::new);
    let instance = id("instance", InstanceId::new);

    let first = store.open(&project, &instance).unwrap();
    fs::write(first.path(), b"preserve this log").unwrap();
    let second = store.open(&project, &instance).unwrap();

    assert_ne!(first.path(), second.path());
    assert_log_basename(first.path(), "project", "instance");
    assert_log_basename(second.path(), "project", "instance");
    assert_eq!(fs::read(first.path()).unwrap(), b"preserve this log");
    assert!(second.path().is_file());
}

#[test]
fn appends_timestamped_stream_tagged_lines_without_mutating_them() {
    use stackpad_core::model::{LogLine, OutputStream};

    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let project = id("project", ProjectId::new);
    let instance = id("instance", InstanceId::new);
    let lines = [
        LogLine {
            stream: OutputStream::Stdout,
            text: "VITE ready at http://localhost:5173".to_owned(),
        },
        LogLine {
            stream: OutputStream::Stderr,
            text: "⚠ build warning: café".to_owned(),
        },
        LogLine {
            stream: OutputStream::Stdout,
            text: "ready".to_owned(),
        },
    ];
    let originals = lines.clone();
    let path;
    {
        let mut file = store.open(&project, &instance).unwrap();
        path = file.path().to_owned();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        for line in &lines {
            file.append(line).unwrap();
        }
    }

    assert_eq!(lines, originals, "append must not mutate borrowed lines");
    let contents = fs::read_to_string(path).unwrap();
    let records: Vec<_> = contents.lines().collect();
    assert_eq!(records.len(), lines.len());
    for (record, suffix) in records.iter().zip([
        "[stdout] VITE ready at http://localhost:5173",
        "[stderr] ⚠ build warning: café",
        "[stdout] ready",
    ]) {
        let (timestamp, saved) = record.split_once(' ').unwrap();
        let bytes = timestamp.as_bytes();
        assert_eq!(
            bytes.len(),
            24,
            "timestamp must include 3 millisecond digits"
        );
        for (index, expected) in [
            (4, b'-'),
            (7, b'-'),
            (10, b'T'),
            (13, b':'),
            (16, b':'),
            (19, b'.'),
            (23, b'Z'),
        ] {
            assert_eq!(bytes[index], expected, "invalid UTC timestamp: {timestamp}");
        }
        assert!(
            bytes.iter().enumerate().all(|(index, byte)| {
                [4, 7, 10, 13, 16, 19, 23].contains(&index) || byte.is_ascii_digit()
            }),
            "invalid UTC timestamp: {timestamp}"
        );
        assert_eq!(saved, suffix);
    }
    assert!(contents.ends_with('\n'));
}

#[test]
fn caps_saved_output_at_20_mb_with_one_truncation_marker() {
    use stackpad_core::model::{LogLine, OutputStream};

    const CAP: usize = 20_000_000;
    const MARKER: &[u8] = b"[log truncated]\n";

    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let project = id("project", ProjectId::new);
    let instance = id("instance", InstanceId::new);

    let mut sample = store.open(&project, &instance).unwrap();
    sample
        .append(&LogLine {
            stream: OutputStream::Stdout,
            text: "x".to_owned(),
        })
        .unwrap();
    let sample_record = fs::read(sample.path()).unwrap();
    let record_prefix = sample_record.len() - 2; // Excludes payload and newline.
    drop(sample);

    let mut file = store.open(&project, &instance).unwrap();
    let path = file.path().to_owned();
    let payload_size = CAP - MARKER.len() - record_prefix - 1;
    let boundary = LogLine {
        stream: OutputStream::Stdout,
        text: "a".repeat(payload_size),
    };
    file.append(&boundary).unwrap();
    assert_eq!(boundary.text.len(), payload_size);
    assert!(boundary.text.bytes().all(|byte| byte == b'a'));
    assert_eq!(
        fs::metadata(&path).unwrap().len() as usize,
        CAP - MARKER.len()
    );

    let overflow = LogLine {
        stream: OutputStream::Stderr,
        text: "must not be saved".to_owned(),
    };
    let original_overflow = overflow.clone();
    file.append(&overflow).unwrap();
    assert_eq!(overflow, original_overflow);
    assert_eq!(fs::metadata(&path).unwrap().len() as usize, CAP);

    for text in ["later", "also ignored"] {
        let line = LogLine {
            stream: OutputStream::Stdout,
            text: text.to_owned(),
        };
        let original = line.clone();
        file.append(&line).unwrap();
        assert_eq!(line, original);
        assert!(fs::metadata(&path).unwrap().len() <= CAP as u64);
    }

    let saved = fs::read(&path).unwrap();
    assert_eq!(saved.len(), CAP);
    assert!(saved.ends_with(MARKER));
    assert_eq!(
        saved
            .windows(MARKER.len())
            .filter(|window| *window == MARKER)
            .count(),
        1
    );
}

#[test]
fn first_over_cap_line_writes_only_marker_and_later_appends_are_noops() {
    use stackpad_core::model::{LogLine, OutputStream};

    const CAP: usize = 20_000_000;
    const MARKER: &[u8] = b"[log truncated]\n";

    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let project = id("project", ProjectId::new);
    let instance = id("instance", InstanceId::new);
    let mut file = store.open(&project, &instance).unwrap();
    let path = file.path().to_owned();
    let huge = LogLine {
        stream: OutputStream::Stderr,
        text: "z".repeat(CAP + 1),
    };

    file.append(&huge).unwrap();
    assert_eq!(huge.text.len(), CAP + 1);
    assert!(huge.text.bytes().all(|byte| byte == b'z'));
    assert_eq!(fs::read(&path).unwrap(), MARKER);

    let later = LogLine {
        stream: OutputStream::Stdout,
        text: "ignored".to_owned(),
    };
    let original_later = later.clone();
    file.append(&later).unwrap();
    assert_eq!(later, original_later);
    assert_eq!(fs::metadata(&path).unwrap().len(), MARKER.len() as u64);
}

#[test]
fn caps_multibyte_utf8_by_serialized_bytes_before_writing_marker() {
    use stackpad_core::model::{LogLine, OutputStream};

    const CAP: usize = 20_000_000;
    const MARKER: &[u8] = b"[log truncated]\n";

    let temp = TempDirectory::new();
    let store = LogStore::new(temp.0.clone());
    let project = id("project", ProjectId::new);
    let instance = id("instance", InstanceId::new);
    let mut sample = store.open(&project, &instance).unwrap();
    sample
        .append(&LogLine {
            stream: OutputStream::Stdout,
            text: "x".to_owned(),
        })
        .unwrap();
    let record_prefix = fs::read(sample.path()).unwrap().len() - 2;
    drop(sample);

    let mut file = store.open(&project, &instance).unwrap();
    let path = file.path().to_owned();
    let payload_bytes = CAP - MARKER.len() - record_prefix - 1;
    let mut payload = String::with_capacity(payload_bytes);
    if !payload_bytes.is_multiple_of(2) {
        payload.push('a');
    }
    for _ in 0..(payload_bytes / 2) {
        payload.push('é');
    }
    let line = LogLine {
        stream: OutputStream::Stdout,
        text: payload,
    };
    assert_eq!(line.text.len(), payload_bytes);
    file.append(&line).unwrap();
    assert_eq!(line.text.len(), payload_bytes);
    assert!(line.text.starts_with(if payload_bytes.is_multiple_of(2) {
        "é"
    } else {
        "a"
    }));
    assert!(line.text.ends_with('é'));
    assert_eq!(
        line.text.chars().filter(|&ch| ch == 'é').count(),
        payload_bytes / 2
    );
    assert_eq!(
        line.text.chars().filter(|&ch| ch == 'a').count(),
        payload_bytes % 2
    );
    assert_eq!(
        fs::metadata(&path).unwrap().len() as usize,
        CAP - MARKER.len()
    );

    let overflow = LogLine {
        stream: OutputStream::Stderr,
        text: "overflow".to_owned(),
    };
    let original_overflow = overflow.text.clone();
    file.append(&overflow).unwrap();
    assert_eq!(overflow.text, original_overflow);

    let saved = fs::read(&path).unwrap();
    assert!(saved.len() <= CAP);
    assert!(saved.ends_with(MARKER));
    assert_eq!(
        saved
            .windows(MARKER.len())
            .filter(|window| *window == MARKER)
            .count(),
        1
    );
}
