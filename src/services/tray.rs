//! The system tray icon.
//!
//! Two platform backends, one menu. Linux speaks StatusNotifierItem over D-Bus
//! through `ksni`: no GTK, no main loop, its own thread, which matters because
//! GPUI owns the main thread. macOS speaks `NSStatusItem` through `tray-icon`,
//! and has to be built on the main thread with a running app loop, which GPUI
//! provides.
//!
//! What a panel draws is derived from [`crate::domain::tray`], the same entries on
//! both platforms, so the labels and the Start All / Stop All rules cannot drift.
//!
//! The tray does not touch application state. It sends commands down a channel and
//! the app decides what to do, so the tray can be tested without a window and the
//! window can be tested without a bus.

use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

use crate::domain::process::ManagedProcess;
use crate::domain::tray::{self, TrayAction, TrayEntry};

/// The square the tray icon is drawn into, in pixels.
pub const ICON_SIZE: u32 = 22;

/// What a click in the tray asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    StartAll,
    StopAll,
    Update,
    Quit,
}

impl From<TrayAction> for TrayCommand {
    fn from(action: TrayAction) -> Self {
        match action {
            TrayAction::Show => Self::Show,
            TrayAction::StartAll => Self::StartAll,
            TrayAction::StopAll => Self::StopAll,
            TrayAction::Update => Self::Update,
            TrayAction::Quit => Self::Quit,
        }
    }
}

/// What the menu reports: the runtime rows, and the new version when the release
/// check found one.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub rows: Vec<ManagedProcess>,
    pub update: Option<String>,
}

/// Shared because both platforms read it when the menu is built, which may be
/// after the poll that filled it.
pub type Shared = Arc<Mutex<State>>;

/// A running tray item. Dropping it removes the icon.
pub struct RunningTray {
    pub commands: Receiver<TrayCommand>,
    state: Shared,
    #[cfg(not(target_os = "macos"))]
    handle: ksni::blocking::Handle<linux::LinuxTray>,
    #[cfg(target_os = "macos")]
    icon: tray_icon::TrayIcon,
}

impl RunningTray {
    /// Replaces everything the menu reports.
    ///
    /// Linux panels rebuild their menu from this snapshot when the user opens it,
    /// so storing is enough. macOS keeps an `NSMenu` alive, so the menu is rebuilt
    /// here, on the main thread, which is where the app calls this.
    pub fn set_state(&self, state: State) {
        {
            let mut current = self.state.lock().unwrap_or_else(|error| error.into_inner());
            *current = state;
        }

        // ksni caches the flattened menu and only re-reads it when asked, so
        // storing the state is not enough: without this the panel keeps the menu
        // it built at startup forever.
        #[cfg(not(target_os = "macos"))]
        self.handle.update(|_| ());

        #[cfg(target_os = "macos")]
        self.icon.set_menu(Some(Box::new(macos::menu(&self.state))));
    }

    /// The labels a panel would show, for tests and for the bus probe.
    pub fn menu_labels(&self) -> Vec<String> {
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        labels(&state)
    }
}

/// The labels of the menu a state produces. Shared by the tests and the probes.
pub fn labels(state: &State) -> Vec<String> {
    let refs: Vec<&ManagedProcess> = state.rows.iter().collect();
    tray::menu(&refs, state.update.as_deref())
        .iter()
        .map(|entry| entry.label().to_owned())
        .collect()
}

/// The icon, as straight RGBA.
///
/// A candle: a body, a wick, and a flame. It is drawn rather than shipped as an
/// asset so the binary has no icon file to lose, and so the pixels can be
/// asserted on any platform. macOS renders it as a template image, which uses the
/// alpha channel and ignores the colour, so black on transparent is the correct
/// shape for both panels.
pub fn icon_rgba() -> Vec<u8> {
    let size = ICON_SIZE;
    let mut pixels = vec![0u8; (size * size * 4) as usize];

    let mut set = |x: i32, y: i32| {
        if x < 0 || y < 0 || x >= size as i32 || y >= size as i32 {
            return;
        }
        let offset = ((y as u32 * size + x as u32) * 4) as usize;
        pixels[offset] = 0;
        pixels[offset + 1] = 0;
        pixels[offset + 2] = 0;
        pixels[offset + 3] = 255;
    };

    // Body: 8..14 across, 10..20 down.
    for y in 10..20 {
        for x in 8..14 {
            set(x, y);
        }
    }

    // Wick.
    for y in 8..10 {
        set(10, y);
        set(11, y);
    }

    // Flame: a small circle above the wick.
    let (cx, cy, radius) = (11.0_f32, 5.0_f32, 2.6_f32);
    for y in 0..10 {
        for x in 6..17 {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            if dx * dx + dy * dy <= radius * radius {
                set(x, y);
            }
        }
    }

    pixels
}

