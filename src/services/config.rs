//! Reading `config.yaml` into [`CandelaConfig`], and the search order that
//! decides which file that is.
//!
//! Parsing is forgiving on purpose. A desktop app that refuses to start because
//! one key is the wrong type is worse than one that starts with defaults and
//! says which key it ignored, so every coercion records a warning instead of
//! failing the load.

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use yaml_edit::{Document, YamlNode};

use crate::domain::config::{
    AnthropicCache, CacheTtl, CachingMode, CandelaConfig, ModelPricing, Optimizations, Pricing,
    ProviderConfig, VertexAi,
};
use crate::services::paths::{PathError, Paths};
use crate::services::preferences::Preferences;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConfigError {
    Paths(PathError),
    Io { path: PathBuf, message: String },
    Parse { path: PathBuf, message: String },
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paths(error) => write!(f, "{error}"),
            Self::Io { path, message } => write!(f, "{}: {message}", path.display()),
            Self::Parse { path, message } => {
                write!(f, "{} is not valid YAML: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for ConfigError {}

/// Onboarding keys off this: a missing file is a normal first run, not an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigSource {
    Missing,
    File,
}

#[derive(Clone, Debug)]
pub struct LoadedConfig {
    pub config: CandelaConfig,
    pub path: PathBuf,
    pub source: ConfigSource,
    pub modified_at: Option<Timestamp>,
    /// Keys that were present but unusable, in the order they were read.
    pub warnings: Vec<String>,
}

impl LoadedConfig {
    pub fn exists(&self) -> bool {
        self.source == ConfigSource::File
    }

    pub fn missing(path: impl Into<PathBuf>) -> Self {
        Self {
            config: CandelaConfig::default(),
            path: path.into(),
            source: ConfigSource::Missing,
            modified_at: None,
            warnings: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConfigStore {
    paths: Paths,
    /// Explicit override, from `--config` or tests.
    explicit: Option<PathBuf>,
    /// Chosen in Settings and remembered in `desktop.json`.
    preferred: Option<PathBuf>,
}

/// Where the path on screen came from, so Diagnostics can explain why the app
/// is not reading the default file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigOrigin {
    Explicit,
    Environment,
    Saved,
    PlatformDefault,
}

impl ConfigOrigin {
    pub fn label(self) -> &'static str {
        match self {
            Self::Explicit => "from --config",
            Self::Environment => "from $CANDELA_CONFIG",
            Self::Saved => "chosen in Settings",
            Self::PlatformDefault => "platform default",
        }
    }
}

impl ConfigStore {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            explicit: None,
            preferred: None,
        }
    }

    /// The app's usual constructor: `--config`, `$CANDELA_CONFIG`, the path saved
    /// in Settings, then the platform default.
    pub fn from_env() -> Self {
        let paths = Paths::from_env();
        let explicit = cli_config_path(std::env::args().skip(1));
        let preferred = Preferences::load_or_default(&paths).config_path;

        Self {
            paths,
            explicit,
            preferred,
        }
    }

    pub fn with_explicit_path(paths: Paths, path: impl Into<PathBuf>) -> Self {
        Self {
            paths,
            explicit: Some(path.into()),
            preferred: None,
        }
    }

    pub fn with_preferred_path(paths: Paths, path: impl Into<PathBuf>) -> Self {
        Self {
            paths,
            explicit: None,
            preferred: Some(path.into()),
        }
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }

    /// Search order: explicit path, `$CANDELA_CONFIG`, the path saved in
    /// Settings, then the platform default. On Windows a Unix-style
    /// `~/.config/candela/config.yaml` wins over `%APPDATA%\candela`, because
    /// that is where `candela init` may have written it and the CLI looks there
    /// first.
    pub fn resolve_path(&self) -> Result<PathBuf, PathError> {
        if let Some(path) = &self.explicit {
            return Ok(path.clone());
        }

        if let Some(env_path) = self.paths.env_var("CANDELA_CONFIG") {
            return Ok(PathBuf::from(env_path));
        }

        if let Some(path) = &self.preferred {
            return Ok(path.clone());
        }

        if self.paths.platform() == crate::services::paths::Platform::Windows
            && let Ok(home) = self.paths.home_dir()
        {
            let unix_style = home.join(".config").join("candela").join("config.yaml");
            if unix_style.is_file() {
                return Ok(unix_style);
            }
        }

        self.paths.config_path()
    }

    pub fn origin(&self) -> ConfigOrigin {
        if self.explicit.is_some() {
            ConfigOrigin::Explicit
        } else if self.paths.env_var("CANDELA_CONFIG").is_some() {
            ConfigOrigin::Environment
        } else if self.preferred.is_some() {
            ConfigOrigin::Saved
        } else {
            ConfigOrigin::PlatformDefault
        }
    }

    pub fn exists(&self) -> bool {
        self.resolve_path()
            .map(|path| path.is_file())
            .unwrap_or(false)
    }

    pub fn load(&self) -> Result<LoadedConfig, ConfigError> {
        let path = self.resolve_path().map_err(ConfigError::Paths)?;

        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(LoadedConfig {
                    config: CandelaConfig::default(),
                    path,
                    source: ConfigSource::Missing,
                    modified_at: None,
                    warnings: Vec::new(),
                });
            }
            Err(error) => {
                return Err(ConfigError::Io {
                    path,
                    message: error.to_string(),
                });
            }
        };

        let modified_at = std::fs::metadata(&path)
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| Timestamp::try_from(time).ok());

        let parsed = parse_str(&text).map_err(|message| ConfigError::Parse {
            path: path.clone(),
            message,
        })?;

        Ok(LoadedConfig {
            config: parsed.config,
            path,
            source: ConfigSource::File,
            modified_at,
            warnings: parsed.warnings,
        })
    }
}

