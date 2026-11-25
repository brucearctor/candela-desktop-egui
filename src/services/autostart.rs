//! Starting the app at login, through the autostart directory.
//!
//! Linux desktops read `$XDG_CONFIG_HOME/autostart/*.desktop` at session start. No
//! login item API, no systemd unit: one file, written and removed.
//!
//! The file is only ever touched when it is ours. Someone may have put a file at
//! our name, and overwriting or deleting that would be destroying a user's
//! configuration to satisfy a toggle.

use std::path::{Path, PathBuf};

use crate::domain::autostart::{self, AutostartState};
use crate::services::paths::{PathError, Paths};

#[derive(Debug)]
pub enum AutostartError {
    Paths(PathError),
    Io {
        path: PathBuf,
        message: String,
    },
    /// The entry at our path was not written by this app.
    Foreign(PathBuf),
    /// The running binary's path cannot be determined, so the entry would not
    /// launch anything.
    NoExecutable,
    /// This platform does not use the freedesktop autostart directory.
    Unsupported(&'static str),
}

impl std::fmt::Display for AutostartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(error) => write!(f, "{error}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
            Self::Foreign(path) => write!(
                f,
                "{} exists and was not written by Candela; leaving it alone",
                path.display()
            ),
            Self::NoExecutable => write!(f, "cannot determine this app's own path"),
            Self::Unsupported(platform) => {
                write!(f, "start at login is not implemented for {platform} yet")
            }
        }
    }
}

impl std::error::Error for AutostartError {}

/// `$XDG_CONFIG_HOME/autostart`, or `~/.config/autostart` when XDG is unset.
pub fn autostart_dir(paths: &Paths) -> Result<PathBuf, AutostartError> {
    // The XDG spec puts autostart under the config home, so the same resolution
    // that finds `candela/config.yaml` finds this.
    Ok(paths
        .config_dir()
        .map_err(AutostartError::Paths)?
        .parent()
        .map(|config_home| config_home.join("autostart"))
        .unwrap_or_else(|| PathBuf::from("/nonexistent")))
}

pub fn entry_path(paths: &Paths) -> Result<PathBuf, AutostartError> {
    // macOS and Windows have their own login-item APIs. Saying so beats writing a
    // freedesktop file no desktop there reads.
    match paths.platform() {
        crate::services::paths::Platform::Linux => {}
        crate::services::paths::Platform::MacOs => {
            return Err(AutostartError::Unsupported("macOS"));
        }
        crate::services::paths::Platform::Windows => {
            return Err(AutostartError::Unsupported("Windows"));
        }
    }

    Ok(autostart_dir(paths)?.join(autostart::FILE_NAME))
}

/// What the settings page shows.
pub fn state(paths: &Paths) -> AutostartState {
    let Ok(path) = entry_path(paths) else {
        return AutostartState::Absent;
    };

    match std::fs::read_to_string(&path) {
        Ok(contents) if autostart::is_ours(&contents) => AutostartState::Enabled,
        Ok(_) => AutostartState::Foreign,
        Err(_) => AutostartState::Absent,
    }
}

/// The executable this entry would launch, when it is ours.
pub fn configured_exec(paths: &Paths) -> Option<String> {
    let path = entry_path(paths).ok()?;
    let contents = std::fs::read_to_string(path).ok()?;
    autostart::exec_target(&contents)
}

/// Writes the entry, pointing at this binary.
///
/// Returns the path it wrote. Refuses when a foreign entry sits at our path.
pub fn enable(paths: &Paths) -> Result<PathBuf, AutostartError> {
    let path = entry_path(paths)?;

    if let Ok(contents) = std::fs::read_to_string(&path)
        && !autostart::is_ours(&contents)
    {
        return Err(AutostartError::Foreign(path));
    }

    let executable = std::env::current_exe().map_err(|_| AutostartError::NoExecutable)?;
    let executable = executable.display().to_string();

    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| AutostartError::Io {
            path: dir.to_path_buf(),
            message: error.to_string(),
        })?;
    }

    std::fs::write(&path, autostart::desktop_entry(&executable, "Candela")).map_err(|error| {
        AutostartError::Io {
            path: path.clone(),
            message: error.to_string(),
        }
    })?;

    Ok(path)
}

/// Removes our entry. `Ok(false)` when there was nothing of ours to remove.
pub fn disable(paths: &Paths) -> Result<bool, AutostartError> {
    let path = entry_path(paths)?;

    let Ok(contents) = std::fs::read_to_string(&path) else {
        return Ok(false);
    };

    if !autostart::is_ours(&contents) {
        return Err(AutostartError::Foreign(path));
    }

    std::fs::remove_file(&path).map_err(|error| AutostartError::Io {
        path: path.clone(),
        message: error.to_string(),
    })?;

    Ok(true)
}

