//! Homebrew, for the upgrade path.
//!
//! The tests run the real argument lists and JSON parsing against a fake `brew`
//! script, so they exercise the same code without a Homebrew install.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::services::paths::Paths;

/// Where Homebrew lives, most specific first. Linuxbrew installs under
/// `/home/linuxbrew`.
const KNOWN_PATHS: [&str; 4] = [
    "/opt/homebrew/bin/brew",
    "/usr/local/bin/brew",
    "/home/linuxbrew/.linuxbrew/bin/brew",
    "/home/linuxbrew/bin/brew",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrewError {
    pub message: String,
}

impl BrewError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for BrewError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for BrewError {}

/// A GUI launch has a minimal `PATH`, which is why the known locations are tried
/// before the environment: "brew not installed" when it is installed is the bug
/// this prevents.
///
/// `CANDELA_BREW` is an explicit override for tests and scripted launches, which
/// otherwise pick up the runner's real Homebrew instead of the fake one.
pub fn resolve(paths: &Paths) -> Option<PathBuf> {
    if let Some(explicit) = paths.env_var("CANDELA_BREW") {
        let path = PathBuf::from(explicit);
        return path.is_file().then_some(path);
    }

    for candidate in KNOWN_PATHS {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }

    // `paths` first: a test (or an embedding caller) supplies its own environment,
    // and reading the process environment behind its back would make the lookup
    // untestable and the two views disagree.
    let search_path = paths
        .env_var("PATH")
        .map(str::to_owned)
        .or_else(|| std::env::var("PATH").ok());

    let mut dirs: Vec<PathBuf> = search_path
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    dirs.extend(paths.extra_cli_paths().unwrap_or_default());

    dirs.into_iter()
        .map(|dir| dir.join("brew"))
        .find(|candidate| candidate.is_file())
}

/// A cask's receipt, which is what remains after Homebrew copies an app into
/// `/Applications`.
pub fn has_cask_receipt(name: &str) -> bool {
    ["/opt/homebrew", "/usr/local", "/home/linuxbrew/.linuxbrew"]
        .iter()
        .any(|prefix| Path::new(prefix).join("Caskroom").join(name).is_dir())
}

pub fn is_installed(paths: &Paths) -> bool {
    let Some(brew) = resolve(paths) else {
        return false;
    };

    output_of(&brew, &["--version"]).is_ok()
}

pub fn cask_installed(paths: &Paths, cask: &str) -> bool {
    let Some(brew) = resolve(paths) else {
        return false;
    };

    match output_of(&brew, &["list", "--cask"]) {
        Ok(listed) => listed.lines().any(|line| line.trim() == short_name(cask)),
        Err(_) => false,
    }
}

pub fn installed_version(paths: &Paths, cask: &str) -> Option<String> {
    let brew = resolve(paths)?;
    let json = output_of(&brew, &["info", "--json=v2", "--cask", cask]).ok()?;
    installed_from_info(&json)
}

pub fn installed_from_info(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value
        .get("casks")?
        .as_array()?
        .first()?
        .get("installed")?
        .as_str()
        .map(str::to_owned)
}

/// Falls back to the bare name: a tap-qualified name fails when the tap was
/// renamed, and the local cask still upgrades.
pub fn upgrade_cask(paths: &Paths, cask: &str) -> Result<(), BrewError> {
    let brew = resolve(paths)
        .ok_or_else(|| BrewError::new("Homebrew is not installed on this machine"))?;

    let attempts = [
        vec!["upgrade", "--cask", cask],
        vec!["upgrade", "--cask", short_name(cask)],
    ];

    let mut last = BrewError::new("brew upgrade did not run");

    for args in attempts {
        match output_of(&brew, &args) {
            Ok(_) => return Ok(()),
            Err(error) => last = error,
        }
    }

    Err(last)
}

fn short_name(cask: &str) -> &str {
    cask.rsplit('/').next().unwrap_or(cask)
}

fn output_of(binary: &Path, args: &[&str]) -> Result<String, BrewError> {
    // `exec` refuses a file another process holds open for writing, with ETXTBSY.
    // Two real cases: brew rewriting itself during an upgrade, and a test writing
    // its fake brew while a sibling test forks. The condition clears as soon as
    // that writer closes, so retry briefly rather than calling Homebrew broken.
    let mut attempts = 0;
    let output = loop {
        match Command::new(binary).args(args).output() {
            Ok(output) => break output,
            Err(error)
                if error.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 50 =>
            {
                attempts += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => return Err(BrewError::new(error.to_string())),
        }
    };

    if !output.status.success() {
        return Err(BrewError::new(format!(
            "brew {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;
    use std::os::unix::fs::PermissionsExt;

    fn fake_brew(name: &str, script: &str) -> (PathBuf, Paths) {
        // Unique per run: a leftover executable from an earlier run makes
        // `write` fail with ETXTBSY, which is a test artifact, not a brew bug.
        let dir = std::env::temp_dir()
            .join("candela-brew-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();

        let brew = dir.join("bin/brew");
        std::fs::write(&brew, script).unwrap();
        std::fs::set_permissions(&brew, std::fs::Permissions::from_mode(0o755)).unwrap();

        let paths = Paths::new(
            [
                ("HOME".to_owned(), dir.display().to_string()),
                ("PATH".to_owned(), dir.join("bin").display().to_string()),
                ("CANDELA_BREW".to_owned(), brew.display().to_string()),
            ],
            Platform::Linux,
        );

        (brew, paths)
    }

    #[test]
    fn a_missing_brew_is_reported_rather_than_guessed() {
        let paths = Paths::new(
            [("PATH".to_owned(), "/nonexistent-bin".to_owned())],
            Platform::Linux,
        );

        // The known locations may exist on a developer machine; the assertion is
        // that resolve never invents a path.
        if let Some(found) = resolve(&paths) {
            assert!(found.is_file());
        }
    }

    #[test]
    fn an_explicit_brew_override_skips_the_host_install() {
        let (brew, paths) = fake_brew("override", "#!/bin/sh\nexit 0\n");
        assert_eq!(resolve(&paths).as_deref(), Some(brew.as_path()));
    }

    #[test]
    fn upgrading_without_brew_refuses_with_a_reason() {
        let paths = Paths::new(
            [("PATH".to_owned(), "/nonexistent-bin".to_owned())],
            Platform::Linux,
        );

        if resolve(&paths).is_some() {
            return; // a real Homebrew exists here; nothing to assert
        }

        let error = upgrade_cask(&paths, "candelahq/tap/candela-desktop").unwrap_err();
        assert!(
            error.to_string().contains("Homebrew is not installed"),
            "{error}"
        );
    }

    #[test]
    fn the_installed_version_is_read_from_brew_json() {
        let json = r#"{"formulae":[],"casks":[{"token":"candela-desktop","installed":"0.8.2"}]}"#;
        assert_eq!(installed_from_info(json).as_deref(), Some("0.8.2"));
    }

    #[test]
    fn a_cask_with_no_installed_field_reports_nothing() {
        assert_eq!(installed_from_info(r#"{"casks":[{"token":"x"}]}"#), None);
        assert_eq!(installed_from_info("not json"), None);
        assert_eq!(installed_from_info(r#"{"casks":[]}"#), None);
    }

    #[test]
    fn a_real_fake_brew_is_found_and_asked_the_right_questions() {
        let (brew, paths) = fake_brew(
            "found",
            "#!/bin/sh\ncase \"$1\" in\n--version) echo 'Homebrew 4.5.0';;\nlist) echo 'candela-desktop';;\ninfo) echo '{\"casks\":[{\"installed\":\"0.9.9\"}]}';;\nesac\n",
        );

        assert_eq!(resolve(&paths).as_deref(), Some(brew.as_path()));
        assert!(is_installed(&paths));
        assert!(cask_installed(&paths, "candelahq/tap/candela-desktop"));
        assert_eq!(
            installed_version(&paths, "candelahq/tap/candela-desktop").as_deref(),
            Some("0.9.9")
        );
    }

    #[test]
    fn a_cask_that_is_not_listed_is_not_installed() {
        let (_brew, paths) = fake_brew(
            "absent",
            "#!/bin/sh\ncase \"$1\" in\n--version) echo 'Homebrew 4.5.0';;\nlist) echo 'something-else';;\nesac\n",
        );

        assert!(!cask_installed(&paths, "candelahq/tap/candela-desktop"));
    }

    #[test]
    fn the_upgrade_tries_the_tap_then_the_bare_name() {
        let (_brew, paths) = fake_brew(
            "upgrade",
            "#!/bin/sh\nif [ \"$1\" = upgrade ] && [ \"$3\" = \"candelahq/tap/candela-desktop\" ]; then echo 'tap gone' >&2; exit 1; fi\nexit 0\n",
        );

        assert_eq!(
            upgrade_cask(&paths, "candelahq/tap/candela-desktop"),
            Ok(())
        );
    }

    #[test]
    fn a_failing_upgrade_keeps_the_last_reason() {
        let (_brew, paths) = fake_brew(
            "upgrade-fails",
            "#!/bin/sh\necho 'Error: Cask not installed' >&2\nexit 1\n",
        );

        let error = upgrade_cask(&paths, "candelahq/tap/candela-desktop").unwrap_err();
        assert!(error.to_string().contains("Cask not installed"), "{error}");
    }

    #[test]
    fn the_short_name_is_what_brew_list_prints() {
        assert_eq!(
            short_name("candelahq/tap/candela-desktop"),
            "candela-desktop"
        );
        assert_eq!(short_name("candela-desktop"), "candela-desktop");
    }
}