/// Reads the file exactly as the service sees it. A missing file is an empty
/// editor rather than an error, because Settings is also where one is created.
pub fn read_text(path: &Path) -> Result<String, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(ConfigError::Io {
            path: path.to_path_buf(),
            message: error.to_string(),
        }),
    }
}

/// Validates the text with the same parser the app reads with, then writes it
/// atomically. Returns the parser's warnings so the editor can show what the
/// service will ignore.
pub fn save_text(path: &Path, text: &str) -> Result<Vec<String>, ConfigError> {
    let parsed = parse_str(text).map_err(|message| ConfigError::Parse {
        path: path.to_path_buf(),
        message,
    })?;

    write_atomic(path, text)?;
    Ok(parsed.warnings)
}

/// A half-written config is worse than a failed save: the CLI reads this file on
/// startup, and a truncated one makes every provider look unconfigured.
pub fn write_atomic(path: &Path, contents: &str) -> Result<(), ConfigError> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| ConfigError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    })?;

    let temporary = path.with_extension("yaml.tmp");
    std::fs::write(&temporary, contents).map_err(|error| ConfigError::Io {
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

/// `--config <path>` or `--config=<path>` on the command line, if present.
pub fn cli_config_path<I>(args: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();

    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--config=") {
            return (!value.is_empty() && !value.starts_with('-')).then(|| PathBuf::from(value));
        }
        if arg == "--config" {
            return args
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with('-'))
                .map(PathBuf::from);
        }
    }

    None
}

#[derive(Debug)]
pub struct Parsed {
    pub config: CandelaConfig,
    pub warnings: Vec<String>,
}

impl Parsed {
    fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }
}

