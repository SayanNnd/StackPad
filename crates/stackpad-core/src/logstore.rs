use crate::model::{InstanceId, LogLine, ProjectId};
use std::path::{Path, PathBuf};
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
}
impl LogStore {
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }
    pub fn open(&self, _: &ProjectId, _: &InstanceId) -> Result<LogFile, LogStoreError> {
        Ok(LogFile {
            path: self.directory.clone(),
        })
    }
}
impl LogFile {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn append(&mut self, _: &LogLine) -> Result<(), LogStoreError> {
        Ok(())
    }
}
