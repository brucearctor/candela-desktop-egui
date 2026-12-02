//! Installing the `candela` CLI when this machine has none.
//!
//! Homebrew is the supported channel in the project's own README, so it is
//! tried first. Mise is next, installing the release binary from GitHub, which
//! works without an activated shell and without a Go toolchain. A system Go is
//! the last fallback, and the error names the command to run by hand when none
//! exists.
//!
//! The command runner is injected so the tests exercise the real argument
//! lists without touching a developer's Homebrew or mise config.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::services::brew;
use crate::services::paths::Paths;
use crate::services::process;

pub const FORMULA: &str = "candelahq/tap/candela";
pub const GO_PACKAGE: &str = "github.com/candelahq/candela/cmd/candela@latest";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Homebrew,
    Mise,
    Go,
}

impl Method {
    pub fn label(self) -> &'static str {
        match self {
            Self::Homebrew => "Homebrew",
            Self::Mise => "mise",
            Self::Go => "go install",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    AlreadyInstalled(PathBuf),
    Installed {
        method: Method,
        /// Where the new binary was found. `None` when the installer succeeded
        /// but the binary is not on a path this app searches.
        path: Option<PathBuf>,
    },
}

impl Outcome {
    pub fn message(&self) -> String {
        match self {
            Self::AlreadyInstalled(path) => {
                format!("candela is already installed at {}", path.display())
            }
            Self::Installed {
                method,
                path: Some(path),
            } => format!("installed with {} at {}", method.label(), path.display()),
            Self::Installed { method, path: None } => format!(
                "installed with {}. The binary is not on a path this app searches yet; restart Candela Desktop.",
                method.label()
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallError {
    pub message: String,
}

impl InstallError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for InstallError {}

/// The binary this app would spawn, found the same way the process manager
/// finds it (environment `PATH` first, then the usual install directories).
pub fn detect(paths: &Paths) -> Option<PathBuf> {
    process::which("candela", paths)
}

pub fn install(paths: &Paths) -> Result<Outcome, InstallError> {
    install_with_detector(
        paths,
        brew::resolve(paths),
        process::which("mise", paths),
        process::which("go", paths),
        detect,
    )
}

fn install_with_detector(
    paths: &Paths,
    brew_binary: Option<PathBuf>,
    mise_binary: Option<PathBuf>,
    go_binary: Option<PathBuf>,
    detect_candela: impl Fn(&Paths) -> Option<PathBuf>,
) -> Result<Outcome, InstallError> {
    if let Some(found) = detect_candela(paths) {
        return Ok(Outcome::AlreadyInstalled(found));
    }

    if let Some(brew_binary) = brew_binary {
        run(&brew_binary, &["install", FORMULA], "brew", paths)?;
        return Ok(Outcome::Installed {
            method: Method::Homebrew,
            path: detect_candela(paths),
        });
    }

    if let Some(mise_binary) = mise_binary {
        // The GitHub backend installs the official release binary and a shim in
        // the mise data directory. That path is searched already, so the app
        // finds the CLI without an activated shell or a Go toolchain.
        let mise_outcome = run(
            &mise_binary,
            &["use", "--global", "github:candelahq/candela@latest"],
            "mise",
            paths,
        );

        match mise_outcome {
            Ok(()) => {
                return Ok(Outcome::Installed {
                    method: Method::Mise,
                    path: detect_candela(paths),
                });
            }
            Err(error) => {
                if let Some(go_binary) = go_binary {
                    run(&go_binary, &["install", GO_PACKAGE], "go", paths)?;
                    return Ok(Outcome::Installed {
                        method: Method::Go,
                        path: detect_candela(paths),
                    });
                }
                return Err(error);
            }
        }
    }

    if let Some(go_binary) = go_binary {
        run(&go_binary, &["install", GO_PACKAGE], "go", paths)?;
        return Ok(Outcome::Installed {
            method: Method::Go,
            path: detect_candela(paths),
        });
    }

    Err(InstallError::new(format!(
        "candela is not installed, and Homebrew, mise, and Go are all unavailable. Install it with `brew install {FORMULA}`."
    )))
}

fn run(binary: &Path, args: &[&str], label: &str, paths: &Paths) -> Result<(), InstallError> {
    let mut command = Command::new(binary);
    command.args(args);

    // Homebrew and `go install` write under `$HOME`. Setting it from `Paths`
    // keeps the command and the lookup that follows it in the same sandbox
    // when a test (or an embedding caller) supplies its own environment.
    if let Ok(home) = paths.home_dir() {
        command.env("HOME", home);
    }

    let output = command
        .output()
        .map_err(|error| InstallError::new(format!("could not run {label}: {error}")))?;

    if output.status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&output.stderr);
    let detail = stderr.trim();
    Err(InstallError::new(if detail.is_empty() {
        format!("{label} {} failed", args.join(" "))
    } else {
        format!("{label} {} failed: {detail}", args.join(" "))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;
    use std::os::unix::fs::PermissionsExt;

    fn sandbox(name: &str) -> (PathBuf, Paths) {
        let dir = std::env::temp_dir()
            .join("candela-install-tests")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();

        let paths = Paths::new(
            [
                ("HOME".to_owned(), dir.display().to_string()),
                ("PATH".to_owned(), dir.join("bin").display().to_string()),
            ],
            Platform::Linux,
        );
        (dir, paths)
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn detect_in_sandbox(paths: &Paths) -> Option<PathBuf> {
        let mut dirs: Vec<PathBuf> = paths
            .env_var("PATH")
            .map(|value| std::env::split_paths(value).collect())
            .unwrap_or_default();
        if let Ok(home) = paths.home_dir() {
            dirs.push(home.join("bin"));
            dirs.push(home.join("go").join("bin"));
            dirs.push(home.join(".local").join("share").join("mise").join("shims"));
        }
        dirs.into_iter()
            .map(|dir| dir.join("candela"))
            .find(|candidate| candidate.is_file())
    }

    fn install_with(
        paths: &Paths,
        brew_binary: Option<PathBuf>,
        mise_binary: Option<PathBuf>,
        go_binary: Option<PathBuf>,
    ) -> Result<Outcome, InstallError> {
        install_with_detector(
            paths,
            brew_binary,
            mise_binary,
            go_binary,
            detect_in_sandbox,
        )
    }

    #[test]
    fn a_binary_already_on_path_is_reported_not_reinstalled() {
        let (dir, paths) = sandbox("already");
        let candela = script(&dir, "candela", "exit 0");

        assert_eq!(detect(&paths).as_deref(), Some(candela.as_path()));
        assert_eq!(
            install_with_detector(&paths, None, None, None, detect),
            Ok(Outcome::AlreadyInstalled(candela))
        );
    }

    #[test]
    fn homebrew_is_tried_first_and_the_arguments_are_the_documented_ones() {
        let (dir, paths) = sandbox("brew");
        let log = dir.join("brew.log");
        let brew_binary = script(
            &dir,
            "brew",
            &format!("echo \"$@\" > {}\nexit 0", log.display()),
        );

        let outcome = install_with(&paths, Some(brew_binary), None, None).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Installed {
                method: Method::Homebrew,
                ..
            }
        ));
        assert_eq!(
            std::fs::read_to_string(log).unwrap().trim(),
            format!("install {FORMULA}")
        );
        assert!(outcome.message().contains("Homebrew"));
    }

    #[test]
    fn go_is_the_fallback_when_homebrew_and_mise_are_absent() {
        let (dir, paths) = sandbox("go");
        let log = dir.join("go.log");
        let go_binary = script(
            &dir,
            "go",
            &format!("echo \"$@\" > {}\nexit 0", log.display()),
        );

        let outcome = install_with(&paths, None, None, Some(go_binary)).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Installed {
                method: Method::Go,
                ..
            }
        ));
        assert_eq!(
            std::fs::read_to_string(log).unwrap().trim(),
            format!("install {GO_PACKAGE}")
        );
    }

    #[test]
    fn mise_installs_the_release_and_is_preferred_over_a_system_go() {
        let (dir, paths) = sandbox("mise");
        let log = dir.join("mise.log");
        let mise_binary = script(
            &dir,
            "mise",
            &format!(
                "echo \"$@\" > {}\nmkdir -p \"$HOME/.local/share/mise/shims\"\nprintf '#!/bin/sh\\nexit 0\\n' > \"$HOME/.local/share/mise/shims/candela\"\nchmod +x \"$HOME/.local/share/mise/shims/candela\"\nexit 0",
                log.display()
            ),
        );
        let go_binary = script(&dir, "go", "exit 99");

        let outcome = install_with(&paths, None, Some(mise_binary), Some(go_binary)).unwrap();
        match outcome {
            Outcome::Installed {
                method: Method::Mise,
                path: Some(path),
            } => assert!(path.ends_with("mise/shims/candela")),
            other => panic!("expected a mise install, got {other:?}"),
        }

        let args = std::fs::read_to_string(log).unwrap();
        assert!(
            args.contains("use --global github:candelahq/candela@latest"),
            "{args}"
        );
    }

    #[test]
    fn a_broken_mise_falls_back_to_a_system_go() {
        let (dir, paths) = sandbox("mise-fails");
        let mise_binary = script(&dir, "mise", "echo 'go is not installed' >&2\nexit 1");
        let log = dir.join("go.log");
        let go_binary = script(
            &dir,
            "go",
            &format!("echo \"$@\" > {}\nexit 0", log.display()),
        );

        let outcome = install_with(&paths, None, Some(mise_binary), Some(go_binary)).unwrap();
        assert!(matches!(
            outcome,
            Outcome::Installed {
                method: Method::Go,
                ..
            }
        ));
        assert_eq!(
            std::fs::read_to_string(log).unwrap().trim(),
            format!("install {GO_PACKAGE}")
        );
    }

    #[test]
    fn a_failing_installer_keeps_its_own_explanation() {
        let (dir, paths) = sandbox("fails");
        let brew_binary = script(&dir, "brew", "echo 'tap not found' >&2\nexit 1");

        let error = install_with(&paths, Some(brew_binary), None, None).unwrap_err();
        assert!(error.to_string().contains("tap not found"), "{error}");
    }

    #[test]
    fn without_a_tool_the_error_names_the_command_to_run() {
        let (_dir, paths) = sandbox("nothing");

        // A real Homebrew on the test machine would not change this call: the
        // fallback paths are passed explicitly.
        let error = install_with(&paths, None, None, None).unwrap_err();
        assert!(error.to_string().contains("brew install"), "{error}");
        assert!(error.to_string().contains(FORMULA), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn an_installed_binary_is_found_where_the_installer_left_it() {
        let (dir, paths) = sandbox("found-after");
        let brew_binary = script(
            &dir,
            "brew",
            "printf '#!/bin/sh\\nexit 0\\n' > \"$HOME/bin/candela\"\nchmod +x \"$HOME/bin/candela\"",
        );

        let outcome = install_with(&paths, Some(brew_binary), None, None).unwrap();
        match outcome {
            Outcome::Installed {
                method: Method::Homebrew,
                path: Some(path),
            } => assert!(path.ends_with("bin/candela")),
            other => panic!("expected an installed path, got {other:?}"),
        }
    }
}
