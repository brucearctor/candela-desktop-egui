//! Local runtimes this app can start and stop, and the state they report.
//!
//! The registry is a table, not a chain of `match` arms scattered across the UI:
//! adding a runtime is one row, and every row answers the same five questions
//! (binary, arguments, port, health URL, whether it can start at all).

use std::collections::VecDeque;

use jiff::Timestamp;

/// How many log lines one process keeps.
pub const MAX_LOG_LINES: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProcessState {
    #[default]
    Detecting,
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
    NotInstalled,
}

impl ProcessState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Detecting => "DETECTING",
            Self::Stopped => "STOPPED",
            Self::Starting => "STARTING",
            Self::Running => "RUNNING",
            Self::Stopping => "STOPPING",
            Self::Error => "ERROR",
            Self::NotInstalled => "MISSING",
        }
    }

    /// Whether the row should offer Start, Stop, or neither.
    pub fn is_transitioning(self) -> bool {
        matches!(self, Self::Detecting | Self::Starting | Self::Stopping)
    }
}

/// The runtimes the card can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuntimeKind {
    Ollama,
    Vllm,
    LmStudio,
    /// The `candela` proxy itself.
    Proxy,
}

impl RuntimeKind {
    pub const ALL: [Self; 4] = [Self::Ollama, Self::Vllm, Self::LmStudio, Self::Proxy];

