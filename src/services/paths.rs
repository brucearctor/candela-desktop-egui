//! Where the app and its sibling tools keep their files.
//!
//! Every lookup takes the environment and the platform as inputs, so a macOS or
//! Windows layout is testable from a Linux CI box. The rules mirror the `candela`
//! Go CLI, because a desktop app that disagrees with its own CLI reads the wrong
//! config and reports healthy while doing nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::MacOs
        }
        #[cfg(target_os = "windows")]
        {
            Self::Windows
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            Self::Linux
        }
    }

    pub fn path_separator(self) -> char {
        if self == Self::Windows { ';' } else { ':' }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathError {
    HomeNotSet,
    AppDataNotSet,
}

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HomeNotSet => write!(f, "cannot determine the home directory: HOME is not set"),
            Self::AppDataNotSet => {
                write!(
                    f,
                    "cannot determine the config directory: APPDATA is not set"
                )
            }
        }
    }
}

impl std::error::Error for PathError {}

const ADC_FILE: &str = "application_default_credentials.json";

#[derive(Clone, Debug)]
pub struct Paths {
    env: BTreeMap<String, String>,
    platform: Platform,
}

impl Paths {
    pub fn from_env() -> Self {
        Self::new(std::env::vars(), Platform::current())
    }

    pub fn new<I>(env: I, platform: Platform) -> Self
    where
        I: IntoIterator<Item = (String, String)>,
    {
        Self {
            env: env.into_iter().collect(),
            platform,
        }
    }

    pub fn platform(&self) -> Platform {
        self.platform
    }

    /// Reads one environment variable, treating an empty value as unset.
    pub fn env_var(&self, key: &str) -> Option<&str> {
        self.var(key)
    }

    fn var(&self, key: &str) -> Option<&str> {
        self.env
            .get(key)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }

    pub fn home_dir(&self) -> Result<PathBuf, PathError> {
        if self.platform == Platform::Windows {
            if let Some(profile) = self.var("USERPROFILE") {
                return Ok(PathBuf::from(profile));
            }
            if let (Some(drive), Some(path)) = (self.var("HOMEDRIVE"), self.var("HOMEPATH")) {
                return Ok(PathBuf::from(format!("{drive}{path}")));
            }
            return Err(PathError::HomeNotSet);
        }

        self.var("HOME")
            .map(PathBuf::from)
            .ok_or(PathError::HomeNotSet)
    }

    /// `$XDG_CONFIG_HOME/candela` on Linux, `~/.config/candela` on macOS and
    /// `%APPDATA%\candela` on Windows.
    pub fn config_dir(&self) -> Result<PathBuf, PathError> {
        if self.platform == Platform::Windows {
            let app_data = self.var("APPDATA").ok_or(PathError::AppDataNotSet)?;
            return Ok(PathBuf::from(app_data).join("candela"));
        }
        Ok(self.xdg_config_home()?.join("candela"))
    }

    pub fn config_path(&self) -> Result<PathBuf, PathError> {
        Ok(self.config_dir()?.join("config.yaml"))
    }

    /// The pre-XDG location, migrated on first launch.
    pub fn legacy_config_path(&self) -> Result<PathBuf, PathError> {
        Ok(self.home_dir()?.join(".candela.yaml"))
    }

    /// Application Default Credentials.
    ///
    /// Deliberately not XDG-aware: the Go CLI hardcodes `~/.config/gcloud`, and
    /// honouring `XDG_CONFIG_HOME` here would make the app read a file the CLI
    /// never writes. `$CLOUDSDK_CONFIG` is the supported override.
    pub fn adc_credential_path(&self) -> Result<PathBuf, PathError> {
        if let Some(config) = self.var("CLOUDSDK_CONFIG") {
            return Ok(PathBuf::from(config).join(ADC_FILE));
        }

        if self.platform == Platform::Windows {
            let app_data = self.var("APPDATA").ok_or(PathError::AppDataNotSet)?;
            return Ok(PathBuf::from(app_data).join("gcloud").join(ADC_FILE));
        }

        Ok(self
            .home_dir()?
            .join(".config")
            .join("gcloud")
            .join(ADC_FILE))
    }

    /// `$XDG_CONFIG_HOME` when it is absolute, otherwise `~/.config`.
    ///
    /// A relative value is not a valid base directory per the XDG spec, and
    /// resolving it against the working directory would make the app's config
    /// location depend on where it was launched from.
    fn xdg_config_home(&self) -> Result<PathBuf, PathError> {
        if self.platform == Platform::Linux
            && let Some(xdg) = self.var("XDG_CONFIG_HOME")
        {
            let candidate = PathBuf::from(xdg);
            if candidate.is_absolute() {
                return Ok(candidate);
            }
        }
        Ok(self.home_dir()?.join(".config"))
    }

