//! Writes the three IDE configs into a throwaway home and prints the files, so the
//! merge can be inspected without touching a real Continue or Zed install.
//!
//! cargo run --example ide-probe

use std::path::Path;

use candela_desktop::services::ide;
use candela_desktop::services::paths::{Paths, Platform};

fn main() {
    let home = std::env::temp_dir().join("candela-ide-probe");
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("temp home");

    let paths = Paths::new(
        [("HOME".to_owned(), home.display().to_string())],
        Platform::current(),
    );
    let endpoint = "http://localhost:8181/v1";

    // A Continue config that already belongs to someone.
    let continue_path = ide::continue_path(&paths).expect("continue path");
    std::fs::create_dir_all(continue_path.parent().unwrap()).unwrap();
    std::fs::write(
        &continue_path,
        r#"{"models":[{"title":"Claude","provider":"anthropic"}],"telemetry":false}"#,
    )
    .unwrap();

    let outcome = ide::write_continue(&paths, endpoint).expect("write continue");
    println!("continue: {}", outcome.label());
    println!("{}", read(&continue_path));

    let outcome = ide::write_zed(&paths, endpoint).expect("write zed");
    println!("zed: {}", outcome.label());
    println!("{}", read(&ide::zed_path(&paths).unwrap()));

    let again = ide::write_zed(&paths, endpoint).expect("write zed again");
    println!(
        "zed second pass: {} (same file: {})",
        again.label(),
        read(&ide::zed_path(&paths).unwrap()) == read(&ide::zed_path(&paths).unwrap())
    );

    let project = home.join("work/open-design-demo");
    std::fs::create_dir_all(project.join(".od")).unwrap();
    let outcome = ide::write_open_design(&project, endpoint).expect("write open design");
    println!("open design: {}", outcome.label());
    println!("{}", read(&project.join(".od/media-config.json")));

    let projects = ide::find_open_design_projects(&home, 4);
    println!("projects found: {projects:?}");
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| format!("unreadable: {error}"))
}