    /// The name used in config, on the wire, and as the map key.
    pub fn id(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::Vllm => "vllm",
            Self::LmStudio => "lmstudio",
            Self::Proxy => "proxy",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::Vllm => "vLLM",
            Self::LmStudio => "LM Studio",
            Self::Proxy => "Candela Proxy",
        }
    }

    /// A short glyph, matching the Flutter card. Emoji are deliberate: they need
    /// no icon asset and read the same at 16 px.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Ollama => "🦙",
            Self::Vllm => "V",
            Self::LmStudio => "L",
            Self::Proxy => "🕯️",
        }
    }

    /// The executable to run, or `None` for runtimes this app cannot start.
    ///
    /// LM Studio is a GUI application with its own server toggle: shelling out
    /// from here would spawn nothing and report a failure the user cannot act on.
    pub fn binary(self) -> Option<&'static str> {
        match self {
            Self::Ollama => Some("ollama"),
            Self::Vllm => Some("vllm"),
            Self::Proxy => Some("candela"),
            Self::LmStudio => None,
        }
    }

    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::Ollama => &["serve"],
            Self::Vllm => &["serve"],
            Self::Proxy => &["run"],
            Self::LmStudio => &[],
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Ollama => 11434,
            Self::Vllm => 8000,
            Self::LmStudio => 1234,
            Self::Proxy => 8181,
        }
    }

    /// Where a healthy instance answers.
    pub fn health_url(self, port: u16) -> String {
        match self {
            Self::Ollama => format!("http://localhost:{port}/api/tags"),
            Self::Vllm => format!("http://localhost:{port}/health"),
            Self::LmStudio => format!("http://localhost:{port}/v1/models"),
            // Deliberately not `/v1/models`: the endpoint that decides whether
            // this app works is the one the dashboard reads. A proxy serving
            // models but not traces would otherwise report RUNNING while every
            // page shows an error.
            Self::Proxy => format!("http://localhost:{port}/_local/api/traces?limit=1"),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ManagedProcess {
    pub kind: RuntimeKind,
    pub state: ProcessState,
    pub pid: Option<u32>,
    pub port: u16,
    pub started_at: Option<Timestamp>,
    pub error: Option<String>,
    pub log: VecDeque<String>,
}

impl ManagedProcess {
    pub fn new(kind: RuntimeKind, port: u16) -> Self {
        Self {
            kind,
            state: ProcessState::Detecting,
            pid: None,
            port,
            started_at: None,
            error: None,
            log: VecDeque::new(),
        }
    }

    /// Appends a line, dropping the oldest past [`MAX_LOG_LINES`].
    pub fn push_log(&mut self, line: impl Into<String>) {
        if self.log.len() == MAX_LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line.into());
    }

    /// How many lines were dropped, so a reader knows the log is a window.
    pub fn is_truncated(&self) -> bool {
        self.log.len() == MAX_LOG_LINES
    }

    pub fn uptime_secs(&self, now: Timestamp) -> Option<i64> {
        self.started_at
            .map(|started| now.duration_since(started).as_secs().max(0))
    }

    /// `3h 12m`, `4m`, `9s`, or empty when not running.
    pub fn uptime_label(&self, now: Timestamp) -> String {
        let Some(secs) = self.uptime_secs(now) else {
            return String::new();
        };

        if secs >= 3_600 {
            format!("{}h {}m", secs / 3_600, (secs % 3_600) / 60)
        } else if secs >= 60 {
            format!("{}m", secs / 60)
        } else {
            format!("{secs}s")
        }
    }

    pub fn can_start(&self) -> bool {
        self.kind.binary().is_some()
            && matches!(
                self.state,
                ProcessState::Stopped | ProcessState::Error | ProcessState::NotInstalled
            )
    }

    pub fn can_stop(&self) -> bool {
        matches!(self.state, ProcessState::Running | ProcessState::Starting)
    }
}

/// The processes the card shows, built from the configured providers plus the
/// proxy.
///
/// Only runtimes the config names are listed: a reader who never enabled vLLM
/// does not need a row telling them vLLM is missing.
pub fn for_config(
    providers: &[String],
    proxy_port: u16,
    lm_studio_port: u16,
) -> Vec<ManagedProcess> {
    let mut out = Vec::new();

    for kind in RuntimeKind::ALL {
        let wanted = match kind {
            RuntimeKind::Proxy => true,
            RuntimeKind::LmStudio => providers.iter().any(|name| name == kind.id()),
            other => providers.iter().any(|name| name == other.id()),
        };
        if !wanted {
            continue;
        }

        let port = match kind {
            RuntimeKind::Proxy => proxy_port,
            RuntimeKind::LmStudio => lm_studio_port,
            other => other.default_port(),
        };

        out.push(ManagedProcess::new(kind, port));
    }

    out
}

/// Whether launch should start the proxy without being asked.
///
/// The Flutter app did this when `auto_start_proxy` was true, the proxy was
/// installed, and it was not already running. A proxy someone else started is
/// reported running, so this never starts a second one.
pub fn should_auto_start_proxy(configured: bool, state: ProcessState, installed: bool) -> bool {
    configured && installed && state == ProcessState::Stopped
}

/// The runtimes Start All should start: every stopped one.
///
/// Mirrors the Flutter tray. A stopped row is by definition installed, because
/// detection turns an absent binary into `NotInstalled`, so there is no separate
/// install probe here.
pub fn start_all_targets(rows: &[&ManagedProcess]) -> Vec<RuntimeKind> {
    rows.iter()
        .filter(|process| process.state == ProcessState::Stopped)
        .map(|process| process.kind)
        .collect()
}

/// The runtimes Stop All should stop: running, starting, or errored.
///
/// Errored rows are included because the process may well be alive with a failed
/// health probe, and the Flutter tray stopped them for the same reason. Whether
/// this app may actually kill one is a separate rule: it only stops processes it
/// spawned.
pub fn stop_all_targets(rows: &[&ManagedProcess]) -> Vec<RuntimeKind> {
    rows.iter()
        .filter(|process| {
            matches!(
                process.state,
                ProcessState::Running | ProcessState::Starting | ProcessState::Error
            )
        })
        .map(|process| process.kind)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn every_runtime_answers_the_same_questions() {
        for kind in RuntimeKind::ALL {
            assert!(!kind.id().is_empty());
            assert!(!kind.display_name().is_empty());
            assert!(!kind.glyph().is_empty());
            assert!(kind.default_port() > 0);
            assert!(kind.health_url(1234).contains("1234"));
            assert_eq!(RuntimeKind::from_id(kind.id()), Some(kind));
        }
    }

    #[test]
    fn only_startable_runtimes_name_a_binary() {
        assert_eq!(RuntimeKind::Ollama.binary(), Some("ollama"));
        assert_eq!(RuntimeKind::Proxy.binary(), Some("candela"));
        assert_eq!(
            RuntimeKind::LmStudio.binary(),
            None,
            "LM Studio is a GUI app: there is nothing to spawn"
        );
    }

    #[test]
    fn the_proxy_health_url_matches_the_port() {
        assert_eq!(
            RuntimeKind::Proxy.health_url(9000),
            "http://localhost:9000/_local/api/traces?limit=1"
        );
        assert_eq!(
            RuntimeKind::Ollama.health_url(11434),
            "http://localhost:11434/api/tags"
        );
    }

    #[test]
    fn the_log_keeps_the_newest_lines_and_reports_truncation() {
        let mut process = ManagedProcess::new(RuntimeKind::Ollama, 11434);
        assert!(!process.is_truncated());

        for index in 0..MAX_LOG_LINES + 10 {
            process.push_log(format!("line {index}"));
        }

        assert_eq!(process.log.len(), MAX_LOG_LINES);
        assert!(process.is_truncated());
        assert_eq!(process.log.front().unwrap(), "line 10");
        assert_eq!(
            process.log.back().unwrap(),
            &format!("line {}", MAX_LOG_LINES + 9)
        );
    }

    #[test]
    fn uptime_reads_in_the_largest_useful_unit() {
        let mut process = ManagedProcess::new(RuntimeKind::Ollama, 11434);
        let now = at("2026-11-25T12:00:00Z");
        assert_eq!(process.uptime_label(now), "");

        process.started_at = Some(at("2026-11-25T11:59:51Z"));
        assert_eq!(process.uptime_label(now), "9s");

        process.started_at = Some(at("2026-11-25T11:56:00Z"));
        assert_eq!(process.uptime_label(now), "4m");

        process.started_at = Some(at("2026-11-25T08:48:00Z"));
        assert_eq!(process.uptime_label(now), "3h 12m");
    }

    #[test]
    fn a_future_start_time_does_not_produce_negative_uptime() {
        let mut process = ManagedProcess::new(RuntimeKind::Ollama, 11434);
        process.started_at = Some(at("2026-11-25T13:00:00Z"));
        assert_eq!(process.uptime_secs(at("2026-11-25T12:00:00Z")), Some(0));
    }

    #[test]
    fn start_and_stop_are_offered_only_when_they_can_act() {
        let mut process = ManagedProcess::new(RuntimeKind::Ollama, 11434);
        process.state = ProcessState::Stopped;
        assert!(process.can_start());
        assert!(!process.can_stop());

        process.state = ProcessState::Running;
        assert!(!process.can_start());
        assert!(process.can_stop());

        process.state = ProcessState::Starting;
        assert!(!process.can_start(), "already starting");
        assert!(process.can_stop());

        process.state = ProcessState::NotInstalled;
        assert!(process.can_start(), "installed later, so still offer it");

        let mut lmstudio = ManagedProcess::new(RuntimeKind::LmStudio, 1234);
        lmstudio.state = ProcessState::Stopped;
        assert!(!lmstudio.can_start(), "nothing to spawn");
    }

    #[test]
    fn only_configured_runtimes_get_a_row() {
        let rows = for_config(&["ollama".to_owned()], 8181, 1234);
        let kinds: Vec<RuntimeKind> = rows.iter().map(|row| row.kind).collect();

        assert_eq!(kinds, [RuntimeKind::Ollama, RuntimeKind::Proxy]);
        assert_eq!(rows[0].port, 11434);
        assert_eq!(rows[1].port, 8181);
    }

    #[test]
    fn the_lm_studio_port_comes_from_config_not_the_registry() {
        let rows = for_config(&["lmstudio".to_owned()], 8181, 4321);
        let lmstudio = rows
            .iter()
            .find(|row| row.kind == RuntimeKind::LmStudio)
            .unwrap();
        assert_eq!(lmstudio.port, 4321);
    }

    #[test]
    fn the_proxy_starts_itself_only_when_configured_installed_and_stopped() {
        assert!(should_auto_start_proxy(true, ProcessState::Stopped, true));
        assert!(!should_auto_start_proxy(false, ProcessState::Stopped, true));
        assert!(!should_auto_start_proxy(
            true,
            ProcessState::NotInstalled,
            false
        ));
        assert!(!should_auto_start_proxy(true, ProcessState::Running, true));
    }

    #[test]
    fn start_all_takes_only_stopped_rows() {
        let mut rows = for_config(&["ollama".to_owned()], 8181, 1234);
        rows[0].state = ProcessState::Stopped;
        rows[1].state = ProcessState::Running;
        let refs: Vec<&ManagedProcess> = rows.iter().collect();

        assert_eq!(start_all_targets(&refs), [RuntimeKind::Ollama]);
    }

    #[test]
    fn stop_all_takes_running_starting_and_errored_rows() {
        let mut rows = for_config(&["ollama".to_owned()], 8181, 1234);
        rows[0].state = ProcessState::Error;
        rows[1].state = ProcessState::Running;
        let refs: Vec<&ManagedProcess> = rows.iter().collect();

        assert_eq!(
            stop_all_targets(&refs),
            [RuntimeKind::Ollama, RuntimeKind::Proxy]
        );

        rows[0].state = ProcessState::Stopped;
        rows[1].state = ProcessState::Detecting;
        let refs: Vec<&ManagedProcess> = rows.iter().collect();
        assert!(stop_all_targets(&refs).is_empty());
    }

    #[test]
    fn the_proxy_is_always_listed() {
        let rows = for_config(&[], 8181, 1234);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, RuntimeKind::Proxy);
    }
}