    /// Directories a GUI launch is missing but a shell launch has.
    ///
    /// A desktop-launched app inherits a minimal `PATH`, which is why
    /// `candela`, `gcloud` and `brew` appear "not installed" in a packaged
    /// build while working fine in a terminal.
    pub fn extra_cli_paths(&self) -> Result<Vec<PathBuf>, PathError> {
        let home = self.home_dir()?;

        if self.platform == Platform::Windows {
            let mut paths = Vec::new();
            if let Some(local) = self.var("LOCALAPPDATA") {
                paths.push(
                    PathBuf::from(local)
                        .join("Google")
                        .join("Cloud SDK")
                        .join("google-cloud-sdk")
                        .join("bin"),
                );
            }
            let program_files = self
                .var("ProgramFiles")
                .map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
            paths.push(
                program_files
                    .join("Google")
                    .join("Cloud SDK")
                    .join("google-cloud-sdk")
                    .join("bin"),
            );
            paths.push(home.join("google-cloud-sdk").join("bin"));
            return Ok(paths);
        }

        let mut extras = vec![
            home.join("google-cloud-sdk").join("bin"),
            PathBuf::from("/usr/local/google-cloud-sdk/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/home/linuxbrew/.linuxbrew/bin"),
            PathBuf::from("/home/linuxbrew/bin"),
            PathBuf::from("/opt/homebrew/share/google-cloud-sdk/bin"),
            home.join(".local").join("bin"),
        ];

        // `mise exec go@latest` sets GOBIN to the Go install's own bin, so a
        // `go install` done through mise lands under the mise data directory
        // instead of `~/go/bin`. Each Go version has its own bin.
        extras.extend(mise_go_bins(&home));

        // `go install` without GOBIN writes here, which is how a contributor
        // build of the CLI reaches the app.
        extras.push(home.join("go").join("bin"));

        // A tool installed through mise's Go backend is reachable through its
        // shim, even when the app was launched without mise activated.
        extras.push(home.join(".local").join("share").join("mise").join("shims"));

        Ok(extras)
    }

    /// The process environment with the trusted tool directories prepended to
    /// `PATH`.
    ///
    /// An empty `PATH` gets the extras alone rather than a leading separator: an
    /// empty entry in `PATH` means "current directory" on Unix, which would let
    /// a binary dropped next to the app run instead of the real one.
    pub fn augmented_env(
        &self,
        additional: &[PathBuf],
        filter_existing: bool,
    ) -> Result<BTreeMap<String, String>, PathError> {
        let mut env = self.env.clone();

        let mut extras: Vec<PathBuf> = self.extra_cli_paths()?;
        extras.extend_from_slice(additional);
        if filter_existing {
            extras.retain(|path| path.is_dir());
        }
        if extras.is_empty() {
            return Ok(env);
        }

        let joined = extras
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(&self.platform.path_separator().to_string());

        let path_key = env
            .keys()
            .find(|key| key.eq_ignore_ascii_case("PATH"))
            .cloned()
            .unwrap_or_else(|| "PATH".to_owned());

        env.insert(
            path_key.clone(),
            match env.get(&path_key).filter(|value| !value.is_empty()) {
                Some(existing) => format!("{joined}{}{existing}", self.platform.path_separator()),
                None => joined,
            },
        );

        Ok(env)
    }
}

/// The `bin` directory of every Go toolchain mise has installed.
///
/// `mise exec go@latest` points GOBIN at the active toolchain, so the binary
/// `go install` produces belongs to that version, not to `$HOME/go/bin`.
fn mise_go_bins(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(home.join(".local/share/mise/installs/go")) else {
        return Vec::new();
    };

    let mut bins: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("bin"))
        .filter(|bin| bin.is_dir())
        .collect();
    bins.sort();
    bins
}

