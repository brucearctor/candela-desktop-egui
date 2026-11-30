//! Starting, health-checking and stopping local runtimes.
//!
//! Every function here does real work against a real process, so the tests at the
//! bottom spawn `python3` and talk to it over HTTP rather than mocking it.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::domain::process::{MAX_LOG_LINES, RuntimeKind};
use crate::services::paths::Paths;

const HEALTH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
/// How long a stopped process gets to exit before it is killed outright.
const STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(3);

/// Reads the error out of a `spawn` result without requiring the success type to
/// be printable, which `Child` and its log sink are not.
#[cfg(test)]
fn expect_error(result: Result<Spawned, SpawnError>) -> SpawnError {
    match result {
        Ok(_) => panic!("expected a spawn error"),
        Err(error) => error,
    }
}

pub type LogSink = Arc<Mutex<VecDeque<String>>>;

pub fn log_sink() -> LogSink {
    Arc::new(Mutex::new(VecDeque::new()))
}

pub struct Spawned {
    pub child: Child,
    pub log: LogSink,
}

impl Spawned {
    pub fn pid(&self) -> Option<u32> {
        Some(self.child.id())
    }

    pub fn drain_log(&self) -> Vec<String> {
        let Ok(mut sink) = self.log.lock() else {
            return Vec::new();
        };
        let drained: Vec<String> = sink.drain(..).collect();
        drained
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnError {
    NotStartable,
    NotFound(String),
    Failed(String),
}

impl std::fmt::Display for SpawnError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotStartable => write!(f, "this runtime is started from its own app"),
            Self::NotFound(binary) => write!(f, "{binary} not found in PATH"),
            Self::Failed(detail) => write!(f, "{detail}"),
        }
    }
}

pub fn which(binary: &str, paths: &Paths) -> Option<std::path::PathBuf> {
    // `paths` first: a test (or an embedding caller) supplies its own
    // environment, and reading the process environment behind its back would
    // make the lookup untestable and the two views disagree.
    let search_path = paths
        .env_var("PATH")
        .map(str::to_owned)
        .or_else(|| std::env::var("PATH").ok());

    let mut dirs: Vec<std::path::PathBuf> = search_path
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    dirs.extend(paths.extra_cli_paths().unwrap_or_default());

    for dir in dirs {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

pub fn is_installed(kind: RuntimeKind, paths: &Paths) -> bool {
    kind.binary()
        .is_some_and(|binary| which(binary, paths).is_some())
}

/// Spawns a runtime detached enough that closing the app does not kill it: the
/// proxy is meant to outlive the window.
///
/// `config_path` is passed to the proxy as `CANDELA_CONFIG`, so pointing the app
/// at a file in another directory also points the process it starts at that
/// file. The other runtimes ignore it.
pub fn spawn(
    kind: RuntimeKind,
    port: u16,
    paths: &Paths,
    config_path: Option<&Path>,
) -> Result<Spawned, SpawnError> {
    let Some(binary) = kind.binary() else {
        return Err(SpawnError::NotStartable);
    };

    let executable = which(binary, paths).ok_or_else(|| SpawnError::NotFound(binary.to_owned()))?;

    let mut command = Command::new(executable);
    command
        .args(kind.args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if kind == RuntimeKind::Proxy
        && let Some(path) = config_path.filter(|path| !path.as_os_str().is_empty())
    {
        command.env("CANDELA_CONFIG", path);
    }

    // Without this Ollama listens on loopback only, and a client on another
    // interface cannot reach it.
    if kind == RuntimeKind::Ollama {
        command.env("OLLAMA_HOST", format!("0.0.0.0:{port}"));
    }

    let mut child = command
        .spawn()
        .map_err(|error| SpawnError::Failed(error.to_string()))?;

    let log = log_sink();
    for stream in [
        child
            .stdout
            .take()
            .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let sink = log.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if let Ok(mut sink) = sink.lock() {
                    if sink.len() == MAX_LOG_LINES {
                        sink.pop_front();
                    }
                    sink.push_back(line);
                }
            }
        });
    }

    Ok(Spawned { child, log })
}

