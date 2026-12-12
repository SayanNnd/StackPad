use crate::model::{InstanceId, LogLine, OutputStream, ProjectId};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
#[derive(Debug)]
pub enum LogStoreError {
    Io(std::io::Error),
}
basic_display!(LogStoreError, "log storage operation failed");
io_source!(LogStoreError, Self::Io(e) => e);
pub struct LogStore {
    directory: PathBuf,
}
pub struct LogFile {
    path: PathBuf,
    file: File,
    bytes_written: u64,
    truncated: bool,
}
const LOG_CAP: u64 = 20_000_000;
const TRUNCATION_MARKER: &[u8] = b"[log truncated]\n";
impl LogStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn open(
        &self,
        project: &ProjectId,
        instance: &InstanceId,
    ) -> Result<LogFile, LogStoreError> {
        self.open_run(&encode_id(project.as_str()), &encode_id(instance.as_str()))
    }

    pub(crate) fn open_named(
        &self,
        project: &str,
        instance: &str,
    ) -> Result<LogFile, LogStoreError> {
        self.open_run(
            &filename_label(project, 72, "Project"),
            &filename_label(instance, 48, "Instance"),
        )
    }

    fn open_run(&self, project: &str, instance: &str) -> Result<LogFile, LogStoreError> {
        fs::create_dir_all(&self.directory).map_err(LogStoreError::Io)?;
        let timestamp = utc_timestamp(SystemTime::now()).map_err(LogStoreError::Io)?;

        for attempt in 0..=999 {
            let path = self
                .directory
                .join(format!("{project}_{instance}_{timestamp}_{attempt}.log"));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return Ok(LogFile {
                        path,
                        file,
                        bytes_written: 0,
                        truncated: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(LogStoreError::Io(error)),
            }
        }
        Err(LogStoreError::Io(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "all log filename attempts already exist",
        )))
    }
}

fn filename_label(value: &str, max_bytes: usize, fallback: &str) -> String {
    // Without dots, neither label can terminate the filename at a Windows device name.
    // The suffix keeps names like CON and COM1 from being device names themselves.
    let mut label = String::new();
    let mut separate = false;
    for ch in value.chars() {
        if !(ch.is_alphanumeric() || matches!(ch, '-' | '_')) {
            separate = !label.is_empty();
            continue;
        }
        if label.len() + usize::from(separate) + ch.len_utf8() > max_bytes {
            break;
        }
        if separate {
            label.push(' ');
            separate = false;
        }
        label.push(ch);
    }
    if label.is_empty() {
        fallback.to_owned()
    } else {
        label
    }
}

fn encode_id(value: &str) -> String {
    let mut encoded = String::with_capacity(1 + value.len() * 2);
    encoded.push('x');
    for byte in value.as_bytes() {
        use std::fmt::Write;
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}

fn utc_timestamp(time: SystemTime) -> Result<String, io::Error> {
    let millis = time
        .duration_since(UNIX_EPOCH)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?
        .as_millis();
    let seconds = (millis / 1000) as i64;
    let day = seconds.div_euclid(86_400);
    let second_of_day = seconds.rem_euclid(86_400);

    // Convert days since 1970-01-01 to the Gregorian calendar.
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let hour = second_of_day / 3_600;
    let minute = second_of_day % 3_600 / 60;
    let second = second_of_day % 60;
    let millisecond = millis % 1_000;
    Ok(format!(
        "{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}{millisecond:03}Z"
    ))
}
impl LogFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn append(&mut self, line: &LogLine) -> Result<(), LogStoreError> {
        if self.truncated {
            return Ok(());
        }
        let compact = utc_timestamp(SystemTime::now()).map_err(LogStoreError::Io)?;
        let timestamp = format!(
            "{}-{}-{}T{}:{}:{}.{}Z",
            &compact[0..4],
            &compact[4..6],
            &compact[6..8],
            &compact[9..11],
            &compact[11..13],
            &compact[13..15],
            &compact[15..18]
        );
        let stream = match line.stream {
            OutputStream::Stdout => "stdout",
            OutputStream::Stderr => "stderr",
        };
        let record = format!("{timestamp} [{stream}] {}\n", line.text);
        let record_bytes = record.len() as u64;
        if record_bytes
            > LOG_CAP
                .saturating_sub(TRUNCATION_MARKER.len() as u64)
                .saturating_sub(self.bytes_written)
        {
            self.truncated = true;
            return self.write_bytes(TRUNCATION_MARKER);
        }
        if let Err(error) = self.write_bytes(record.as_bytes()) {
            self.truncated = true;
            return Err(error);
        }
        Ok(())
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), LogStoreError> {
        if let Err(error) = self.file.write_all(bytes).and_then(|()| self.file.flush()) {
            self.bytes_written = self
                .file
                .metadata()
                .map(|metadata| metadata.len())
                .unwrap_or(self.bytes_written);
            return Err(LogStoreError::Io(error));
        }
        self.bytes_written += bytes.len() as u64;
        Ok(())
    }
}