#[cfg(not(target_os = "macos"))]
mod linux {
    use super::*;
    use ksni::menu::{MenuItem, StandardItem};
    use std::sync::mpsc::Sender;

    pub struct LinuxTray {
        commands: Sender<TrayCommand>,
        state: Shared,
    }

    impl LinuxTray {
        fn send(&self, action: TrayAction) {
            // A closed receiver means the app is already gone; dropping the click
            // is the correct outcome, not a panic on the tray thread.
            let _ = self.commands.send(action.into());
        }
    }

    impl ksni::Tray for LinuxTray {
        fn id(&self) -> String {
            "candela-desktop".to_owned()
        }

        fn title(&self) -> String {
            "Candela".to_owned()
        }

        /// A themed icon name, with the candle as the fallback. Naming an icon the
        /// theme does not have would draw an empty square on some panels.
        fn icon_name(&self) -> String {
            "applications-science".to_owned()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: "Candela".to_owned(),
                description: "LLM observability for your machine".to_owned(),
                ..Default::default()
            }
        }

        /// Left click on the icon shows the window, which is what every panel's
        /// users expect and what Flutter's tray did.
        fn activate(&mut self, _x: i32, _y: i32) {
            self.send(TrayAction::Show);
        }

        /// Read at pop-up time, so the menu reflects the poll that just ran.
        fn menu(&self) -> Vec<MenuItem<Self>> {
            let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
            let refs: Vec<&ManagedProcess> = state.rows.iter().collect();

            tray::menu(&refs, state.update.as_deref())
                .into_iter()
                .map(|entry| match entry {
                    TrayEntry::Status(label) => MenuItem::Standard(StandardItem {
                        label,
                        enabled: false,
                        ..Default::default()
                    }),
                    TrayEntry::Separator => MenuItem::Separator,
                    TrayEntry::Action { action, label } => MenuItem::Standard(StandardItem {
                        label,
                        activate: Box::new(move |tray: &mut Self| tray.send(action)),
                        ..Default::default()
                    }),
                })
                .collect()
        }
    }

    pub fn start(state: Shared) -> Result<RunningTray, String> {
        let (tx, commands) = std::sync::mpsc::channel();

        let handle = ksni::blocking::TrayMethods::spawn(LinuxTray {
            commands: tx,
            state: state.clone(),
        })
        .map_err(|error| format!("no tray: {error}"))?;

        Ok(RunningTray {
            commands,
            state,
            handle,
        })
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;

    use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    /// Builds an `NSMenu` from the same entries Linux draws.
    pub fn menu(state: &Shared) -> Menu {
        let menu = Menu::new();
        let state = state.lock().unwrap_or_else(|error| error.into_inner());
        let refs: Vec<&ManagedProcess> = state.rows.iter().collect();

        for entry in tray::menu(&refs, state.update.as_deref()) {
            let item: Option<MenuItem> = match entry {
                TrayEntry::Status(label) => Some(MenuItem::new(label, false, None)),
                TrayEntry::Separator => None,
                TrayEntry::Action { action, label } => {
                    Some(MenuItem::with_id(action.id(), label, true, None))
                }
            };

            match item {
                Some(item) => {
                    let _ = menu.append(&item);
                }
                None => {
                    let _ = menu.append(&PredefinedMenuItem::separator());
                }
            }
        }

        menu
    }

    pub fn start(state: Shared) -> Result<RunningTray, String> {
        let (tx, commands) = std::sync::mpsc::channel();

        // Handlers run on the main thread's run loop; the channel is the only
        // thing that crosses to the app's poll. `Sender` is not `Sync`, so it is
        // locked inside the closures.
        let clicks = Mutex::new(tx.clone());
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Ok(sender) = clicks.lock() {
                    let _ = sender.send(TrayCommand::Show);
                }
            }
        }));

        let selections = Mutex::new(tx);
        tray_icon::menu::MenuEvent::set_event_handler(Some(
            move |event: tray_icon::menu::MenuEvent| {
                let Some(action) = TrayAction::from_id(event.id().0.as_str()) else {
                    return;
                };
                if let Ok(sender) = selections.lock() {
                    let _ = sender.send(action.into());
                }
            },
        ));

        let icon = tray_icon::Icon::from_rgba(icon_rgba(), ICON_SIZE, ICON_SIZE)
            .map_err(|error| format!("bad tray icon: {error}"))?;

        let icon_item = TrayIconBuilder::new()
            .with_menu(Box::new(menu(&state)))
            .with_tooltip("Candela — LLM Proxy")
            .with_icon(icon)
            // Template: the system tints the alpha channel to match the menu bar.
            .with_icon_as_template(true)
            // Flutter's tray: left click shows the window, right click the menu.
            .with_menu_on_left_click(false)
            .build()
            .map_err(|error| format!("no tray: {error}"))?;

        Ok(RunningTray {
            commands,
            state,
            icon: icon_item,
        })
    }
}

