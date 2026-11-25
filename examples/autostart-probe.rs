//! Exercises start-at-login against a throwaway home, so the entry's contents and
//! the foreign-file protection can be inspected without changing this machine's
//! login behaviour.
//!
//! cargo run --example autostart-probe

use std::path::Path;

use candela_desktop::services::autostart;
use candela_desktop::services::paths::{Paths, Platform};

fn main() {
    let home = std::env::temp_dir().join("candela-autostart-probe");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("temp home");

    let paths = Paths::new(
        [("HOME".to_owned(), home.display().to_string())],
        Platform::current(),
    );

    println!("state before: {:?}", autostart::state(&paths));

    let path = autostart::enable(&paths).expect("enable");
    println!("enabled -> {}", path.display());
    println!("state now: {:?}", autostart::state(&paths));
    println!("--- entry ---\n{}", read(&path));

    println!("removed: {:?}", autostart::disable(&paths).unwrap());
    println!("state after: {:?}", autostart::state(&paths));

    // A file this app did not write must survive both directions.
    let path = autostart::entry_path(&paths).expect("entry path");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let foreign = "[Desktop Entry]\nType=Application\nName=Someone else\nExec=/opt/old/candela\n";
    std::fs::write(&path, foreign).unwrap();

    println!("foreign state: {:?}", autostart::state(&paths));
    println!(
        "enable refused: {:?}",
        autostart::enable(&paths).err().map(|e| e.to_string())
    );
    println!(
        "disable refused: {:?}",
        autostart::disable(&paths).err().map(|e| e.to_string())
    );
    println!("foreign file intact: {}", read(&path) == foreign);
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| format!("unreadable: {error}"))
}
