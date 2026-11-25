use crate::model::{Command, DetectedInstanceDraft, DetectedStack};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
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
    pub fn detect(&self, folder: &Path) -> Result<Detection, DetectError> {
        let package = read_json(&folder.join("package.json"))?;
        let app = read_json(&folder.join("app.json"))?;
        let scripts = package.as_ref().and_then(|v| v.get("scripts"));
        let has_script = |name: &str| {
            scripts
                .and_then(Value::as_object)
                .is_some_and(|scripts| scripts.get(name).is_some_and(Value::is_string))
        };
        let expo = package.as_ref().is_some_and(|v| has_dependency(v, "expo"))
            || app
                .as_ref()
                .and_then(|v| v.get("expo"))
                .is_some_and(Value::is_object);
        let dev = has_script("dev");
        let start = has_script("start");
        let vite = package.as_ref().is_some_and(|v| has_dependency(v, "vite"))
            || (dev
                && scripts
                    .and_then(|v| v.get("dev"))
                    .and_then(Value::as_str)
                    .is_some_and(runs_vite));
        let stack = if expo {
            DetectedStack::Expo
        } else if vite {
            DetectedStack::Vite
        } else if start || dev {
            DetectedStack::Node
        } else {
            DetectedStack::Unknown
        };
        let selected = match stack {
            DetectedStack::Vite => Some("dev"),
            DetectedStack::Expo | DetectedStack::Node if start => Some("start"),
            DetectedStack::Expo | DetectedStack::Node if dev => Some("dev"),
            _ => None,
        };
        let manager = self.package_manager(folder)?;
        let executable = match manager {
            PackageManager::Npm => "npm",
            PackageManager::Pnpm => "pnpm",
            PackageManager::Yarn => "yarn",
            PackageManager::Bun => "bun",
        };
        let command = selected.and_then(|name| {
            let script = scripts?.get(name)?.as_str()?;
            if script.trim().is_empty() {
                return None;
            }
            Some(Command {
                executable: PathBuf::from(executable),
                args: vec!["run".into(), name.into()],
            })
        });
        Ok(Detection { stack, command })
    }
    pub fn package_manager(&self, folder: &Path) -> Result<PackageManager, DetectError> {
        for (lockfile, manager) in [
            ("package-lock.json", PackageManager::Npm),
            ("pnpm-lock.yaml", PackageManager::Pnpm),
            ("yarn.lock", PackageManager::Yarn),
            ("bun.lockb", PackageManager::Bun),
        ] {
            let path = folder.join(lockfile);
            match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => return Ok(manager),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(DetectError::Io { path, source }),
            }
        }
        Ok(PackageManager::Npm)
    }
    pub fn suggest_instances(
        &self,
        root: &Path,
    ) -> Result<Vec<DetectedInstanceDraft>, DetectError> {
        const EXCLUDED: &[&str] = &[
            ".git",
            "node_modules",
            "build",
            "dist",
            "out",
            "coverage",
            ".next",
            ".nuxt",
            ".output",
            ".turbo",
            ".expo",
            ".cache",
            "target",
            "vendor",
            "Pods",
            "DerivedData",
        ];
        let mut pending = vec![(root.to_path_buf(), 0)];
        let mut drafts = Vec::new();
        let mut index = 0;

        while index < pending.len() {
            let (folder, depth) = &pending[index];
            let folder = folder.clone();
            let depth = *depth;
            index += 1;

            match self.detect(&folder) {
                Ok(detection) => {
                    if let Some(command) = detection.command {
                        let name = folder
                            .file_name()
                            .unwrap_or(folder.as_os_str())
                            .to_string_lossy()
                            .into_owned();
                        drafts.push(DetectedInstanceDraft {
                            name,
                            working_dir: folder.clone(),
                            stack: detection.stack,
                            command,
                        });
                    }
                }
                Err(error) if folder == root => return Err(error),
                Err(_) => {}
            }

            if depth == 2 {
                continue;
            }
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(source) if folder == root => {
                    return Err(DetectError::Io {
                        path: folder,
                        source,
                    });
                }
                Err(_) => continue,
            };
            let mut children = Vec::new();
            for entry in entries {
                let Ok(entry) = entry else {
                    continue;
                };
                if EXCLUDED.contains(&entry.file_name().to_string_lossy().as_ref()) {
                    continue;
                }
                let path = entry.path();
                let Ok(metadata) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if metadata.is_dir() {
                    children.push(path);
                }
            }
            children.sort();
            pending.extend(children.into_iter().map(|child| (child, depth + 1)));
        }
        Ok(drafts)
    }
}

fn read_json(path: &Path) -> Result<Option<Value>, DetectError> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(DetectError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    if !metadata.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|source| DetectError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(serde_json::from_slice(&bytes).ok())
}

fn has_dependency(package: &Value, name: &str) -> bool {
    ["dependencies", "devDependencies"].iter().any(|section| {
        package
            .get(section)
            .and_then(Value::as_object)
            .is_some_and(|deps| deps.contains_key(name))
    })
}

fn runs_vite(script: &str) -> bool {
    script.match_indices("vite").any(|(pos, _)| {
        let before = script[..pos].chars().next_back();
        let after = script[pos + 4..].chars().next();
        (before.is_none_or(char::is_whitespace) || before == Some('/') || before == Some('\\'))
            && (after.is_none_or(char::is_whitespace) || after == Some('.'))
    })
}
