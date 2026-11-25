//! Writing the first config file.
//!
//! Onboarding produces a config that this app's own parser reads back. That is
//! asserted, not assumed: a first-run wizard that writes a file the app cannot
//! read is worse than no wizard.

use std::path::Path;

use crate::domain::config::CandelaConfig;
use crate::services::config::{ConfigError, parse_str};

/// Providers the wizard offers, in the order it shows them.
pub const LOCAL_PROVIDERS: [&str; 3] = ["ollama", "vllm", "lmstudio"];
pub const CLOUD_PROVIDERS: [&str; 4] = ["google", "anthropic", "openai", "gemini"];

/// What the wizard collected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FirstRun {
    pub port: u16,
    pub lm_studio_port: u16,
    /// Names only. Models are added later from Settings or the config file.
    pub providers: Vec<String>,
    pub auto_start_proxy: bool,
}

impl Default for FirstRun {
    fn default() -> Self {
        Self {
            port: 8181,
            lm_studio_port: 1234,
            providers: Vec::new(),
            auto_start_proxy: true,
        }
    }
}

/// Renders the initial YAML.
///
/// Written by hand rather than by a serialiser so the file opens with a comment
/// explaining itself: this is the file a user will edit first.
pub fn render(first_run: &FirstRun) -> String {
    let mut out = String::new();
    out.push_str("# Candela configuration\n");
    out.push_str("# Generated on first run. Edit freely: comments and layout are preserved.\n");
    out.push_str("config_version: 1\n");
    out.push_str(&format!("port: {}\n", first_run.port));
    out.push_str(&format!("lmstudio_port: {}\n", first_run.lm_studio_port));
    out.push_str(&format!(
        "auto_start_proxy: {}\n",
        first_run.auto_start_proxy
    ));

    if first_run.providers.is_empty() {
        out.push_str("\n# Add providers here, for example:\n");
        out.push_str("# providers:\n");
        out.push_str("#   - name: ollama\n");
        out.push_str("#     models: [llama3.3:70b]\n");
    } else {
        out.push_str("\nproviders:\n");
        for provider in &first_run.providers {
            out.push_str(&format!("  - name: {provider}\n"));
            out.push_str("    models: []\n");
        }
    }

    out
}

/// Writes the first config, refusing to overwrite an existing one.
pub fn write_initial_config(path: &Path, first_run: &FirstRun) -> Result<(), ConfigError> {
    if path.exists() {
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            message: "a config file already exists here".to_owned(),
        });
    }

    let text = render(first_run);

    // Read back what we are about to write, using the parser the app uses.
    let parsed = parse_str(&text).map_err(|message| ConfigError::Parse {
        path: path.to_path_buf(),
        message,
    })?;
    if parsed.config.port != first_run.port {
        return Err(ConfigError::Parse {
            path: path.to_path_buf(),
            message: "the generated port did not round-trip".to_owned(),
        });
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| ConfigError::Io {
            path: parent.to_path_buf(),
            message: error.to_string(),
        })?;
    }

    let temporary = path.with_extension("yaml.tmp");
    std::fs::write(&temporary, text).map_err(|error| ConfigError::Io {
        path: temporary.clone(),
        message: error.to_string(),
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&temporary, std::fs::Permissions::from_mode(0o600));
    }

    std::fs::rename(&temporary, path).map_err(|error| ConfigError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

/// The config the wizard intends to produce, for the review step to show.
pub fn preview(first_run: &FirstRun) -> CandelaConfig {
    parse_str(&render(first_run))
        .map(|parsed| parsed.config)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join("candela-onboarding-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn the_written_file_parses_back_into_what_the_wizard_asked_for() {
        let path = path("round-trip.yaml");
        let first_run = FirstRun {
            port: 9090,
            providers: vec!["ollama".to_owned(), "anthropic".to_owned()],
            auto_start_proxy: false,
            ..FirstRun::default()
        };

        write_initial_config(&path, &first_run).unwrap();

        let parsed = parse_str(&std::fs::read_to_string(&path).unwrap())
            .unwrap()
            .config;
        assert_eq!(parsed.port, 9090);
        assert_eq!(parsed.lm_studio_port, 1234);
        assert!(!parsed.auto_start_proxy);
        assert_eq!(
            parsed
                .providers
                .iter()
                .map(|provider| provider.name.as_str())
                .collect::<Vec<_>>(),
            ["ollama", "anthropic"]
        );
        assert_eq!(parsed.config_version, 1);
    }

    #[test]
    fn no_providers_still_produces_a_valid_file_with_a_hint() {
        let text = render(&FirstRun::default());

        assert!(text.contains("# providers:"), "the hint is commented out");
        let parsed = parse_str(&text).unwrap();
        assert!(parsed.config.providers.is_empty());
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    }

    #[test]
    fn the_file_explains_itself_on_the_first_line() {
        let text = render(&FirstRun::default());
        assert!(text.starts_with("# Candela configuration"));
    }

    #[test]
    fn it_refuses_to_overwrite_a_config_someone_already_has() {
        let path = path("existing.yaml");
        write_initial_config(&path, &FirstRun::default()).unwrap();

        let error = write_initial_config(&path, &FirstRun::default()).unwrap_err();
        assert!(error.to_string().contains("already exists"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let path = path("perms.yaml");
        write_initial_config(&path, &FirstRun::default()).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "config is world readable: {mode:o}");
    }

    #[test]
    fn the_preview_matches_what_would_be_written() {
        let first_run = FirstRun {
            providers: vec!["vllm".to_owned()],
            ..FirstRun::default()
        };
        let preview = preview(&first_run);

        assert_eq!(preview.port, 8181);
        assert_eq!(preview.providers.len(), 1);
        assert_eq!(preview.providers[0].name, "vllm");
    }

    #[test]
    fn the_offered_providers_are_the_ones_the_config_accepts() {
        // A name the parser could not read back would make the wizard write a
        // provider the CLI ignores.
        let first_run = FirstRun {
            providers: LOCAL_PROVIDERS
                .iter()
                .chain(CLOUD_PROVIDERS.iter())
                .map(|name| (*name).to_owned())
                .collect(),
            ..FirstRun::default()
        };

        let parsed = preview(&first_run);
        assert_eq!(
            parsed.providers.len(),
            LOCAL_PROVIDERS.len() + CLOUD_PROVIDERS.len()
        );
    }
}
