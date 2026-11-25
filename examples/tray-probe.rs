//! Starts the tray item, prints what the session bus sees, and exits.
//!
//! A tray icon cannot be screenshotted from a headless check, so this prints the
//! thing a panel would read instead: the registered name, the item's properties,
//! and its menu entries.
//!
//! cargo run --example tray-probe

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use candela_desktop::domain::process::{ManagedProcess, ProcessState, RuntimeKind};
use candela_desktop::services::tray::State;

fn busctl(args: &[&str]) -> String {
    Command::new("busctl")
        .args(args)
        .output()
        .map(|output| {
            let mut text = String::from_utf8_lossy(&output.stdout).to_string();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            text
        })
        .unwrap_or_else(|error| format!("busctl failed: {error}"))
}

fn main() {
    let mut ollama = ManagedProcess::new(RuntimeKind::Ollama, 11434);
    ollama.state = ProcessState::Running;
    let mut proxy = ManagedProcess::new(RuntimeKind::Proxy, 8181);
    proxy.state = ProcessState::Stopped;

    let state = Arc::new(Mutex::new(State {
        rows: vec![ollama, proxy],
        update: Some("9.9.9".to_owned()),
    }));

    let running = match candela_desktop::services::tray::start(state) {
        Ok(running) => running,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };

    std::thread::sleep(Duration::from_millis(700));

    let expected = format!("StatusNotifierItem-{}", std::process::id());
    let list = busctl(&["--user", "list"]);
    let line = list
        .lines()
        .find(|line| line.contains(&expected))
        .unwrap_or("<item not registered>");
    println!("registered as: {line}");

    let registered = busctl(&[
        "--user",
        "get-property",
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
        "RegisteredStatusNotifierItems",
    ]);
    println!("watcher lists: {registered}");

    let bus_name = list
        .lines()
        .find(|line| line.contains(&expected))
        .and_then(|line| line.split_whitespace().nth(4))
        .unwrap_or(":1.0");

    println!(
        "item id/title: {}",
        busctl(&[
            "--user",
            "get-property",
            bus_name,
            "/StatusNotifierItem",
            "org.kde.StatusNotifierItem",
            "Id",
        ])
    );
    println!(
        "menu object: {}",
        busctl(&["--user", "tree", bus_name]).replace('\n', " ")
    );

    drop(running);
    println!("tray item withdrawn");
}
