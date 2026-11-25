//! Prints what the app sees when it reads the config, so a mismatch between
//! "the CLI works" and "the app says it is unconfigured" is one command to
//! diagnose.
//!
//! cargo run --example config-inspect [path]

use candela_desktop::services::config::ConfigStore;
use candela_desktop::services::paths::Paths;

fn main() {
    let mut store = ConfigStore::new(Paths::from_env());
    if let Some(path) = std::env::args().nth(1) {
        store = ConfigStore::with_explicit_path(Paths::from_env(), path);
    }

    let loaded = match store.load() {
        Ok(loaded) => loaded,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::exit(1);
        }
    };

    println!("path:     {}", loaded.path.display());
    println!("source:   {:?}", loaded.source);
    println!("mode:     {:?}", loaded.config.mode());
    println!("port:     {}", loaded.config.port);
    println!(
        "providers: {:?}",
        loaded
            .config
            .providers
            .iter()
            .map(|p| &p.name)
            .collect::<Vec<_>>()
    );

    for warning in &loaded.warnings {
        println!("warning:  {warning}");
    }

    let issues = loaded.config.validate();
    if issues.is_empty() {
        println!("issues:   none");
    }
    for issue in issues {
        println!(
            "{:>8}: {} ({})",
            format!("{:?}", issue.severity).to_lowercase(),
            issue.message,
            issue.field
        );
    }
}
