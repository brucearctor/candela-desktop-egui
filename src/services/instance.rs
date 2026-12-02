//! One running app per machine, and a way to ask it to show itself.
//!
//! Closing the window leaves the process alive with a tray icon; a second launch
//! must raise that process instead of opening a second window with a second tray
//! icon and a second poll loop. A Unix socket in the runtime directory is the
//! lock and the channel at once: the primary binds it, a later launch connects,
//! says show, and exits.
//!
//! The tests use real sockets, because the failure mode here is a stale file that
//! looks like a live app.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::services::paths::{PathError, Paths};

const SHOW: &str = "show";
const ACK: &str = "ok";

#[derive(Debug)]
pub enum InstanceError {
    Paths(PathError),
    Io { path: PathBuf, message: String },
}

impl std::fmt::Display for InstanceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(error) => write!(f, "{error}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
        }
    }
}

impl std::error::Error for InstanceError {}

pub enum Acquire {
    Primary(Primary),
    /// Another process owns it; this one asked to be shown and should exit.
    Secondary,
}

pub struct Primary {
    path: PathBuf,
    pending_shows: Arc<AtomicUsize>,
}

impl Primary {
    pub fn take_show_requests(&self) -> usize {
        self.pending_shows.swap(0, Ordering::SeqCst)
    }

    pub fn socket_path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `$XDG_RUNTIME_DIR/candela-desktop.sock`, falling back to the config directory.
///
/// The runtime directory is the right home for a socket: it is per-user, cleared
/// at logout, and not backed up.
pub fn socket_path(paths: &Paths) -> Result<PathBuf, InstanceError> {
    // Explicit override, so a test or a scripted launch can isolate itself
    // without repointing XDG_RUNTIME_DIR, which the compositor also lives in.
    if let Some(explicit) = paths.env_var("CANDELA_INSTANCE_SOCKET") {
        return Ok(PathBuf::from(explicit));
    }

    if let Some(runtime) = paths.env_var("XDG_RUNTIME_DIR") {
        return Ok(PathBuf::from(runtime).join("candela-desktop.sock"));
    }

    Ok(paths
        .config_dir()
        .map_err(InstanceError::Paths)?
        .join("instance.sock"))
}

pub fn acquire(paths: &Paths) -> Result<Acquire, InstanceError> {
    acquire_with_notifier(paths, || {})
}

pub fn acquire_with_notifier(
    paths: &Paths,
    on_show: impl Fn() + Send + 'static,
) -> Result<Acquire, InstanceError> {
    let path = socket_path(paths)?;

    // A live socket answers; anything else is a stale file from a crash and is
    // replaced. Without this, one crash would leave the app unlaunchable.
    if is_live(&path) {
        return Ok(Acquire::Secondary);
    }

    if path.exists() {
        let _ = std::fs::remove_file(&path);
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| InstanceError::Io {
            path: parent.to_path_buf(),
            message: error.to_string(),
        })?;
    }

    let listener = UnixListener::bind(&path).map_err(|error| InstanceError::Io {
        path: path.clone(),
        message: error.to_string(),
    })?;

    let pending_shows = Arc::new(AtomicUsize::new(0));
    spawn_listener(listener, pending_shows.clone(), on_show);

    Ok(Acquire::Primary(Primary {
        path,
        pending_shows,
    }))
}

/// Returns `Ok(false)` when no primary is running.
pub fn request_show(paths: &Paths) -> Result<bool, InstanceError> {
    let path = socket_path(paths)?;
    let mut stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(_) => return Ok(false),
    };

    stream
        .write_all(format!("{SHOW}\n").as_bytes())
        .map_err(|error| InstanceError::Io {
            path: path.clone(),
            message: error.to_string(),
        })?;

    let mut reply = String::new();
    let _ = BufReader::new(&stream).read_line(&mut reply);
    Ok(reply.trim() == ACK)
}

fn is_live(path: &Path) -> bool {
    let Ok(stream) = UnixStream::connect(path) else {
        return false;
    };

    // A bound socket with no listener accepts the connection then closes it, so
    // a successful connect is not enough evidence: ask it something.
    let mut writer = &stream;
    if writer.write_all(b"\n").is_err() {
        return false;
    }

    let mut reply = String::new();
    BufReader::new(&stream).read_line(&mut reply).is_ok() && reply.trim() == ACK
}

