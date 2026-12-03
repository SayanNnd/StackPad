use crate::model::{Command, DetectedInstanceDraft, DetectedStack};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Component, Path, PathBuf},
};
use toml::Value as TomlValue;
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
type DetectionRule<'a> = &'a dyn Fn(&Path) -> Result<Vec<DetectedInstanceDraft>, DetectError>;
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
        let rule = |folder: &Path| {
            let detection = self.detect(folder)?;
            let Some(command) = detection.command else {
                return Ok(Vec::new());
            };
            let name = folder
                .file_name()
                .unwrap_or(folder.as_os_str())
                .to_string_lossy()
                .into_owned();
            Ok(vec![DetectedInstanceDraft {
                name,
                working_dir: folder.to_path_buf(),
                stack: detection.stack,
                command,
            }])
        };
        let cargo = |folder: &Path| cargo_rule(folder);
        let drafts = scan_with_rules(root, &[&rule, &cargo])?;
        let paths: Vec<_> = drafts
            .iter()
            .map(|draft| {
                if draft.stack == DetectedStack::Cargo {
                    fs::canonicalize(&draft.working_dir)
                        .unwrap_or_else(|_| draft.working_dir.clone())
                } else {
                    draft.working_dir.clone()
                }
            })
            .collect();
        let workspace_targets: HashSet<_> = drafts
            .iter()
            .zip(&paths)
            .filter(|(draft, _)| {
                draft.stack == DetectedStack::Cargo
                    && draft.command.args.iter().any(|arg| arg == "--package")
            })
            .map(|(draft, path)| (path.clone(), draft.command.args.last().cloned()))
            .collect();
        let mut unique = Vec::<(DetectedInstanceDraft, PathBuf)>::new();
        let mut seen = HashSet::new();
        for (draft, path) in drafts.into_iter().zip(paths) {
            if draft.stack == DetectedStack::Cargo
                && !draft.command.args.iter().any(|arg| arg == "--package")
                && workspace_targets.contains(&(path.clone(), draft.command.args.last().cloned()))
            {
                continue;
            }
            if seen.insert((
                draft.stack as u8,
                path.clone(),
                draft.command.executable.clone(),
                draft.command.args.clone(),
            )) {
                unique.push((draft, path));
            }
        }
        let mut drafts: Vec<_> = unique.into_iter().map(|(draft, _)| draft).collect();
        drafts.sort_by_key(|draft| {
            let relative = draft
                .working_dir
                .strip_prefix(root)
                .unwrap_or(&draft.working_dir);
            (
                relative
                    .components()
                    .filter(|component| !matches!(component, Component::CurDir))
                    .count(),
                relative.to_path_buf(),
                draft.stack == DetectedStack::Cargo,
            )
        });
        resolve_name_collisions(&mut drafts);
        Ok(drafts)
    }
}

