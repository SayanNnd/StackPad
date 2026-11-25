use crate::model::{Instance, InstanceId, Project, ProjectId};
use std::{collections::BTreeMap, path::PathBuf};
pub struct ProjectSummary {
    pub project: Project,
    pub has_saved_overrides: BTreeMap<InstanceId, bool>,
}
pub struct ProjectStore {
    path: PathBuf,
}
macro_rules! locked_project_method {
    ($name:ident) => {
        pub fn $name(&mut self, _: &Project) -> Result<(), StoreError> {
            Err(StoreError::VaultLocked)
        }
    };
}
#[derive(Debug)]
pub enum StoreError {
    Io(std::io::Error),
    VaultLocked,
    NotFound,
    AlreadyExists,
    InvalidProject,
    CorruptFile,
    UnsupportedVersion,
    VaultAuthenticationFailed,
    CryptoFailure,
}
basic_display!(StoreError, "project store operation failed");
io_source!(StoreError, Self::Io(e) => e);
impl ProjectStore {
    pub fn open(path: PathBuf) -> Self {
        Self { path }
    }
    pub fn is_unlocked(&self) -> bool {
        false
    }
    pub fn unlock(&mut self, _: &str) -> Result<(), StoreError> {
        Err(StoreError::VaultLocked)
    }
    pub fn lock(&mut self) {}
    pub fn list(&self) -> Result<Vec<ProjectSummary>, StoreError> {
        let _ = &self.path;
        Ok(Vec::new())
    }
    pub fn list_unlocked(&self) -> Result<Vec<Project>, StoreError> {
        Err(StoreError::VaultLocked)
    }
    locked_project_method!(add);
    locked_project_method!(add_metadata);
    pub fn add_instance_metadata(&mut self, _: &ProjectId, _: &Instance) -> Result<(), StoreError> {
        Err(StoreError::VaultLocked)
    }
    locked_project_method!(update);
    locked_project_method!(update_metadata);
    pub fn remove(&mut self, _: &ProjectId) -> Result<(), StoreError> {
        Err(StoreError::NotFound)
    }
}
