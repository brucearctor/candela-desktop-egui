//! Writing the proxy endpoint into IDE and tool config files.
//!
//! Every function here is "read the user's file, merge, write it back". The merge
//! rules live in `domain::ide` so they can be tested without a real install; this
//! module only decides where the files are and whether one had to be created.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::domain::ide;
use crate::services::paths::{PathError, Paths};

/// Directories never worth walking when looking for Open Design projects. Each
/// one holds either thousands of irrelevant files or nothing a project lives in.
const SKIP_DIRS: [&str; 14] = [
    "node_modules",
    ".git",
    "vendor",
    "target",
    "build",
    "dist",
    ".gradle",
    "__pycache__",
    "venv",
    ".venv",
    "Library",
    "Applications",
    "Music",
    "Pictures",
];

#[derive(Debug)]
pub enum IdeError {
    Paths(PathError),
    Io {
        path: PathBuf,
        message: String,
    },
    /// The directory is not an Open Design project root.
    NotAProject(PathBuf),
}

impl std::fmt::Display for IdeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(error) => write!(f, "{error}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
            Self::NotAProject(path) => write!(
                f,
                "{} has no .od/ directory; is it an Open Design project root?",
                path.display()
            ),
        }
    }
}

impl std::error::Error for IdeError {}

/// Whether the config already existed. Worth telling a reader: "created" means a
/// file now exists in their home directory that did not before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    Created,
    Updated,
}

impl WriteOutcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}

/// `~/.continue/config.json`.
pub fn continue_path(paths: &Paths) -> Result<PathBuf, IdeError> {
    Ok(paths
        .home_dir()
        .map_err(IdeError::Paths)?
        .join(".continue")
        .join("config.json"))
}

/// Zed reads `~/.config/zed/settings.json` on Linux and macOS, and
/// `%APPDATA%\Zed\settings.json` on Windows.
pub fn zed_path(paths: &Paths) -> Result<PathBuf, IdeError> {
    if paths.platform() == crate::services::paths::Platform::Windows {
        let app_data = paths
            .env_var("APPDATA")
            .ok_or(IdeError::Paths(PathError::AppDataNotSet))?;
        return Ok(PathBuf::from(app_data).join("Zed").join("settings.json"));
    }

    Ok(paths
        .home_dir()
        .map_err(IdeError::Paths)?
        .join(".config")
        .join("zed")
        .join("settings.json"))
}

pub fn write_continue(paths: &Paths, endpoint: &str) -> Result<WriteOutcome, IdeError> {
    write_with(&continue_path(paths)?, |value| {
        ide::merge_continue(value, endpoint)
    })
}

pub fn write_zed(paths: &Paths, endpoint: &str) -> Result<WriteOutcome, IdeError> {
    write_with(&zed_path(paths)?, |value| ide::merge_zed(value, endpoint))
}

/// Writes into `<project_root>/.od/media-config.json`, creating the file but never
/// the `.od` directory: its absence means this is not an Open Design project, and
/// creating one would quietly litter a directory the user did not point us at.
pub fn write_open_design(project_root: &Path, endpoint: &str) -> Result<WriteOutcome, IdeError> {
    let od = project_root.join(".od");
    if !od.is_dir() {
        return Err(IdeError::NotAProject(project_root.to_path_buf()));
    }

    write_with(&od.join("media-config.json"), |value| {
        ide::merge_open_design(value, endpoint)
    })
}

/// Finds Open Design project roots under `start`, nearest-first.
///
/// A root is a directory holding a `.od/` subdirectory. Hidden directories are
/// skipped except for the `.od` marker itself, and known junk directories are
/// never descended into, because walking a home directory is otherwise slow.
pub fn find_open_design_projects(start: &Path, max_depth: usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    scan(start, 0, max_depth, &mut found);

    // Shortest path first: the closest project to the start is the likeliest.
    found.sort_by_key(|path| path.as_os_str().len());
    found
}

fn scan(dir: &Path, depth: usize, max_depth: usize, found: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }

    let Ok(entries) = std::fs::read_dir(dir) else {
        // Permission denied or a vanished directory: nothing to report.
        return;
    };

    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }

        let name = entry.file_name();
        let name = name.to_string_lossy();

        if name == ".od" {
            found.push(dir.to_path_buf());
            // Never walk into the marker: nothing a project root lives in there.
            continue;
        }

        if name.starts_with('.') || SKIP_DIRS.contains(&name.as_ref()) {
            continue;
        }

        scan(&entry.path(), depth + 1, max_depth, found);
    }
}