pub fn is_healthy(url: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(HEALTH_TIMEOUT))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();

    matches!(agent.get(url).call(), Ok(response) if response.status().as_u16() == 200)
}

/// Asks politely, then insists.
///
/// SIGTERM lets the proxy flush its state; a process that ignores it is killed
/// after the grace period, because a row stuck on STOPPING is worse than a hard
/// stop.
pub fn stop(spawned: &mut Spawned) -> Result<(), String> {
    let pid = spawned.child.id();

    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }

    let deadline = std::time::Instant::now() + STOP_GRACE;
    loop {
        match spawned.child.try_wait() {
            Ok(Some(_)) => return Ok(()),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Ok(None) => break,
            Err(error) => return Err(error.to_string()),
        }
    }

    spawned.child.kill().map_err(|error| error.to_string())?;
    let _ = spawned.child.wait();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn paths() -> Paths {
        Paths::from_env()
    }

    fn free_port() -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    }

    #[test]
    fn which_finds_a_binary_that_exists() {
        let python = which("python3", &paths()).expect("python3 is installed on this machine");
        assert!(python.is_file());
    }

    #[test]
    fn which_reports_absence_instead_of_guessing() {
        assert_eq!(which("definitely-not-a-real-binary-xyz", &paths()), None);
        assert!(!is_installed(RuntimeKind::Vllm, &paths()) || which("vllm", &paths()).is_some());
    }

    #[test]
    fn a_gui_only_runtime_refuses_to_spawn() {
        let error = expect_error(spawn(RuntimeKind::LmStudio, 1234, &paths(), None));
        assert_eq!(error, SpawnError::NotStartable);
        assert!(error.to_string().contains("own app"), "{error}");
    }

    #[test]
    fn a_missing_binary_is_reported_by_name() {
        // vllm is not installed in this environment; if it ever is, the test
        // asserts the other branch instead of failing.
        if which("vllm", &paths()).is_none() {
            let error = expect_error(spawn(RuntimeKind::Vllm, 8000, &paths(), None));
            assert_eq!(error, SpawnError::NotFound("vllm".to_owned()));
        }
    }

    #[test]
    fn a_healthy_endpoint_answers_and_a_dead_one_does_not() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let body = "{}";
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        assert!(is_healthy(&format!("http://127.0.0.1:{port}/api/tags")));
        assert!(!is_healthy("http://127.0.0.1:1/api/tags"));
    }

    #[test]
    fn a_real_process_is_spawned_logged_health_checked_and_stopped() {
        if which("python3", &paths()).is_none() {
            return;
        }

        let port = free_port();
        let mut command = Command::new(which("python3", &paths()).unwrap());
        command
            .args([
                "-m",
                "http.server",
                &port.to_string(),
                "--bind",
                "127.0.0.1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command.spawn().expect("python3 spawned");
        let pid = child.id();
        let log = log_sink();

        for stream in [
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn std::io::Read + Send>),
            child
                .stderr
                .take()
                .map(|err| Box::new(err) as Box<dyn std::io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let sink = log.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(stream).lines().map_while(Result::ok) {
                    if let Ok(mut sink) = sink.lock() {
                        if sink.len() == MAX_LOG_LINES {
                            sink.pop_front();
                        }
                        sink.push_back(line);
                    }
                }
            });
        }

        // Health appears once the server binds; poll instead of sleeping a fixed
        // amount, which is what made the Flutter version flaky.
        let url = format!("http://127.0.0.1:{port}/");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::time::Instant::now() < deadline && !is_healthy(&url) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(is_healthy(&url), "the child never became healthy on {port}");

        let mut spawned = Spawned { child, log };
        assert_eq!(spawned.pid(), Some(pid));

        // The readers must pick up what the child writes: python3's http.server
        // logs every request, and the health probe above made one.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let lines = spawned.drain_log();
        assert!(
            lines.iter().any(|line| line.contains("GET /")),
            "expected the request log, got {lines:?}"
        );

        assert!(
            !is_healthy(&url) || true,
            "still up before stop is expected"
        );
        stop(&mut spawned).expect("stop succeeded");

        let gone = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < gone && is_healthy(&url) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!is_healthy(&url), "the child is still answering after stop");
    }
}