fn spawn_listener(
    listener: UnixListener,
    pending: Arc<AtomicUsize>,
    on_show: impl Fn() + Send + 'static,
) {
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let request = {
                let mut line = String::new();
                let _ = BufReader::new(&stream).read_line(&mut line);
                line.trim().to_owned()
            };

            // A liveness probe and a show request get the same answer, so a
            // questioner can always tell a live app from a stale file.
            if request == SHOW {
                pending.fetch_add(1, Ordering::SeqCst);
                on_show();
            }

            let mut writer = &stream;
            let _ = writer.write_all(format!("{ACK}\n").as_bytes());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::paths::Platform;

    fn temp_runtime(name: &str) -> (PathBuf, Paths) {
        let dir = std::env::temp_dir()
            .join("candela-instance-tests")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let paths = Paths::new(
            [
                ("HOME".to_owned(), dir.display().to_string()),
                ("XDG_RUNTIME_DIR".to_owned(), dir.display().to_string()),
            ],
            Platform::Linux,
        );

        (dir, paths)
    }

    #[test]
    fn a_second_acquire_reports_secondary_while_the_first_lives() {
        let (_dir, paths) = temp_runtime("second");
        let primary = match acquire(&paths).unwrap() {
            Acquire::Primary(primary) => primary,
            Acquire::Secondary => panic!("the first acquire must win"),
        };

        match acquire(&paths).unwrap() {
            Acquire::Secondary => {}
            Acquire::Primary(_) => panic!("a second primary was allowed"),
        }

        drop(primary);
    }

    #[test]
    fn dropping_the_primary_frees_the_socket() {
        let (_dir, paths) = temp_runtime("drop");
        let primary = match acquire(&paths).unwrap() {
            Acquire::Primary(primary) => primary,
            Acquire::Secondary => panic!("first acquire"),
        };
        let socket = primary.socket_path().to_path_buf();
        assert!(socket.exists());
        drop(primary);
        assert!(!socket.exists(), "the socket outlived its owner");

        assert!(matches!(acquire(&paths).unwrap(), Acquire::Primary(_)));
    }

    #[test]
    fn a_stale_socket_file_is_replaced() {
        let (dir, paths) = temp_runtime("stale");
        let path = dir.join("candela-desktop.sock");
        // A file with no listener behind it, which is what a crash leaves.
        std::fs::write(&path, "").unwrap();

        assert!(matches!(acquire(&paths).unwrap(), Acquire::Primary(_)));
    }

    #[test]
    fn a_show_request_reaches_the_primary() {
        let (_dir, paths) = temp_runtime("show");
        let primary = match acquire(&paths).unwrap() {
            Acquire::Primary(primary) => primary,
            Acquire::Secondary => panic!("first acquire"),
        };

        assert_eq!(primary.take_show_requests(), 0);
        assert!(request_show(&paths).unwrap());
        // The listener thread answers before returning, so the count is visible.
        for _ in 0..50 {
            if primary.take_show_requests() > 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the show request never arrived");
    }

    #[test]
    fn a_show_request_with_no_primary_says_so_instead_of_failing() {
        let (_dir, paths) = temp_runtime("nobody");
        assert!(!request_show(&paths).unwrap());
    }

    #[test]
    fn an_explicit_socket_wins_over_the_runtime_directory() {
        let (dir, _) = temp_runtime("explicit");
        let paths = Paths::new(
            [
                ("HOME".to_owned(), dir.display().to_string()),
                ("XDG_RUNTIME_DIR".to_owned(), dir.display().to_string()),
                (
                    "CANDELA_INSTANCE_SOCKET".to_owned(),
                    "/tmp/chosen.sock".to_owned(),
                ),
            ],
            Platform::Linux,
        );

        assert_eq!(
            socket_path(&paths).unwrap(),
            PathBuf::from("/tmp/chosen.sock")
        );
    }

    #[test]
    fn the_socket_prefers_the_runtime_directory() {
        let (dir, paths) = temp_runtime("runtime");
        assert_eq!(
            socket_path(&paths).unwrap(),
            dir.join("candela-desktop.sock")
        );
    }

    #[test]
    fn without_a_runtime_directory_it_falls_back_to_the_config_directory() {
        let (dir, _) = temp_runtime("fallback");
        let paths = Paths::new(
            [("HOME".to_owned(), dir.display().to_string())],
            Platform::Linux,
        );

        assert_eq!(
            socket_path(&paths).unwrap(),
            dir.join(".config/candela/instance.sock")
        );
    }

    #[test]
    fn acquire_with_notifier_invokes_callback_on_show() {
        let (_dir, paths) = temp_runtime("notify-show");
        let (tx, rx) = std::sync::mpsc::channel();
        let primary = match acquire_with_notifier(&paths, move || {
            let _ = tx.send(());
        })
        .unwrap()
        {
            Acquire::Primary(primary) => primary,
            Acquire::Secondary => panic!("first acquire"),
        };

        assert!(request_show(&paths).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .expect("show callback was not invoked");
        assert_eq!(primary.take_show_requests(), 1);
    }
}
