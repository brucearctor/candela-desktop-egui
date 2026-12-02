//! A native file chooser, borrowed from the desktop instead of built in.
//!
//! GPUI has no file dialog. Rather than pull a second UI stack (GTK or a portal
//! client) into a tray app that deliberately avoids GTK, this asks the dialog
//! the session already ships: Zenity or KDialog on Linux, `osascript` on macOS.
//! When neither exists, Settings still lets the user type the path.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::services::paths::Paths;
use crate::services::process;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picker {
    pub program: PathBuf,
    pub args: Vec<String>,
}

/// The chooser this desktop has, if any.
pub fn command(paths: &Paths, title: &str, start: &Path) -> Option<Picker> {
    #[cfg(target_os = "linux")]
    {
        if let Some(zenity) = process::which("zenity", paths) {
            return Some(Picker {
                program: zenity,
                args: vec![
                    "--file-selection".to_owned(),
                    format!("--title={title}"),
                    format!("--filename={}/", start.display()),
                ],
            });
        }

        if let Some(kdialog) = process::which("kdialog", paths) {
            return Some(Picker {
                program: kdialog,
                args: vec![
                    "--getopenfilename".to_owned(),
                    start.display().to_string(),
                    "*.yaml *.yml|YAML files".to_owned(),
                ],
            });
        }

        None
    }

    #[cfg(target_os = "macos")]
    {
        let _ = start;
        let osascript = process::which("osascript", paths)?;
        Some(Picker {
            program: osascript,
            args: vec![
                "-e".to_owned(),
                format!("POSIX path of (choose file with prompt \"{title}\")"),
            ],
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (paths, title, start);
        None
    }
}

/// Runs the chooser and returns what was picked. `Ok(None)` is a cancel, which
/// is not a failure the page should paint red.
pub fn pick(paths: &Paths, title: &str, start: &Path) -> Result<Option<PathBuf>, String> {
    let Some(picker) = command(paths, title, start) else {
        return Err("no native file picker found — type or paste the path instead".to_owned());
    };

    let output = Command::new(&picker.program)
        .args(&picker.args)
        .output()
        .map_err(|error| format!("could not open the file picker: {error}"))?;

    if !output.status.success() {
        // Every chooser here exits non-zero when the user cancels.
        return Ok(None);
    }

    let selected = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    Ok((!selected.is_empty()).then(|| PathBuf::from(selected)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;
    use std::os::unix::fs::PermissionsExt;

    fn sandbox(name: &str) -> (PathBuf, Paths) {
        let dir = std::env::temp_dir()
            .join("candela-file-picker-tests")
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

    fn fake(dir: &Path, name: &str) {
        let path = dir.join("bin").join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zenity_is_preferred_and_the_start_directory_is_absolute() {
        let (dir, paths) = sandbox("zenity");
        fake(&dir, "zenity");
        fake(&dir, "kdialog");

        let picker = command(&paths, "Choose config", Path::new("/home/dev")).unwrap();
        assert!(picker.program.ends_with("bin/zenity"));
        assert!(picker.args.iter().any(|arg| arg == "--file-selection"));
        assert!(picker.args.iter().any(|arg| arg == "--filename=/home/dev/"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kdialog_is_the_fallback() {
        let (dir, paths) = sandbox("kdialog");
        fake(&dir, "kdialog");

        let picker = command(&paths, "Choose config", Path::new("/home/dev")).unwrap();
        assert!(picker.program.ends_with("bin/kdialog"));
        assert!(picker.args.iter().any(|arg| arg == "--getopenfilename"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn no_dialog_reports_that_typing_is_still_possible() {
        let (_dir, paths) = sandbox("none");

        // A machine may really have Zenity installed; the assertion is that the
        // fallback message names the alternative rather than claiming a picker.
        if command(&paths, "Choose config", Path::new("/home/dev")).is_none() {
            let error = pick(&paths, "Choose config", Path::new("/home/dev")).unwrap_err();
            assert!(error.contains("type or paste"), "{error}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn osascript_is_chosen_on_macos() {
        let (dir, paths) = sandbox("osascript");
        fake(&dir, "osascript");

        let picker = command(&paths, "Choose config", Path::new("/Users/dev")).unwrap();
        assert!(picker.program.ends_with("bin/osascript"));
        assert!(picker.args.iter().any(|arg| arg.contains("choose file")));
    }
}