pub fn parse_str(text: &str) -> Result<Parsed, String> {
    // Relaxed on purpose: a config that opens with a comment before any key is
    // ordinary, and `Document::from_str` rejects that as stream-level content.
    let (document, errors) = Document::from_str_relaxed(text);
    if let Some(error) = errors.first() {
        return Err(error.clone());
    }
    let root = match document.as_mapping() {
        Some(root) => root,
        // A file of nothing but comments is an unconfigured install, not a
        // broken one: `candela init` writes a comment header before any key.
        None if !has_content(text) => {
            return Ok(Parsed {
                config: CandelaConfig::default(),
                warnings: vec!["config file is empty".to_owned()],
            });
        }
        None => return Err("the document root is not a mapping".to_owned()),
    };

    let mut parsed = Parsed {
        config: CandelaConfig::default(),
        warnings: Vec::new(),
    };

    if let Some(version) = root.get("config_version").and_then(|v| v.to_i64()) {
        parsed.config.config_version = version;
    }

    parsed.config.remote = string_at(&root, "remote");
    parsed.config.audience = string_at(&root, "audience");
    parsed.config.iap_service_account = string_at(&root, "iap_service_account");
    parsed.config.port = port_at(&root, "port", 8181, &mut parsed);
    parsed.config.lm_studio_port = port_at(&root, "lmstudio_port", 1234, &mut parsed);

    if let Some(auto_start) = root.get("auto_start_proxy").and_then(|v| v.to_bool()) {
        parsed.config.auto_start_proxy = auto_start;
    }

    parsed.config.providers = providers_at(&root, &mut parsed);
    parsed.config.vertex_ai = vertex_ai_at(&root, &mut parsed);
    parsed.config.pricing = pricing_at(&root, &mut parsed);
    parsed.config.optimizations = optimizations_at(&root);

    Ok(parsed)
}

fn has_content(text: &str) -> bool {
    text.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    })
}

fn string_at(mapping: &yaml_edit::Mapping, key: &str) -> Option<String> {
    let node = mapping.get(key)?;
    match node {
        YamlNode::Scalar(scalar) => {
            let value = scalar.as_string();
            (!value.is_empty()).then_some(value)
        }
        _ => None,
    }
}

fn port_at(mapping: &yaml_edit::Mapping, key: &str, default: u16, parsed: &mut Parsed) -> u16 {
    let Some(raw) = mapping.get(key).and_then(|v| v.to_i64()) else {
        return default;
    };

    u16::try_from(raw).unwrap_or_else(|_| {
        parsed.warn(format!(
            "`{key}: {raw}` is outside 1–65535; using {default}"
        ));
        default
    })
}

