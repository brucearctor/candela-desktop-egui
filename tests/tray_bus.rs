//! The tray item as the desktop sees it.
//!
//! Skips itself when there is no session bus or no StatusNotifierWatcher, which is
//! a normal headless or panel-less environment rather than a failure.

use std::process::Command;
use std::time::Duration;

use candela_desktop::services::tray;

fn busctl(args: &[&str]) -> Option<String> {
    let output = Command::new("busctl").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).to_string())
}

fn has_session_bus() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
}

#[test]
fn the_watcher_registers_the_item_and_its_menu_is_reachable() {
    if !has_session_bus() {
        return;
    }

    let running = match tray::start() {
        Ok(running) => running,
        // No watcher on this desktop: nothing to assert, and the app is designed
        // to keep running without an icon.
        Err(_) => return,
    };

    // Registration is one bus round-trip; give it a moment.
    std::thread::sleep(Duration::from_millis(600));

    let pid = std::process::id();
    let expected = format!("StatusNotifierItem-{pid}");
    assert!(
        busctl(&["--user", "list"]).is_some_and(|list| list.contains(&expected)),
        "the tray item {expected} is not on the session bus"
    );

    let registered = busctl(&[
        "--user",
        "get-property",
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
        "RegisteredStatusNotifierItems",
    ])
    .unwrap_or_default();

    assert!(
        registered.contains(&expected),
        "the watcher does not list {expected}: {registered}"
    );

    // The item answers the spec's own interface at its own unique bus name, which
    // is what a panel introspects before drawing it.
    let list = busctl(&["--user", "list"]).unwrap_or_default();
    let bus_name = list
        .lines()
        .find(|line| line.contains(&expected))
        .and_then(|line| line.split_whitespace().nth(4))
        .map(str::to_owned);

    let Some(bus_name) = bus_name else {
        panic!("no unique bus name for {expected} in:\n{list}");
    };

    let interfaces =
        busctl(&["--user", "introspect", &bus_name, "/StatusNotifierItem"]).unwrap_or_default();
    assert!(
        interfaces.contains("org.kde.StatusNotifierItem"),
        "{bus_name} does not expose the item interface:\n{interfaces}"
    );

    // ksni exports the menu as its own object, which is where a panel reads the
    // entries from.
    let tree = busctl(&["--user", "tree", &bus_name]).unwrap_or_default();
    assert!(
        tree.contains("/MenuBar"),
        "{bus_name} has no menu object:\n{tree}"
    );

    // The id a panel keys on must be ours, not a default from the crate.
    let id = busctl(&[
        "--user",
        "get-property",
        &bus_name,
        "/StatusNotifierItem",
        "org.kde.StatusNotifierItem",
        "Id",
    ])
    .unwrap_or_default();
    assert!(id.contains("candela-desktop"), "unexpected item id: {id}");

    drop(running);
}