/// Reads, merges, writes. Returns whether the file had to be created.
fn write_with(path: &Path, merge: impl FnOnce(&mut Value)) -> Result<WriteOutcome, IdeError> {
    let existing = std::fs::read_to_string(path).ok();
    let outcome = if existing.is_some() {
        WriteOutcome::Updated
    } else {
        WriteOutcome::Created
    };

    let mut value = existing
        .as_deref()
        .map(ide::parse_or_empty)
        .unwrap_or_else(|| serde_json::json!({}));

    merge(&mut value);

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| IdeError::Io {
            path: parent.to_path_buf(),
            message: error.to_string(),
        })?;
    }

    std::fs::write(path, ide::pretty(&value)).map_err(|error| IdeError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;

    const ENDPOINT: &str = "http://localhost:8181/v1";

    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join("candela-ide-tests").join(name);
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn paths_for(home: &Path) -> Paths {
        Paths::new(
            [("HOME".to_owned(), home.display().to_string())],
            Platform::Linux,
        )
    }

    #[test]
    fn the_first_write_creates_the_file_and_says_so() {
        let home = temp_home("continue-create");
        let paths = paths_for(&home);

        let outcome = write_continue(&paths, ENDPOINT).unwrap();
        assert_eq!(outcome, WriteOutcome::Created);

        let path = home.join(".continue/config.json");
        assert!(path.is_file());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(ENDPOINT));
        assert!(text.ends_with('\n'));
    }

    #[test]
    fn a_second_write_updates_in_place_and_keeps_foreign_keys() {
        let home = temp_home("continue-update");
        let paths = paths_for(&home);
        let path = home.join(".continue/config.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            r#"{"models":[{"title":"Claude","provider":"anthropic"}],"telemetry":false}"#,
        )
        .unwrap();

        let outcome = write_continue(&paths, ENDPOINT).unwrap();
        assert_eq!(outcome, WriteOutcome::Updated);

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("Claude"), "the other model survives: {text}");
        assert!(
            text.contains("\"telemetry\": false"),
            "unrelated key survives: {text}"
        );
        assert!(text.contains(ENDPOINT));
    }

    #[test]
    fn a_corrupt_file_is_replaced_rather_than_refused() {
        let home = temp_home("continue-corrupt");
        let paths = paths_for(&home);
        let path = home.join(".continue/config.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ this is not json").unwrap();

        assert_eq!(
            write_continue(&paths, ENDPOINT).unwrap(),
            WriteOutcome::Updated
        );

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(ENDPOINT));
        assert!(serde_json::from_str::<Value>(&text).is_ok());
    }

    #[test]
    fn zed_lands_where_zed_reads_it() {
        let home = temp_home("zed-path");
        let paths = paths_for(&home);

        assert_eq!(
            zed_path(&paths).unwrap(),
            home.join(".config/zed/settings.json")
        );
        assert_eq!(write_zed(&paths, ENDPOINT).unwrap(), WriteOutcome::Created);
        assert!(home.join(".config/zed/settings.json").is_file());
    }

    #[test]
    fn open_design_refuses_a_directory_that_is_not_a_project() {
        let root = temp_home("od-not-a-project");
        let error = write_open_design(&root, ENDPOINT).unwrap_err();
        assert!(matches!(error, IdeError::NotAProject(_)));
        assert!(!root.join(".od").exists(), "it must not create the marker");
    }

    #[test]
    fn open_design_writes_into_an_existing_project() {
        let root = temp_home("od-project");
        std::fs::create_dir_all(root.join(".od")).unwrap();

        assert_eq!(
            write_open_design(&root, ENDPOINT).unwrap(),
            WriteOutcome::Created
        );

        let text = std::fs::read_to_string(root.join(".od/media-config.json")).unwrap();
        assert!(text.contains(ENDPOINT));
        assert!(text.contains("\"apiKey\": \"candela\""));
    }

    #[test]
    fn project_discovery_finds_nested_roots_and_skips_junk() {
        let home = temp_home("od-scan");
        std::fs::create_dir_all(home.join("work/app/.od")).unwrap();
        std::fs::create_dir_all(home.join("work/other/.od")).unwrap();
        // Must be skipped entirely.
        std::fs::create_dir_all(home.join("work/node_modules/pkg/.od")).unwrap();
        std::fs::create_dir_all(home.join(".cache/hidden/.od")).unwrap();

        let found = find_open_design_projects(&home, 6);
        let names: Vec<String> = found
            .iter()
            .map(|path| path.strip_prefix(&home).unwrap().display().to_string())
            .collect();

        assert_eq!(names, ["work/app", "work/other"]);
    }

    #[test]
    fn project_discovery_respects_the_depth_limit() {
        let home = temp_home("od-depth");
        std::fs::create_dir_all(home.join("a/b/c/d/.od")).unwrap();

        assert!(find_open_design_projects(&home, 2).is_empty());
        assert_eq!(find_open_design_projects(&home, 6).len(), 1);
    }
}
