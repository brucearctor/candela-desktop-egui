//! The tray menu, as data.
//!
//! Two platforms draw this menu with entirely different APIs (StatusNotifierItem
//! over D-Bus on Linux, `NSStatusItem` on macOS). Keeping the entries pure means
//! the labels, the disabled status rows and the Start All / Stop All rules are
//! asserted once, instead of being re-derived per platform and drifting apart.
//!
//! The rules and the strings mirror the Flutter tray exactly, including the
//! glyphs and the `:` before a running port.

use crate::domain::process::{ManagedProcess, ProcessState};

/// What a menu item asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    StartAll,
    StopAll,
    Update,
    Quit,
}

impl TrayAction {
    /// The stable id both platforms use as the menu item's key.
    pub fn id(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::StartAll => "start_all",
            Self::StopAll => "stop_all",
            Self::Update => "update",
            Self::Quit => "quit",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "show" => Some(Self::Show),
            "start_all" => Some(Self::StartAll),
            "stop_all" => Some(Self::StopAll),
            "update" => Some(Self::Update),
            "quit" => Some(Self::Quit),
            _ => None,
        }
    }
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayEntry {
    /// A runtime's state. Disabled: it reports, it does not act.
    Status(String),
    Separator,
    Action {
        action: TrayAction,
        label: String,
    },
}

impl TrayEntry {
    pub fn label(&self) -> &str {
        match self {
            Self::Status(label) => label,
            Self::Separator => "",
            Self::Action { label, .. } => label,
        }
    }
}

/// The state half of a runtime row: `● Running :11434`, `✖ Error`, and so on.
pub fn state_label(process: &ManagedProcess) -> String {
    match process.state {
        ProcessState::Running => format!("● Running :{}", process.port),
        ProcessState::Starting => "◐ Starting...".to_owned(),
        ProcessState::Stopping => "◐ Stopping...".to_owned(),
        ProcessState::Detecting => "◐ Detecting...".to_owned(),
        ProcessState::Error => "✖ Error".to_owned(),
        ProcessState::NotInstalled => "○ Not installed".to_owned(),
        ProcessState::Stopped => "○ Stopped".to_owned(),
    }
}

/// `🦙  Ollama   ● Running :11434`, matching the Flutter tray's spacing.
pub fn status_line(process: &ManagedProcess) -> String {
    format!(
        "{}  {}   {}",
        process.kind.glyph(),
        process.kind.display_name(),
        state_label(process)
    )
}