pub fn join(base: &Path, child: &str) -> PathBuf {
    base.join(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(platform: Platform, vars: &[(&str, &str)]) -> Paths {
        Paths::new(
            vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
            platform,
        )
    }

    #[test]
    fn linux_honours_an_absolute_xdg_dir() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("XDG_CONFIG_HOME", "/tmp/xdg")],
        );
        assert_eq!(p.config_dir().unwrap(), Path::new("/tmp/xdg/candela"));
        assert_eq!(
            p.config_path().unwrap(),
            Path::new("/tmp/xdg/candela/config.yaml")
        );
    }

    #[test]
    fn linux_ignores_a_relative_xdg_dir() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("XDG_CONFIG_HOME", "relative/dir")],
        );
        assert_eq!(
            p.config_dir().unwrap(),
            Path::new("/home/dev/.config/candela")
        );
    }

    #[test]
    fn linux_treats_an_empty_xdg_dir_as_unset() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("XDG_CONFIG_HOME", "")],
        );
        assert_eq!(
            p.config_dir().unwrap(),
            Path::new("/home/dev/.config/candela")
        );
    }

    #[test]
    fn macos_ignores_xdg_entirely() {
        let p = paths(
            Platform::MacOs,
            &[("HOME", "/Users/dev"), ("XDG_CONFIG_HOME", "/tmp/xdg")],
        );
        assert_eq!(
            p.config_dir().unwrap(),
            Path::new("/Users/dev/.config/candela")
        );
    }

    /// Windows paths are assertions about segments, not about the separator this
    /// host happens to use: `PathBuf` on Linux cannot produce backslashes.
    fn normalized(path: &Path) -> String {
        path.display().to_string().replace('\\', "/")
    }

    #[test]
    fn windows_uses_appdata_and_falls_back_to_drive_plus_path() {
        let p = paths(
            Platform::Windows,
            &[
                ("APPDATA", r"C:\Users\dev\AppData\Roaming"),
                ("HOMEDRIVE", "C:"),
                ("HOMEPATH", r"\Users\dev"),
            ],
        );
        assert_eq!(
            normalized(&p.config_dir().unwrap()),
            "C:/Users/dev/AppData/Roaming/candela"
        );
        assert_eq!(normalized(&p.home_dir().unwrap()), "C:/Users/dev");
    }

    #[test]
    fn windows_without_appdata_reports_what_is_missing() {
        let p = paths(Platform::Windows, &[("USERPROFILE", r"C:\Users\dev")]);
        assert_eq!(p.config_dir().unwrap_err(), PathError::AppDataNotSet);
    }

    #[test]
    fn missing_home_is_an_error_not_an_empty_path() {
        let p = paths(Platform::Linux, &[]);
        assert_eq!(p.home_dir().unwrap_err(), PathError::HomeNotSet);
        assert!(p.config_path().is_err());
    }

    #[test]
    fn adc_is_not_xdg_aware_but_honours_cloudsdk_config() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("XDG_CONFIG_HOME", "/tmp/xdg")],
        );
        assert_eq!(
            p.adc_credential_path().unwrap(),
            Path::new("/home/dev/.config/gcloud/application_default_credentials.json")
        );

        let overridden = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("CLOUDSDK_CONFIG", "/custom/gcloud")],
        );
        assert_eq!(
            overridden.adc_credential_path().unwrap(),
            Path::new("/custom/gcloud/application_default_credentials.json")
        );
    }

    #[test]
    fn legacy_config_lives_in_the_home_directory() {
        let p = paths(Platform::Linux, &[("HOME", "/home/dev")]);
        assert_eq!(
            p.legacy_config_path().unwrap(),
            Path::new("/home/dev/.candela.yaml")
        );
    }

    #[test]
    fn augmented_env_prepends_extras_to_path() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("PATH", "/usr/bin")],
        );
        let env = p.augmented_env(&[], false).unwrap();
        let path = env.get("PATH").unwrap();
        let expected_head = "/home/dev/google-cloud-sdk/bin:/usr/local/google-cloud-sdk/bin";
        assert!(path.starts_with(expected_head), "got {path}");
        assert!(path.ends_with(":/usr/bin"));
    }

    #[test]
    fn augmented_env_never_leads_with_a_separator() {
        let p = paths(Platform::Linux, &[("HOME", "/home/dev")]);
        let env = p.augmented_env(&[], false).unwrap();
        let path = env.get("PATH").unwrap();
        assert!(!path.starts_with(':'), "empty PATH entry means CWD: {path}");
    }

    #[test]
    fn augmented_env_finds_a_differently_cased_path_key() {
        let p = paths(
            Platform::Windows,
            &[("USERPROFILE", r"C:\Users\dev"), ("Path", r"C:\Windows")],
        );
        let env = p.augmented_env(&[], false).unwrap();
        let path = env.get("Path").expect("existing key reused");
        assert!(path.ends_with(r";C:\Windows"), "got {path}");
        assert!(!env.contains_key("PATH"));
    }

    #[test]
    fn augmented_env_filters_missing_directories_when_asked() {
        let p = paths(
            Platform::Linux,
            &[("HOME", "/home/dev"), ("PATH", "/usr/bin")],
        );
        let env = p
            .augmented_env(&[PathBuf::from("/definitely/not/here")], true)
            .unwrap();
        assert!(
            !env.get("PATH").unwrap().contains("/definitely/not/here"),
            "a non-existent directory must not be injected"
        );
    }

    #[test]
    fn extras_are_ordered_so_the_first_match_wins() {
        let p = paths(Platform::Linux, &[("HOME", "/home/dev")]);
        let extras = p.extra_cli_paths().unwrap();
        assert_eq!(extras[0], Path::new("/home/dev/google-cloud-sdk/bin"));
        assert_eq!(extras[1], Path::new("/usr/local/google-cloud-sdk/bin"));
        assert!(extras.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(extras.contains(&PathBuf::from("/home/linuxbrew/.linuxbrew/bin")));
        assert!(extras.contains(&PathBuf::from("/home/dev/go/bin")));
        assert!(extras.contains(&PathBuf::from("/home/dev/.local/share/mise/shims")));
    }

    #[test]
    fn a_go_toolchain_installed_by_mise_is_on_the_search_list() {
        let home = std::env::temp_dir()
            .join("candela-paths-tests")
            .join(format!("mise-go-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let bin = home.join(".local/share/mise/installs/go/1.27.4/bin");
        std::fs::create_dir_all(&bin).unwrap();

        let p = Paths::new(
            [("HOME".to_owned(), home.display().to_string())],
            Platform::Linux,
        );
        let extras = p.extra_cli_paths().unwrap();
        assert!(
            extras.contains(&bin),
            "a candela installed by mise Go must be found: {extras:?}"
        );
    }
}