/// Removes the entry only if it is ours, and never fails on a missing file.
pub fn disable_if_ours(paths: &Paths) -> bool {
    disable(paths).unwrap_or(false)
}

/// True when the path is a regular file, for callers that only need existence.
pub fn exists(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;

    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir()
            .join("candela-autostart-tests")
            .join(name);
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
    fn enabling_writes_the_entry_into_the_autostart_directory() {
        let home = temp_home("enable");
        let paths = paths_for(&home);

        let path = enable(&paths).unwrap();
        assert_eq!(path, home.join(".config/autostart/candela-desktop.desktop"));
        assert!(path.is_file(), "no entry was written");

        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(autostart::is_ours(&contents));
        assert!(contents.contains("Exec="));
        assert_eq!(state(&paths), AutostartState::Enabled);
    }

    #[test]
    fn enabling_twice_leaves_one_entry_with_current_content() {
        let home = temp_home("enable-twice");
        let paths = paths_for(&home);

        let path = enable(&paths).unwrap();
        let first = std::fs::read_to_string(&path).unwrap();
        enable(&paths).unwrap();
        let second = std::fs::read_to_string(&path).unwrap();

        assert_eq!(first, second);
        let entries = std::fs::read_dir(home.join(".config/autostart"))
            .unwrap()
            .count();
        assert_eq!(entries, 1, "a second file appeared");
    }

    #[test]
    fn disabling_removes_our_entry_and_says_whether_it_did() {
        let home = temp_home("disable");
        let paths = paths_for(&home);

        assert!(!disable(&paths).unwrap(), "nothing to remove yet");

        enable(&paths).unwrap();
        assert!(disable(&paths).unwrap());
        assert_eq!(state(&paths), AutostartState::Absent);
        assert!(!entry_path(&paths).unwrap().exists());
    }

    #[test]
    fn a_foreign_entry_is_reported_and_never_overwritten() {
        let home = temp_home("foreign");
        let paths = paths_for(&home);
        let path = entry_path(&paths).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        let foreign =
            "[Desktop Entry]\nType=Application\nName=Candela (different)\nExec=/opt/old/candela\n";
        std::fs::write(&path, foreign).unwrap();

        assert_eq!(state(&paths), AutostartState::Foreign);

        let error = enable(&paths).unwrap_err();
        assert!(matches!(error, AutostartError::Foreign(_)));
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            foreign,
            "the user's file must survive an enable"
        );

        let error = disable(&paths).unwrap_err();
        assert!(matches!(error, AutostartError::Foreign(_)));
        assert!(path.exists(), "the user's file must survive a disable");
    }

    #[test]
    fn the_login_entry_starts_without_a_window() {
        let home = temp_home("tray-only");
        let paths = paths_for(&home);

        enable(&paths).unwrap();
        let entry = std::fs::read_to_string(entry_path(&paths).unwrap()).unwrap();
        assert!(
            entry.contains("--tray-only"),
            "starting at login must not pop a window: {entry}"
        );
    }

    #[test]
    fn the_recorded_exec_is_the_binary_that_wrote_it() {
        let home = temp_home("exec");
        let paths = paths_for(&home);

        enable(&paths).unwrap();
        let expected = std::env::current_exe().unwrap().display().to_string();
        assert_eq!(
            configured_exec(&paths),
            Some(format!("{expected} --tray-only")),
            "the login entry must start hidden"
        );
    }

    #[test]
    fn xdg_config_home_moves_the_entry_with_it() {
        let home = temp_home("xdg");
        let paths = Paths::new(
            [
                ("HOME".to_owned(), home.display().to_string()),
                ("XDG_CONFIG_HOME".to_owned(), "/tmp/xdg-home".to_owned()),
            ],
            Platform::Linux,
        );

        assert_eq!(
            entry_path(&paths).unwrap(),
            PathBuf::from("/tmp/xdg-home/autostart/candela-desktop.desktop")
        );
    }

    #[test]
    fn a_missing_home_reports_a_path_error_rather_than_panicking() {
        let paths = Paths::new(Vec::new(), Platform::Linux);
        assert!(matches!(entry_path(&paths), Err(AutostartError::Paths(_))));
        assert_eq!(state(&paths), AutostartState::Absent);
    }
}