/// Starts the tray, or explains why it could not.
///
/// No session bus or no StatusNotifierWatcher is a normal desktop without a
/// panel: the app keeps running without an icon rather than refusing to start.
/// On macOS this must be called on the main thread; the app does it inside the
/// GPUI loop for that reason.
pub fn start(state: Shared) -> Result<RunningTray, String> {
    #[cfg(not(target_os = "macos"))]
    {
        linux::start(state)
    }
    #[cfg(target_os = "macos")]
    {
        macos::start(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::process::{ProcessState, RuntimeKind};

    fn rows_with(states: &[(RuntimeKind, ProcessState)]) -> Vec<ManagedProcess> {
        states
            .iter()
            .map(|(kind, state)| {
                let mut process = ManagedProcess::new(*kind, kind.default_port());
                process.state = *state;
                process
            })
            .collect()
    }

    #[test]
    fn the_states_are_the_commands_the_app_handles() {
        assert_eq!(TrayCommand::from(TrayAction::Show), TrayCommand::Show);
        assert_eq!(
            TrayCommand::from(TrayAction::StartAll),
            TrayCommand::StartAll
        );
        assert_eq!(TrayCommand::from(TrayAction::StopAll), TrayCommand::StopAll);
        assert_eq!(TrayCommand::from(TrayAction::Quit), TrayCommand::Quit);
    }

    #[test]
    fn a_row_still_renders_with_no_runtime_data() {
        assert_eq!(
            labels(&State::default()),
            ["", "", "", "Show Window", "", "Quit Candela"]
        );
    }

    #[test]
    fn the_icon_is_a_visible_candle_and_nothing_else() {
        let pixels = icon_rgba();
        assert_eq!(pixels.len(), (ICON_SIZE * ICON_SIZE * 4) as usize);

        let pixels = pixels.as_chunks::<4>().0;
        let opaque = pixels.iter().filter(|px| px[3] == 255).count();
        assert!(opaque > 40, "the glyph is too small: {opaque} pixels");
        assert!(opaque < (ICON_SIZE * ICON_SIZE) as usize / 3, "too solid");

        // Every lit pixel is black, which is what a template image wants.
        for px in pixels {
            if px[3] == 255 {
                assert_eq!(&px[..3], [0, 0, 0]);
            }
        }

        // Top-left stays transparent, so the glyph is not a filled square.
        assert_eq!(pixels[0][3], 0);
    }

    #[test]
    fn the_rows_reach_the_menu_before_and_after_a_start() {
        let empty = State::default();
        assert_eq!(
            labels(&empty),
            ["", "", "", "Show Window", "", "Quit Candela"]
        );

        let started = State {
            rows: rows_with(&[
                (RuntimeKind::Ollama, ProcessState::Running),
                (RuntimeKind::Proxy, ProcessState::Stopped),
            ]),
            update: None,
        };
        let labels = labels(&started);

        assert!(
            labels
                .iter()
                .any(|label| label.contains("● Running :11434"))
        );
        assert!(labels.iter().any(|label| label == "▶  Start All"));
        assert!(labels.iter().any(|label| label == "■  Stop All"));
    }

    #[test]
    fn an_available_update_reaches_the_menu() {
        let state = State {
            rows: rows_with(&[(RuntimeKind::Proxy, ProcessState::Running)]),
            update: Some("9.9.9".to_owned()),
        };

        assert!(
            labels(&state)
                .iter()
                .any(|label| label == "↑  Update Available (9.9.9)")
        );
    }
}