fn providers_at(mapping: &yaml_edit::Mapping, parsed: &mut Parsed) -> Vec<ProviderConfig> {
    let Some(sequence) = mapping
        .get("providers")
        .and_then(|v| v.as_sequence().cloned())
    else {
        return Vec::new();
    };

    let mut providers = Vec::new();
    for item in sequence.values() {
        let Some(entry) = item.as_mapping() else {
            parsed.warn("`providers` contains a non-mapping entry; skipped");
            continue;
        };

        let name = string_at(entry, "name").unwrap_or_default();
        if name.is_empty() {
            parsed.warn("`providers` contains an entry without a name; skipped");
            continue;
        }

        let models = entry
            .get("models")
            .and_then(|v| v.as_sequence().cloned())
            .map(|sequence| {
                sequence
                    .values()
                    .filter_map(|model| match model {
                        YamlNode::Scalar(scalar) => Some(scalar.as_string()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();

        providers.push(ProviderConfig { name, models });
    }

    providers
}

fn vertex_ai_at(mapping: &yaml_edit::Mapping, parsed: &mut Parsed) -> Option<VertexAi> {
    let entry = mapping.get("vertex_ai")?.as_mapping().cloned()?;
    let anthropic_entry = entry.get("anthropic").and_then(|v| v.as_mapping().cloned());

    let mut cache = AnthropicCache::default();
    let mut found_canonical = false;

    if let Some(anthropic) = &anthropic_entry {
        if let Some(raw) = string_at(anthropic, "caching_mode") {
            cache.mode = CachingMode::parse_str(&raw);
            found_canonical = true;
        }
        if let Some(raw) = string_at(anthropic, "cache_ttl") {
            cache.ttl = CacheTtl::parse(&raw);
            found_canonical = true;
        }
    }

    // Deprecated spellings, kept readable and reported as moved.
    if !found_canonical {
        if let Some(raw) = string_at(&entry, "caching_mode") {
            cache.mode = CachingMode::parse_str(&raw);
            parsed.warn("`vertex_ai.caching_mode` has moved to `vertex_ai.anthropic.caching_mode`");
        }
        if let Some(raw) = string_at(&entry, "cache_ttl") {
            cache.ttl = CacheTtl::parse(&raw);
            parsed.warn("`vertex_ai.cache_ttl` has moved to `vertex_ai.anthropic.cache_ttl`");
        }
        if let Some(node) = entry.get("prompt_caching") {
            // The removed boolean form: true meant `auto`.
            let enabled = node
                .to_bool()
                .or_else(|| string_at(&entry, "prompt_caching").map(|raw| raw != "off"));
            if let Some(enabled) = enabled {
                cache.mode = match enabled {
                    true => CachingMode::Auto,
                    false => CachingMode::Off,
                };
                parsed.warn(
                    "`vertex_ai.prompt_caching` has been removed — use `vertex_ai.anthropic.caching_mode`",
                );
            }
        }
    }

    // An out-of-range or misspelled mode is worth a warning even when it came
    // from the canonical key.
    if let Some(anthropic) = &anthropic_entry
        && let Some(raw) = string_at(anthropic, "caching_mode")
        && !matches!(raw.as_str(), "off" | "auto" | "system-only")
    {
        parsed.warn(format!(
            "`vertex_ai.anthropic.caching_mode: {raw}` is not off/auto/system-only; using off"
        ));
        cache.mode = CachingMode::Off;
    }

    Some(VertexAi {
        project: string_at(&entry, "project"),
        region: string_at(&entry, "region"),
        anthropic: cache,
    })
}

fn pricing_at(mapping: &yaml_edit::Mapping, parsed: &mut Parsed) -> Option<Pricing> {
    let entry = mapping.get("pricing")?.as_mapping().cloned()?;
    let models = entry.get("models").and_then(|v| v.as_sequence().cloned())?;

    let mut rows = Vec::new();
    for item in models.values() {
        let Some(row) = item.as_mapping() else {
            parsed.warn("`pricing.models` contains a non-mapping entry; skipped");
            continue;
        };

        let provider = string_at(row, "provider").unwrap_or_default();
        let model = string_at(row, "model").unwrap_or_default();
        if provider.is_empty() || model.is_empty() {
            parsed.warn("`pricing.models` entry without provider or model; skipped");
            continue;
        }

        rows.push(ModelPricing {
            provider,
            model,
            input_per_million: row
                .get("input_per_million")
                .and_then(|v| v.to_f64())
                .unwrap_or(0.0),
            output_per_million: row
                .get("output_per_million")
                .and_then(|v| v.to_f64())
                .unwrap_or(0.0),
        });
    }

    Some(Pricing { models: rows })
}

fn optimizations_at(mapping: &yaml_edit::Mapping) -> Option<Optimizations> {
    let entry = mapping.get("optimizations")?.as_mapping().cloned()?;
    Some(Optimizations {
        semantic_cache: entry
            .get("semantic_cache")
            .and_then(|v| v.to_bool())
            .unwrap_or(false),
        context_compression: entry
            .get("context_compression")
            .and_then(|v| v.to_bool())
            .unwrap_or(false),
    })
}

pub fn sibling(path: &Path, name: &str) -> PathBuf {
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::config::{Mode, Severity};
    use crate::services::paths::Platform;

    const REALISTIC: &str = r#"# Candela configuration
config_version: 1
port: 8181
lmstudio_port: 1234
auto_start_proxy: false

providers:
  - name: anthropic
    models:
      - claude-opus-4

vertex_ai:
  project: my-project
  anthropic:
    caching_mode: auto
    cache_ttl: 1h

pricing:
  models:
    - provider: anthropic
      model: claude-opus-4
      input_per_million: 15.0
      output_per_million: 75.0

optimizations:
  semantic_cache: true
  context_compression: false
"#;

    fn parse(text: &str) -> Parsed {
        parse_str(text).expect("fixture parses")
    }

    #[test]
    fn parses_the_full_shape() {
        let config = parse(REALISTIC).config;

        assert_eq!(config.config_version, 1);
        assert_eq!(config.port, 8181);
        assert_eq!(config.lm_studio_port, 1234);
        assert!(!config.auto_start_proxy);
        assert_eq!(config.mode(), Mode::SoloCloud);

        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].name, "anthropic");
        assert_eq!(config.providers[0].models, ["claude-opus-4"]);

        let vertex = config.vertex_ai.unwrap();
        assert_eq!(vertex.project.as_deref(), Some("my-project"));
        assert_eq!(vertex.anthropic.mode, CachingMode::Auto);
        assert_eq!(vertex.anthropic.ttl, CacheTtl::OneHour);
        assert!(parse(REALISTIC).warnings.is_empty());

        let pricing = config.pricing.unwrap();
        assert_eq!(pricing.models[0].input_per_million, 15.0);
        assert_eq!(
            pricing
                .find("anthropic", "claude-opus-4")
                .unwrap()
                .output_per_million,
            75.0
        );
        assert!(pricing.find("anthropic", "nope").is_none());

        let optimizations = config.optimizations.unwrap();
        assert!(optimizations.semantic_cache);
        assert!(!optimizations.context_compression);
    }

    #[test]
    fn defaults_apply_to_an_empty_document() {
        let parsed = parse("# only a comment\n");
        assert_eq!(parsed.config, CandelaConfig::default());
        assert_eq!(parsed.warnings, ["config file is empty"]);
    }

    #[test]
    fn a_non_mapping_root_is_an_error_rather_than_defaults() {
        let error = parse_str("- one\n- two\n").unwrap_err();
        assert!(error.contains("root is not a mapping"), "got {error}");
    }

    #[test]
    fn an_out_of_range_port_falls_back_and_says_so() {
        let parsed = parse("port: 99999\n");
        assert_eq!(parsed.config.port, 8181);
        assert_eq!(parsed.warnings.len(), 1);
        assert!(
            parsed.warnings[0].contains("99999"),
            "{:?}",
            parsed.warnings
        );
    }

    #[test]
    fn canonical_nested_caching_parses() {
        let vertex =
            parse("vertex_ai:\n  anthropic:\n    caching_mode: system-only\n    cache_ttl: 5m\n")
                .config
                .vertex_ai
                .unwrap();
        assert_eq!(vertex.anthropic.mode, CachingMode::SystemOnly);
        assert_eq!(vertex.anthropic.ttl, CacheTtl::FiveMinutes);
        assert!(vertex.caching_enabled());
    }

    #[test]
    fn removed_prompt_caching_boolean_migrates_with_a_warning() {
        let parsed = parse("vertex_ai:\n  prompt_caching: true\n");
        assert_eq!(
            parsed.config.vertex_ai.unwrap().anthropic.mode,
            CachingMode::Auto
        );
        assert!(
            parsed.warnings[0].contains("has been removed"),
            "{:?}",
            parsed.warnings
        );

        let disabled = parse("vertex_ai:\n  prompt_caching: false\n");
        assert_eq!(
            disabled.config.vertex_ai.unwrap().anthropic.mode,
            CachingMode::Off
        );
    }

    #[test]
    fn moved_flat_keys_are_read_and_reported() {
        let parsed = parse("vertex_ai:\n  caching_mode: auto\n  cache_ttl: 1h\n");
        let vertex = parsed.config.vertex_ai.unwrap();

        assert_eq!(vertex.anthropic.mode, CachingMode::Auto);
        assert_eq!(vertex.anthropic.ttl, CacheTtl::OneHour);
        assert_eq!(parsed.warnings.len(), 2);
        assert!(parsed.warnings[0].contains("vertex_ai.anthropic"));
    }

    #[test]
    fn the_nested_key_wins_over_a_deprecated_sibling() {
        let parsed =
            parse("vertex_ai:\n  caching_mode: off\n  anthropic:\n    caching_mode: auto\n");
        assert_eq!(
            parsed.config.vertex_ai.unwrap().anthropic.mode,
            CachingMode::Auto
        );
        assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    }

    #[test]
    fn an_unknown_caching_mode_warns_and_disables() {
        let parsed = parse("vertex_ai:\n  anthropic:\n    caching_mode: sometimes\n");
        assert_eq!(
            parsed.config.vertex_ai.unwrap().anthropic.mode,
            CachingMode::Off
        );
        assert!(parsed.warnings[0].contains("sometimes"));
    }

    #[test]
    fn a_provider_without_a_name_is_skipped_with_a_warning() {
        let parsed = parse("providers:\n  - models: [a]\n  - name: ollama\n    models: [llama3]\n");
        assert_eq!(parsed.config.providers.len(), 1);
        assert_eq!(parsed.config.providers[0].name, "ollama");
        assert_eq!(parsed.warnings.len(), 1);
    }

    #[test]
    fn team_mode_comes_from_the_remote_key_and_validates() {
        let parsed = parse("remote: https://team.example\n");
        assert_eq!(parsed.config.mode(), Mode::Team);

        let issues = parsed.config.validate();
        assert!(
            issues
                .iter()
                .any(|issue| issue.field == "audience" && issue.severity == Severity::Error)
        );
    }

    #[test]
    fn search_order_prefers_the_explicit_path_then_the_env_var() {
        let paths = Paths::new(
            [("HOME".to_owned(), "/home/dev".to_owned())],
            Platform::Linux,
        );

        let explicit = ConfigStore::with_explicit_path(paths.clone(), "/tmp/explicit.yaml");
        assert_eq!(
            explicit.resolve_path().unwrap(),
            Path::new("/tmp/explicit.yaml")
        );

        let from_env = Paths::new(
            [
                ("HOME".to_owned(), "/home/dev".to_owned()),
                ("CANDELA_CONFIG".to_owned(), "/tmp/env.yaml".to_owned()),
            ],
            Platform::Linux,
        );
        assert_eq!(
            ConfigStore::new(from_env).resolve_path().unwrap(),
            Path::new("/tmp/env.yaml")
        );
    }

    #[test]
    fn the_default_path_follows_the_platform() {
        let paths = Paths::new(
            [("HOME".to_owned(), "/home/dev".to_owned())],
            Platform::Linux,
        );
        assert_eq!(
            ConfigStore::new(paths).resolve_path().unwrap(),
            Path::new("/home/dev/.config/candela/config.yaml")
        );
    }

    #[test]
    fn a_saved_path_is_used_after_the_environment_and_before_the_default() {
        let paths = Paths::new(
            [("HOME".to_owned(), "/home/dev".to_owned())],
            Platform::Linux,
        );

        let saved = ConfigStore::with_preferred_path(paths.clone(), "/srv/team/candela.yaml");
        assert_eq!(
            saved.resolve_path().unwrap(),
            Path::new("/srv/team/candela.yaml")
        );
        assert_eq!(saved.origin(), ConfigOrigin::Saved);

        let explicit = ConfigStore::with_explicit_path(paths, "/tmp/from-cli.yaml");
        assert_eq!(
            explicit.resolve_path().unwrap(),
            Path::new("/tmp/from-cli.yaml")
        );
        assert_eq!(explicit.origin(), ConfigOrigin::Explicit);
    }

    #[test]
    fn the_environment_wins_over_a_saved_path() {
        let paths = Paths::new(
            [
                ("HOME".to_owned(), "/home/dev".to_owned()),
                ("CANDELA_CONFIG".to_owned(), "/tmp/env.yaml".to_owned()),
            ],
            Platform::Linux,
        );

        let store = ConfigStore::with_preferred_path(paths, "/srv/saved.yaml");
        assert_eq!(store.resolve_path().unwrap(), Path::new("/tmp/env.yaml"));
        assert_eq!(store.origin(), ConfigOrigin::Environment);
    }

    #[test]
    fn the_config_flag_is_read_in_both_spellings() {
        fn args(values: &[&str]) -> Vec<String> {
            values.iter().map(|value| (*value).to_owned()).collect()
        }

        assert_eq!(
            cli_config_path(args(&["--config", "/tmp/one.yaml"])),
            Some(PathBuf::from("/tmp/one.yaml"))
        );
        assert_eq!(
            cli_config_path(args(&["--config=/tmp/two.yaml", "--page", "settings"])),
            Some(PathBuf::from("/tmp/two.yaml"))
        );
        assert_eq!(cli_config_path(args(&["--config="])), None);
        assert_eq!(cli_config_path(args(&["--page", "settings"])), None);
        assert_eq!(
            cli_config_path(args(&["--config", "--page", "settings"])),
            None,
            "a following flag is not a path"
        );
    }

    #[test]
    fn saving_text_validates_it_before_writing_and_returns_warnings() {
        let dir = std::env::temp_dir().join("candela-config-save-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("service.yaml");

        let warnings = save_text(&file, "# a comment\nport: 9090\n").unwrap();
        assert!(warnings.is_empty());
        assert!(std::fs::read_to_string(&file).unwrap().contains("9090"));

        let error = save_text(&file, "- not\n- a mapping\n").unwrap_err();
        assert!(error.to_string().contains("not valid YAML"), "{error}");
        assert!(
            std::fs::read_to_string(&file).unwrap().contains("9090"),
            "an invalid draft must not replace the file"
        );
    }

    #[test]
    fn a_missing_file_reads_as_an_empty_editor() {
        assert_eq!(
            read_text(Path::new("/tmp/candela-does-not-exist-here.yaml")).unwrap(),
            ""
        );
    }

    #[test]
    fn a_missing_file_loads_defaults_marked_missing() {
        let paths = Paths::new(
            [("HOME".to_owned(), "/home/dev".to_owned())],
            Platform::Linux,
        );
        let store = ConfigStore::with_explicit_path(paths, "/tmp/candela-does-not-exist.yaml");

        let loaded = store.load().unwrap();
        assert_eq!(loaded.source, ConfigSource::Missing);
        assert!(!loaded.exists());
        assert_eq!(loaded.config, CandelaConfig::default());
        assert!(!store.exists());
    }

    #[test]
    fn a_parse_error_names_the_file() {
        let dir = std::env::temp_dir().join("candela-config-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("broken.yaml");
        std::fs::write(&file, "- not\n- a map\n").unwrap();

        let paths = Paths::new(Vec::new(), Platform::Linux);
        let store = ConfigStore::with_explicit_path(paths, &file);
        let error = store.load().unwrap_err();

        assert!(error.to_string().contains("broken.yaml"), "{error}");
        assert!(matches!(error, ConfigError::Parse { .. }));
    }

    #[test]
    fn sibling_keeps_the_directory_and_swaps_the_name() {
        assert_eq!(
            sibling(
                Path::new("/home/dev/.config/candela/config.yaml"),
                "crash.log"
            ),
            Path::new("/home/dev/.config/candela/crash.log")
        );
    }
}
