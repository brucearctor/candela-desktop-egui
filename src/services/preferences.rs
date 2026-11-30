//! Desktop-only choices that must survive a restart.
//!
//! Kept apart from the service config on purpose: `config.yaml` belongs to the
//! `candela` CLI, and this app must not add keys the CLI does not understand.
//! The override lives in `desktop.json`, next to the config file.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::services::paths::{PathError, Paths};

const FILE_NAME: &str = "desktop.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preferences {
    /// An absolute path chosen in Settings. `None` means "use the search order".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<PathBuf>,
}

impl Preferences {
    /// `$XDG_CONFIG_HOME/candela/desktop.json`, beside the service's own file.
    pub fn path(paths: &Paths) -> Result<PathBuf, PathError> {
        Ok(paths.config_dir()?.join(FILE_NAME))
    }

    pub fn load(paths: &Paths) -> Result<Self, PreferencesError> {
        let path = Self::path(paths).map_err(PreferencesError::Paths)?;

        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(PreferencesError::Io {
                    path,
                    message: error.to_string(),
                });
            }
        };

        let mut preferences: Self =
            serde_json::from_str(&text).map_err(|error| PreferencesError::Parse {
                path,
                message: error.to_string(),
            })?;

        // An empty or relative string is not a path this app can honour. Treat
        // it as "no override" so a broken hand edit cannot make the config
        // location depend on the directory the app was launched from.
        if preferences
            .config_path
            .as_deref()
            .is_some_and(|path| path.as_os_str().is_empty() || !path.is_absolute())
        {
            preferences.config_path = None;
        }

        Ok(preferences)
    }

    /// A missing or unreadable preferences file is not fatal: the default search
    /// order still finds the service config.
    pub fn load_or_default(paths: &Paths) -> Self {
        Self::load(paths).unwrap_or_default()
    }

    pub fn save(&self, paths: &Paths) -> Result<(), PreferencesError> {
        let path = Self::path(paths).map_err(PreferencesError::Paths)?;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));

        std::fs::create_dir_all(parent).map_err(|error| PreferencesError::Io {
            path: parent.to_path_buf(),
            message: error.to_string(),
        })?;

        let text = serde_json::to_string_pretty(self).map_err(|error| PreferencesError::Parse {
            path: path.clone(),
            message: error.to_string(),
        })?;

        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text).map_err(|error| PreferencesError::Io {
            path: temporary.clone(),
            message: error.to_string(),
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
        }

        std::fs::rename(&temporary, &path).map_err(|error| PreferencesError::Io {
            path,
            message: error.to_string(),
        })
    }
}

/// Stores or clears the selected config path, leaving every other choice alone.
pub fn set_config_path(paths: &Paths, path: Option<&Path>) -> Result<(), PreferencesError> {
    let mut preferences = Preferences::load_or_default(paths);
    preferences.config_path = path.map(Path::to_path_buf);
    preferences.save(paths)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreferencesError {
    Paths(PathError),
    Io { path: PathBuf, message: String },
    Parse { path: PathBuf, message: String },
}

impl std::fmt::Display for PreferencesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(error) => write!(f, "{error}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
            Self::Parse { path, message } => {
                write!(f, "{} is not valid JSON: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for PreferencesError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;

    fn home(name: &str) -> (PathBuf, Paths) {
        let dir = std::env::temp_dir()
            .join("candela-preferences-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let paths = Paths::new(
            [("HOME".to_owned(), dir.display().to_string())],
            Platform::Linux,
        );
        (dir, paths)
    }

    #[test]
    fn the_file_lives_beside_the_service_config() {
        let (dir, paths) = home("path");
        assert_eq!(
            Preferences::path(&paths).unwrap(),
            dir.join(".config/candela/desktop.json")
        );
    }

    #[test]
    fn a_missing_file_is_no_preference_not_an_error() {
        let (_dir, paths) = home("missing");
        assert_eq!(Preferences::load(&paths).unwrap(), Preferences::default());
    }

    #[test]
    fn a_saved_path_round_trips() {
        let (_dir, paths) = home("round-trip");
        set_config_path(&paths, Some(Path::new("/srv/team/candela.yaml"))).unwrap();

        assert_eq!(
            Preferences::load(&paths).unwrap().config_path.as_deref(),
            Some(Path::new("/srv/team/candela.yaml"))
        );
    }

    #[test]
    fn clearing_the_path_removes_the_override() {
        let (_dir, paths) = home("clear");
        set_config_path(&paths, Some(Path::new("/tmp/one.yaml"))).unwrap();
        set_config_path(&paths, None).unwrap();

        assert_eq!(Preferences::load(&paths).unwrap().config_path, None);
    }

    #[test]
    fn a_broken_file_falls_back_to_defaults() {
        let (dir, paths) = home("broken");
        let file = Preferences::path(&paths).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "{ not json").unwrap();

        assert_eq!(Preferences::load_or_default(&paths), Preferences::default());
        assert!(matches!(
            Preferences::load(&paths),
            Err(PreferencesError::Parse { .. })
        ));
        assert!(dir.exists());
    }

    #[test]
    fn an_empty_path_is_treated_as_unset() {
        let (_dir, paths) = home("empty");
        let file = Preferences::path(&paths).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"config_path":""}"#).unwrap();

        assert_eq!(Preferences::load(&paths).unwrap().config_path, None);
    }

    #[test]
    fn a_relative_path_is_treated_as_unset() {
        let (_dir, paths) = home("relative");
        let file = Preferences::path(&paths).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, r#"{"config_path":"config.yaml"}"#).unwrap();

        assert_eq!(
            Preferences::load(&paths).unwrap().config_path,
            None,
            "a relative path would depend on the launch directory"
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, paths) = home("perms");
        set_config_path(&paths, Some(Path::new("/tmp/x.yaml"))).unwrap();

        let mode = std::fs::metadata(Preferences::path(&paths).unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "preferences are world readable: {mode:o}");
    }
}
