//! `.phos` files (ADR-009, M1-04): pretty JSON with a schema version, written
//! atomically, plus the crash-recovery file the engine autosaves. Files from
//! before the rename to Phos end in `.probs` (FB-59, ADR-031): they open the
//! same, and saving one writes a `.phos` file next to it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Project, SCHEMA_VERSION};

/// The file extension of project files.
pub const EXTENSION: &str = "phos";

/// The extension project files had while the app was called ProBS (FB-59).
pub const LEGACY_EXTENSION: &str = "probs";

/// Where a project at `path` is saved: a `.probs` file from before the rename
/// is saved as `.phos` next to it (the old file stays as it was).
pub fn save_path(path: &Path) -> PathBuf {
    let legacy = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(LEGACY_EXTENSION));
    if legacy {
        path.with_extension(EXTENSION)
    } else {
        path.to_path_buf()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is not a Phos project: {source}")]
    Format {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error(
        "{path} was made by a newer Phos (format {found}, this version reads up to {SCHEMA_VERSION}); update Phos to open it"
    )]
    TooNew { path: PathBuf, found: u32 },
}

/// Reads a project, migrating older formats.
pub fn load(path: &Path) -> Result<Project, PersistError> {
    let text = fs::read_to_string(path).map_err(|source| PersistError::Io {
        path: path.into(),
        source,
    })?;
    from_json(&text, path)
}

/// Reads a project for this Mac (FB-42): when the file was saved on a Mac
/// with another media folder, the paths under that one move to this Mac's
/// `media_folder`.
pub fn load_on_this_mac(path: &Path, media_folder: Option<&Path>) -> Result<Project, PersistError> {
    let mut project = load(path)?;
    to_this_mac(&mut project, media_folder);
    Ok(project)
}

/// Moves the paths under the saving Mac's media folder to this Mac's.
pub fn to_this_mac(project: &mut Project, media_folder: Option<&Path>) {
    let Some(here) = media_folder else {
        return;
    };
    if let Some(there) = project.media_folder.clone()
        && there != here
    {
        let moved = project.replace_paths(&there, here, |_, _| true);
        if moved > 0 {
            crate::engine::tracing_free_log(&format!(
                "moved {moved} paths from the media folder {} to {}",
                there.display(),
                here.display()
            ));
        }
    }
    project.media_folder = Some(here.to_path_buf());
}

/// Saves a project as this Mac sees it: its media folder is recorded, so
/// another Mac can move the paths under it (FB-42). Without one set, the
/// project keeps the folder it came with.
pub fn save_on_this_mac(
    path: &Path,
    project: &Project,
    media_folder: Option<&Path>,
) -> Result<(), PersistError> {
    if media_folder.is_none() || project.media_folder.as_deref() == media_folder {
        return save(path, project);
    }
    let mut saved = project.clone();
    saved.media_folder = media_folder.map(Path::to_path_buf);
    save(path, &saved)
}

fn from_json(text: &str, path: &Path) -> Result<Project, PersistError> {
    let format = |source| PersistError::Format {
        path: path.into(),
        source,
    };
    let mut value: serde_json::Value = serde_json::from_str(text).map_err(format)?;
    let found = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    if found > SCHEMA_VERSION {
        return Err(PersistError::TooNew {
            path: path.into(),
            found,
        });
    }
    migrate(&mut value, found);
    let mut project: Project = serde_json::from_value(value).map_err(format)?;
    project.schema_version = SCHEMA_VERSION;
    project.tidy();
    Ok(project)
}

/// Upgrades the JSON of an older format in place, one version at a time.
/// Version 1 is the first; add `if from < 2 { … }` steps here.
fn migrate(_value: &mut serde_json::Value, _from: u32) {}

/// Writes `value` as pretty JSON to `path` atomically: a crash or full disk
/// never leaves a half-written file in place of a good one.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), PersistError> {
    let io = |source| PersistError::Io {
        path: path.into(),
        source,
    };
    let mut json = serde_json::to_vec_pretty(value).map_err(|source| PersistError::Format {
        path: path.into(),
        source,
    })?;
    json.push(b'\n');
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(io)?;
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    fs::write(&tmp, json).map_err(io)?;
    fs::rename(&tmp, path).map_err(io)
}

pub fn save(path: &Path, project: &Project) -> Result<(), PersistError> {
    write_json(path, project)
}

/// What the engine autosaves for crash recovery.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recovery {
    /// Where the project was saved, if ever.
    pub path: Option<PathBuf>,
    pub project: Project,
}

impl Recovery {
    pub fn file(dir: &Path) -> PathBuf {
        dir.join("recovery.json")
    }

    /// The recovery left by a session that ended with unsaved changes.
    pub fn find(dir: &Path) -> Option<Recovery> {
        let text = fs::read_to_string(Self::file(dir)).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        let path = value
            .get("path")
            .and_then(|p| serde_json::from_value(p.clone()).ok())
            .flatten();
        let project = value.get("project").map(|p| p.to_string())?;
        let project = from_json(&project, &Self::file(dir)).ok()?;
        Some(Recovery { path, project })
    }

    pub fn discard(dir: &Path) {
        let _ = fs::remove_file(Self::file(dir));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("phos-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn projects_save_and_load() {
        let dir = temp_dir("persist");
        let path = dir.join("Sunday.phos");
        let project = Project::starter();
        save(&path, &project).unwrap();
        assert_eq!(load(&path).unwrap(), project);
        assert!(!dir.join(".Sunday.phos.tmp").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn probs_files_are_saved_as_phos() {
        assert_eq!(
            save_path(Path::new("/x/Sunday.probs")),
            Path::new("/x/Sunday.phos")
        );
        assert_eq!(
            save_path(Path::new("/x/Sunday.PROBS")),
            Path::new("/x/Sunday.phos")
        );
        assert_eq!(
            save_path(Path::new("/x/Sunday.phos")),
            Path::new("/x/Sunday.phos")
        );
        assert_eq!(save_path(Path::new("/x/Sunday")), Path::new("/x/Sunday"));
    }

    #[test]
    fn newer_formats_are_refused_and_garbage_is_reported() {
        let path = Path::new("x.phos");
        let newer = format!(r#"{{"schema_version": {}}}"#, SCHEMA_VERSION + 1);
        assert!(matches!(
            from_json(&newer, path),
            Err(PersistError::TooNew { .. })
        ));
        assert!(matches!(
            from_json("not json", path),
            Err(PersistError::Format { .. })
        ));
    }

    #[test]
    fn recovery_round_trips() {
        let dir = temp_dir("recovery");
        assert!(Recovery::find(&dir).is_none());
        let recovery = Recovery {
            path: Some("/x/Sunday.phos".into()),
            project: Project::starter(),
        };
        write_json(&Recovery::file(&dir), &recovery).unwrap();
        assert_eq!(Recovery::find(&dir), Some(recovery));
        Recovery::discard(&dir);
        assert!(Recovery::find(&dir).is_none());
        let _ = fs::remove_dir_all(dir);
    }
}