/// The whole menu, top to bottom.
///
/// The separators are where the Flutter tray put them, which is why some are
/// unconditional: the process list is never empty in practice, because the proxy
/// always has a row. Without an update the two separators around the update slot
/// collapse into a double divider, exactly as the Dart tray drew it.
///
/// Start All appears when something is stopped and Stop All when something is
/// running, which is the Flutter rule; both can appear at once when the runtimes
/// disagree, and then the reader picks. `update` is the advertised version when
/// one is newer than this build.
pub fn menu(rows: &[&ManagedProcess], update: Option<&str>) -> Vec<TrayEntry> {
    let mut entries: Vec<TrayEntry> = rows
        .iter()
        .map(|process| TrayEntry::Status(status_line(process)))
        .collect();

    entries.push(TrayEntry::Separator);

    let has_stopped = rows.iter().any(|p| p.state == ProcessState::Stopped);
    let has_running = rows.iter().any(|p| p.state == ProcessState::Running);

    if has_stopped {
        entries.push(TrayEntry::Action {
            action: TrayAction::StartAll,
            label: "▶  Start All".to_owned(),
        });
    }
    if has_running {
        entries.push(TrayEntry::Action {
            action: TrayAction::StopAll,
            label: "■  Stop All".to_owned(),
        });
    }

    entries.push(TrayEntry::Separator);

    if let Some(version) = update {
        entries.push(TrayEntry::Action {
            action: TrayAction::Update,
            label: format!("↑  Update Available ({version})"),
        });
    }

    entries.push(TrayEntry::Separator);
    entries.push(TrayEntry::Action {
        action: TrayAction::Show,
        label: "Show Window".to_owned(),
    });
    entries.push(TrayEntry::Separator);
    entries.push(TrayEntry::Action {
        action: TrayAction::Quit,
        label: "Quit Candela".to_owned(),
    });

    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::process::RuntimeKind;

    fn process(kind: RuntimeKind, state: ProcessState) -> ManagedProcess {
        let mut process = ManagedProcess::new(kind, kind.default_port());
        process.state = state;
        process
    }

    #[test]
    fn every_state_reads_the_way_the_flutter_tray_wrote_it() {
        let cases = [
            (ProcessState::Running, "● Running :11434"),
            (ProcessState::Starting, "◐ Starting..."),
            (ProcessState::Stopping, "◐ Stopping..."),
            (ProcessState::Detecting, "◐ Detecting..."),
            (ProcessState::Error, "✖ Error"),
            (ProcessState::NotInstalled, "○ Not installed"),
            (ProcessState::Stopped, "○ Stopped"),
        ];

        for (state, expected) in cases {
            assert_eq!(
                state_label(&process(RuntimeKind::Ollama, state)),
                expected,
                "{state:?}"
            );
        }
    }

    #[test]
    fn a_row_names_the_runtime_and_its_port() {
        let running = process(RuntimeKind::Ollama, ProcessState::Running);
        assert_eq!(status_line(&running), "🦙  Ollama   ● Running :11434");

        let proxy = process(RuntimeKind::Proxy, ProcessState::Stopped);
        assert!(status_line(&proxy).contains("Candela Proxy"));
    }

    #[test]
    fn the_menu_ends_with_show_and_quit_and_starts_with_the_rows() {
        let rows = [
            process(RuntimeKind::Ollama, ProcessState::Running),
            process(RuntimeKind::Proxy, ProcessState::Running),
        ];
        let refs: Vec<&ManagedProcess> = rows.iter().collect();
        let entries = menu(&refs, None);

        assert!(matches!(entries.first(), Some(TrayEntry::Status(_))));
        assert_eq!(entries.last().unwrap().label(), "Quit Candela");

        let labels: Vec<&str> = entries.iter().map(TrayEntry::label).collect();
        assert_eq!(
            labels,
            [
                "🦙  Ollama   ● Running :11434",
                "🕯️  Candela Proxy   ● Running :8181",
                "",
                "■  Stop All",
                "",
                "",
                "Show Window",
                "",
                "Quit Candela",
            ]
        );
    }

    #[test]
    fn start_all_appears_only_when_something_is_stopped() {
        let running = [process(RuntimeKind::Ollama, ProcessState::Running)];
        let stopped = [process(RuntimeKind::Ollama, ProcessState::Stopped)];
        let mixed = [
            process(RuntimeKind::Ollama, ProcessState::Running),
            process(RuntimeKind::Vllm, ProcessState::Stopped),
        ];

        let has = |rows: &[ManagedProcess], action: TrayAction| {
            let refs: Vec<&ManagedProcess> = rows.iter().collect();
            menu(&refs, None)
                .iter()
                .any(|entry| matches!(entry, TrayEntry::Action { action: a, .. } if *a == action))
        };

        assert!(!has(&running, TrayAction::StartAll));
        assert!(has(&running, TrayAction::StopAll));
        assert!(has(&stopped, TrayAction::StartAll));
        assert!(!has(&stopped, TrayAction::StopAll));
        assert!(has(&mixed, TrayAction::StartAll));
        assert!(has(&mixed, TrayAction::StopAll));
    }

    #[test]
    fn a_menu_with_no_rows_is_still_usable() {
        let entries = menu(&[], None);
        assert_eq!(
            entries.iter().map(TrayEntry::label).collect::<Vec<&str>>(),
            ["", "", "", "Show Window", "", "Quit Candela"]
        );
    }

    #[test]
    fn action_ids_round_trip() {
        for action in [
            TrayAction::Show,
            TrayAction::StartAll,
            TrayAction::StopAll,
            TrayAction::Update,
            TrayAction::Quit,
        ] {
            assert_eq!(TrayAction::from_id(action.id()), Some(action));
        }

        assert_eq!(TrayAction::from_id("unknown"), None);
    }
}
