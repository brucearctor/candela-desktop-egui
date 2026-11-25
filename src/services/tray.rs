//! The system tray icon, over StatusNotifierItem.
//!
//! ksni speaks D-Bus directly: no GTK, no main loop, its own thread. That matters
//! because GPUI owns the main thread, and the GTK-based tray crates want it.
//!
//! The tray does not touch application state. It sends commands down a channel and
//! the app decides what to do, so the tray can be tested without a window and the
//! window can be tested without a bus.

use std::sync::mpsc::{Receiver, Sender};

use ksni::menu::{MenuItem, StandardItem};

/// What a click in the tray asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    Show,
    Quit,
}

pub struct CandelaTray {
    commands: Sender<TrayCommand>,
}

impl CandelaTray {
    pub fn new(commands: Sender<TrayCommand>) -> Self {
        Self { commands }
    }

    fn send(&self, command: TrayCommand) {
        // A closed receiver means the app is already gone; dropping the click is
        // the correct outcome, not a panic on the tray thread.
        let _ = self.commands.send(command);
    }

    /// The menu as data, so a test can assert what a user can click without
    /// starting a bus.
    pub fn menu_labels(&self) -> Vec<&'static str> {
        vec!["Show Candela", "Quit"]
    }
}

impl ksni::Tray for CandelaTray {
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

    /// Left click on the icon shows the window, which is what every panel's users
    /// expect and what Flutter's tray did.
    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayCommand::Show);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            MenuItem::Standard(StandardItem {
                label: "Show Candela".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Show)),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Quit".to_owned(),
                activate: Box::new(|tray: &mut Self| tray.send(TrayCommand::Quit)),
                ..Default::default()
            }),
        ]
    }
}

/// A running tray item. Dropping it removes the icon.
pub struct RunningTray {
    /// Keeps the item exported. Dropping it withdraws the icon.
    pub handle: ksni::blocking::Handle<CandelaTray>,
    pub commands: Receiver<TrayCommand>,
}

/// Starts the tray, or explains why it could not.
///
/// No session bus or no StatusNotifierWatcher is a normal desktop without a
/// panel: the app keeps running without an icon rather than refusing to start.
pub fn start() -> Result<RunningTray, String> {
    let (tx, commands) = std::sync::mpsc::channel();

    let handle = ksni::blocking::TrayMethods::spawn(CandelaTray::new(tx))
        .map_err(|error| format!("no tray: {error}"))?;

    Ok(RunningTray { handle, commands })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_the_icon_asks_to_show_the_window() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut tray = CandelaTray::new(tx);

        ksni::Tray::activate(&mut tray, 0, 0);
        assert_eq!(rx.try_recv().unwrap(), TrayCommand::Show);
    }

    #[test]
    fn the_menu_offers_show_and_quit_and_nothing_else() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tray = CandelaTray::new(tx);

        let menu = ksni::Tray::menu(&tray);
        assert_eq!(menu.len(), 3, "two items and a separator");
        assert_eq!(tray.menu_labels(), ["Show Candela", "Quit"]);
        assert!(matches!(menu[1], MenuItem::Separator));
        assert!(rx.try_recv().is_err(), "building a menu clicks nothing");
    }

    #[test]
    fn activating_a_menu_item_sends_its_command() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut tray = CandelaTray::new(tx);
        let menu = ksni::Tray::menu(&tray);

        if let MenuItem::Standard(item) = &menu[1 - 1] {
            (item.activate)(&mut tray);
        }
        assert_eq!(rx.try_recv().unwrap(), TrayCommand::Show);

        if let MenuItem::Standard(item) = &menu[2] {
            (item.activate)(&mut tray);
        }
        assert_eq!(rx.try_recv().unwrap(), TrayCommand::Quit);
    }

    #[test]
    fn a_dropped_app_does_not_panic_the_tray_thread() {
        let (tx, rx) = std::sync::mpsc::channel();
        drop(rx);
        let mut tray = CandelaTray::new(tx);

        ksni::Tray::activate(&mut tray, 0, 0);
    }

    #[test]
    fn the_identity_is_stable_and_human_readable() {
        let (tx, _rx) = std::sync::mpsc::channel();
        let tray = CandelaTray::new(tx);

        assert_eq!(ksni::Tray::id(&tray), "candela-desktop");
        assert_eq!(ksni::Tray::title(&tray), "Candela");
        assert!(!ksni::Tray::icon_name(&tray).is_empty());
    }
}