fn cargo_rule(folder: &Path) -> Result<Vec<DetectedInstanceDraft>, DetectError> {
    let path = folder.join("Cargo.toml");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Ok(Vec::new()),
    };
    let Ok(manifest) = toml::from_str::<TomlValue>(&text) else {
        return Ok(Vec::new());
    };
    let mut packages = Vec::new();
    if manifest.get("package").is_some() {
        packages.push((folder.to_path_buf(), manifest.clone(), false));
    }
    if let Some(workspace) = manifest.get("workspace").and_then(TomlValue::as_table) {
        let members = workspace
            .get("members")
            .and_then(TomlValue::as_array)
            .into_iter()
            .flatten();
        let excludes = workspace
            .get("exclude")
            .and_then(TomlValue::as_array)
            .into_iter()
            .flatten()
            .filter_map(TomlValue::as_str)
            .collect::<Vec<_>>();
        let Some(root_canonical) = fs::canonicalize(folder).ok() else {
            return Ok(Vec::new());
        };
        let mut seen = HashSet::from([root_canonical.clone()]);
        for pattern in members.filter_map(TomlValue::as_str) {
            for member in workspace_matches(folder, pattern) {
                if excludes
                    .iter()
                    .any(|exclude| glob_matches(folder, exclude, &member))
                {
                    continue;
                }
                let Ok(canonical) = fs::canonicalize(&member) else {
                    continue;
                };
                if !canonical.starts_with(&root_canonical) || !seen.insert(canonical) {
                    continue;
                }
                let member_manifest = member.join("Cargo.toml");
                let Ok(contents) = fs::read_to_string(member_manifest) else {
                    continue;
                };
                let Ok(value) = toml::from_str::<TomlValue>(&contents) else {
                    continue;
                };
                if value.get("package").is_some() {
                    packages.push((member, value, true));
                }
            }
        }
    }
    let mut drafts = Vec::new();
    for (package_dir, package_manifest, member) in packages {
        let Some(package) = package_manifest
            .get("package")
            .and_then(TomlValue::as_table)
        else {
            continue;
        };
        let Some(package_name) = package.get("name").and_then(TomlValue::as_str) else {
            continue;
        };
        let targets = package_manifest.get("bin").and_then(TomlValue::as_array);
        if targets.is_some_and(|targets| {
            targets
                .iter()
                .any(|target| target.get("name").and_then(TomlValue::as_str).is_none())
        }) {
            continue;
        }
        let edition = package
            .get("edition")
            .and_then(TomlValue::as_str)
            .or_else(|| {
                package
                    .get("edition")
                    .and_then(|value| value.get("workspace"))
                    .and_then(TomlValue::as_bool)
                    .filter(|inherited| *inherited)
                    .and_then(|_| {
                        manifest
                            .get("workspace")?
                            .get("package")?
                            .get("edition")?
                            .as_str()
                    })
            });
        let autobins = package
            .get("autobins")
            .and_then(TomlValue::as_bool)
            .unwrap_or(
                !(edition.unwrap_or("2015") == "2015"
                    && targets.is_some_and(|targets| !targets.is_empty())),
            );
        let mut bins = BTreeMap::<String, PathBuf>::new();
        let mut gated_names = HashSet::new();
        let mut explicit_paths = HashSet::new();
        if let Some(targets) = targets {
            for target in targets {
                let Some(table) = target.as_table() else {
                    continue;
                };
                let explicit_path = table
                    .get("path")
                    .and_then(TomlValue::as_str)
                    .map(PathBuf::from);
                let Some(name) = table.get("name").and_then(TomlValue::as_str) else {
                    continue;
                };
                let target_path = explicit_path.clone().unwrap_or_else(|| {
                    if name == package_name {
                        PathBuf::from("src/main.rs")
                    } else if package_dir
                        .join("src/bin")
                        .join(format!("{name}.rs"))
                        .is_file()
                    {
                        PathBuf::from("src/bin").join(format!("{name}.rs"))
                    } else {
                        PathBuf::from("src/bin").join(name).join("main.rs")
                    }
                });
                explicit_paths.insert(normalize_path(&target_path));
                if table
                    .get("required-features")
                    .and_then(TomlValue::as_array)
                    .is_some_and(|features| !features.is_empty())
                {
                    gated_names.insert(name.to_owned());
                    continue;
                }
                if package_dir.join(&target_path).is_file() {
                    bins.insert(name.to_owned(), target_path);
                }
            }
        }
        if autobins {
            let main = package_dir.join("src/main.rs");
            if main.is_file()
                && !gated_names.contains(package_name)
                && !explicit_paths.contains(&normalize_path(Path::new("src/main.rs")))
            {
                bins.entry(package_name.to_owned())
                    .or_insert(PathBuf::from("src/main.rs"));
            }
            let bin_dir = package_dir.join("src/bin");
            if let Ok(entries) = fs::read_dir(bin_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let rel = path
                        .strip_prefix(&package_dir)
                        .unwrap_or(&path)
                        .to_path_buf();
                    let target =
                        if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                            path.file_stem()
                                .and_then(|s| s.to_str())
                                .map(|name| (name.to_owned(), rel))
                        } else if path.is_dir() && path.join("main.rs").is_file() {
                            path.file_name()
                                .and_then(|s| s.to_str())
                                .map(|name| (name.to_owned(), rel.join("main.rs")))
                        } else {
                            None
                        };
                    if let Some((name, rel)) = target
                        && !gated_names.contains(&name)
                        && !explicit_paths.contains(&normalize_path(&rel))
                    {
                        bins.entry(name).or_insert(rel);
                    }
                }
            }
        }
        let default_run = package.get("default-run").and_then(TomlValue::as_str);
        if default_run.is_some_and(|name| !bins.contains_key(name)) {
            continue;
        }
        if let Some(name) = default_run {
            bins.retain(|bin, _| bin == name);
        }
        let mut targets = bins.into_keys().collect::<Vec<_>>();
        targets.sort();
        let colliding_bins = targets.len() > 1;
        for target in targets {
            let mut args = vec!["run".to_owned()];
            if member || package_dir == folder && manifest.get("workspace").is_some() {
                args.extend(["--package".to_owned(), package_name.to_owned()]);
            }
            args.extend(["--bin".to_owned(), target.clone()]);
            let name = if colliding_bins {
                format!("{package_name}-{target}")
            } else if member {
                package_name.to_owned()
            } else {
                package_dir
                    .file_name()
                    .unwrap_or(package_dir.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            };
            drafts.push(DetectedInstanceDraft {
                name,
                working_dir: package_dir.clone(),
                stack: DetectedStack::Cargo,
                command: Command {
                    executable: PathBuf::from("cargo"),
                    args,
                },
            });
        }
    }
    Ok(drafts)
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component.as_os_str());
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

