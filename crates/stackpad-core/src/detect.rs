use crate::model::{Command, DetectedStack, Instance};
use std::path::{Path, PathBuf};
pub enum PackageManager {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}
pub struct Detection {
    pub stack: DetectedStack,
    pub command: Option<Command>,
}
#[derive(Debug)]
pub enum DetectError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}
basic_display!(DetectError, "detection operation failed");
io_source!(DetectError, Self::Io { source, .. } => source);
pub struct Detector;
impl Detector {
    pub fn detect(&self, _: &Path) -> Result<Detection, DetectError> {
        Ok(Detection {
            stack: DetectedStack::Unknown,
            command: None,
        })
    }
    pub fn package_manager(&self, _: &Path) -> Result<PackageManager, DetectError> {
        Ok(PackageManager::Npm)
    }
    pub fn suggest_instances(&self, _: &Path) -> Result<Vec<Instance>, DetectError> {
        Ok(Vec::new())
    }
}