fn workspace_matches(root: &Path, pattern: &str) -> Vec<PathBuf> {
    let mut parts = Vec::new();
    for component in Path::new(pattern).components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                let Some(part) = part.to_str() else {
                    return Vec::new();
                };
                let Ok(pattern) = glob::Pattern::new(part) else {
                    return Vec::new();
                };
                parts.push((part == "**", pattern));
            }
            _ => return Vec::new(),
        }
    }
    let Ok(canonical_root) = fs::canonicalize(root) else {
        return Vec::new();
    };
    let mut result = Vec::new();
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut visited = HashSet::new();
    while let Some((dir, index)) = pending.pop() {
        let Ok(canonical) = fs::canonicalize(&dir) else {
            continue;
        };
        if !canonical.starts_with(&canonical_root)
            || !canonical.is_dir()
            || !visited.insert((canonical, index))
        {
            continue;
        }
        let Some((recursive, pattern)) = parts.get(index) else {
            result.push(dir);
            continue;
        };
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = entries
            .flatten()
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                *recursive || pattern.matches(&name)
            })
            .map(|entry| entry.path())
            .collect();
        children.sort_by(|a, b| b.cmp(a));
        for child in children {
            pending.push((child, if *recursive { index } else { index + 1 }));
        }
        if *recursive {
            pending.push((dir, index + 1));
        }
    }
    result
}

fn glob_matches(root: &Path, pattern: &str, path: &Path) -> bool {
    if Path::new(pattern)
        .components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return false;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    glob::Pattern::new(pattern).is_ok_and(|pattern| {
        relative
            .ancestors()
            .any(|ancestor| pattern.matches_path(ancestor))
    })
}

fn resolve_name_collisions(drafts: &mut [DetectedInstanceDraft]) {
    let mut groups = BTreeMap::<(PathBuf, String), Vec<usize>>::new();
    for (index, draft) in drafts.iter().enumerate() {
        groups
            .entry((draft.working_dir.clone(), draft.name.clone()))
            .or_default()
            .push(index);
    }
    for indices in groups.values().filter(|indices| indices.len() > 1) {
        for &index in indices {
            let draft = &mut drafts[index];
            let label = match draft.stack {
                DetectedStack::Cargo => "rust",
                DetectedStack::Node => "node",
                DetectedStack::Vite => "vite",
                DetectedStack::Expo => "expo",
                DetectedStack::Unknown => continue,
            };
            draft.name = format!("{}-{label}", draft.name);
        }
    }
}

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

fn scan_with_rules(
    root: &Path,
    rules: &[DetectionRule<'_>],
) -> Result<Vec<DetectedInstanceDraft>, DetectError> {
    let mut pending = vec![(root.to_path_buf(), 0)];
    let mut drafts = Vec::new();
    let mut index = 0;

    while index < pending.len() {
        let (folder, depth) = &pending[index];
        let folder = folder.clone();
        let depth = *depth;
        index += 1;

        for rule in rules {
            match rule(&folder) {
                Ok(results) => drafts.extend(results),
                Err(error) if folder == root => return Err(error),
                Err(_) => {}
            }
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
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if metadata.file_attributes() & 0x400 != 0 {
                    continue;
                }
            }
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                children.push(path);
            }
        }
        children.sort();
        pending.extend(children.into_iter().map(|child| (child, depth + 1)));
    }
    Ok(drafts)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanner_keeps_sorted_candidate_order_and_all_rule_results_after_child_error() {
        let root = std::env::temp_dir().join(format!(
            "stackpad-scanner-contract-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(root.join("zulu")).unwrap();
        fs::create_dir_all(root.join("alpha")).unwrap();

        let rules: [DetectionRule<'_>; 2] = [
            &|folder| {
                if folder.file_name().is_some_and(|name| name == "alpha") {
                    return Err(DetectError::Io {
                        path: folder.to_path_buf(),
                        source: io::Error::new(io::ErrorKind::InvalidData, "child metadata"),
                    });
                }
                Ok(vec![draft(folder, DetectedStack::Expo)])
            },
            &|folder| {
                Ok(vec![
                    draft(folder, DetectedStack::Vite),
                    draft(folder, DetectedStack::Node),
                ])
            },
        ];

        let drafts = scan_with_rules(&root, &rules).unwrap();
        assert_eq!(
            drafts
                .iter()
                .map(|draft| (draft.working_dir.clone(), draft.stack))
                .collect::<Vec<_>>(),
            vec![
                (root.clone(), DetectedStack::Expo),
                (root.clone(), DetectedStack::Vite),
                (root.clone(), DetectedStack::Node),
                (root.join("alpha"), DetectedStack::Vite),
                (root.join("alpha"), DetectedStack::Node),
                (root.join("zulu"), DetectedStack::Expo),
                (root.join("zulu"), DetectedStack::Vite),
                (root.join("zulu"), DetectedStack::Node),
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    fn draft(folder: &Path, stack: DetectedStack) -> DetectedInstanceDraft {
        DetectedInstanceDraft {
            name: folder.file_name().unwrap().to_string_lossy().into_owned(),
            working_dir: folder.to_path_buf(),
            stack,
            command: Command {
                executable: PathBuf::from("test"),
                args: Vec::new(),
            },
        }
    }
}
