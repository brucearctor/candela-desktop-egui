//! `~/.config/candela/config.yaml` as a value, plus the validation rules that
//! decide whether the CLI next to us is going to work.
//!
//! Parsing is not here: the service layer owns the YAML and turns it into these
//! values, so every rule below is testable without a file on disk.

/// Which backend the app talks to. Derived from the config, never stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Local proxy only, local model runtimes.
    #[default]
    Solo,
    /// Local proxy, but calling cloud providers.
    SoloCloud,
    /// Remote team backend.
    Team,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Solo => "Solo",
            Self::SoloCloud => "Solo + Cloud",
            Self::Team => "Team",
        }
    }

    pub fn is_team(self) -> bool {
        matches!(self, Self::Team)
    }
}

/// How Anthropic prompt caching is applied by the proxy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CachingMode {
    #[default]
    Off,
    Auto,
    /// Cache system prompts only.
    SystemOnly,
}

impl CachingMode {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Off => "off",
            Self::Auto => "auto",
            Self::SystemOnly => "system-only",
        }
    }

    /// Accepts the current string form and the legacy boolean form.
    pub fn parse_str(raw: &str) -> Self {
        match raw {
            "auto" => Self::Auto,
            "system-only" => Self::SystemOnly,
            _ => Self::Off,
        }
    }
}

impl From<bool> for CachingMode {
    fn from(enabled: bool) -> Self {
        if enabled { Self::Auto } else { Self::Off }
    }
}

/// Anthropic cache lifetime.
///
/// [`CacheTtl::Other`] exists so a value this build does not know survives a
/// read/write round trip instead of being silently rewritten to `5m`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CacheTtl {
    #[default]
    FiveMinutes,
    OneHour,
    Other(&'static str),
}

impl CacheTtl {
    pub fn as_str(&self) -> &str {
        match self {
            Self::FiveMinutes => "5m",
            Self::OneHour => "1h",
            Self::Other(raw) => raw,
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw {
            "5m" => Self::FiveMinutes,
            "1h" => Self::OneHour,
            other => Self::Other(Box::leak(other.to_owned().into_boxed_str())),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderConfig {
    pub name: String,
    pub models: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnthropicCache {
    pub mode: CachingMode,
    pub ttl: CacheTtl,
}

impl Default for AnthropicCache {
    fn default() -> Self {
        Self {
            mode: CachingMode::Off,
            ttl: CacheTtl::FiveMinutes,
        }
    }
}

/// GCP settings for the solo-cloud providers.
///
/// Anthropic caching lives under `anthropic`, which is where the CLI reads it
/// today. Older builds wrote `prompt_caching`, `caching_mode` and `cache_ttl`
/// directly on `vertex_ai`; the parser accepts those, reports them as moved,
/// and every write targets the nested keys only.
#[derive(Clone, Debug, PartialEq)]
pub struct VertexAi {
    pub project: Option<String>,
    pub region: Option<String>,
    pub anthropic: AnthropicCache,
}

impl VertexAi {
    pub fn effective_region(&self) -> &str {
        self.region.as_deref().unwrap_or("us-central1")
    }

    pub fn caching_enabled(&self) -> bool {
        self.anthropic.mode != CachingMode::Off
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelPricing {
    pub provider: String,
    pub model: String,
    pub input_per_million: f64,
    pub output_per_million: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pricing {
    pub models: Vec<ModelPricing>,
}

impl Pricing {
    pub fn find(&self, provider: &str, model: &str) -> Option<&ModelPricing> {
        self.models
            .iter()
            .find(|entry| entry.provider == provider && entry.model == model)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Optimizations {
    pub semantic_cache: bool,
    pub context_compression: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    Error,
}

/// A problem with the config, addressed to the field that caused it so the UI
/// can point at the line instead of describing the problem in prose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigIssue {
    pub severity: Severity,
    pub message: String,
    pub field: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CandelaConfig {
    pub config_version: i64,
    pub remote: Option<String>,
    pub audience: Option<String>,
    pub iap_service_account: Option<String>,
    pub port: u16,
    pub lm_studio_port: u16,
    pub providers: Vec<ProviderConfig>,
    pub vertex_ai: Option<VertexAi>,
    pub pricing: Option<Pricing>,
    pub optimizations: Option<Optimizations>,
    pub auto_start_proxy: bool,
}

impl Default for CandelaConfig {
    fn default() -> Self {
        Self {
            config_version: 0,
            remote: None,
            audience: None,
            iap_service_account: None,
            port: 8181,
            lm_studio_port: 1234,
            providers: Vec::new(),
            vertex_ai: None,
            pricing: None,
            optimizations: None,
            auto_start_proxy: true,
        }
    }
}

/// Providers that need GCP credentials, and therefore a `vertex_ai.project`
/// when the app is running in a solo mode.
const CLOUD_PROVIDERS: [&str; 3] = ["google", "anthropic", "gemini"];

impl CandelaConfig {
    /// Mode is a function of the config, not a field in it. Deriving it means a
    /// config edited by hand cannot disagree with the UI.
    pub fn mode(&self) -> Mode {
        if self
            .remote
            .as_deref()
            .is_some_and(|remote| !remote.is_empty())
        {
            Mode::Team
        } else if self.providers.is_empty() {
            Mode::Solo
        } else {
            Mode::SoloCloud
        }
    }

    pub fn has_cloud_provider(&self) -> bool {
        self.providers
            .iter()
            .any(|provider| CLOUD_PROVIDERS.contains(&provider.name.as_str()))
    }

    /// The base URL of the proxy this app talks to.
    pub fn local_base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Structural validation. Returns every issue rather than the first, so the
    /// settings page can show the whole picture at once.
    pub fn validate(&self) -> Vec<ConfigIssue> {
        let mut issues = Vec::new();
        let mode = self.mode();

        if mode.is_team() {
            if self.audience.as_deref().unwrap_or("").is_empty() {
                issues.push(ConfigIssue {
                    severity: Severity::Error,
                    message: "`audience` is required when `remote` is set".into(),
                    field: "audience",
                });
            }
            if self.iap_service_account.as_deref().unwrap_or("").is_empty() {
                issues.push(ConfigIssue {
                    severity: Severity::Warning,
                    message: "`iap_service_account` not set — team auth may fail".into(),
                    field: "iap_service_account",
                });
            }
            // The remote backend owns GCP credentials, so local project checks
            // do not apply.
            return issues;
        }

        if !self.has_cloud_provider() {
            return issues;
        }

        let project = self
            .vertex_ai
            .as_ref()
            .and_then(|vertex| vertex.project.as_deref())
            .unwrap_or("");

        if project.is_empty() {
            issues.push(ConfigIssue {
                severity: Severity::Error,
                message: "`vertex_ai.project` is required for cloud providers".into(),
                field: "vertex_ai.project",
            });
        }

        if self
            .vertex_ai
            .as_ref()
            .and_then(|vertex| vertex.region.as_deref())
            .unwrap_or("")
            .is_empty()
        {
            issues.push(ConfigIssue {
                severity: Severity::Warning,
                message: "`vertex_ai.region` not set — defaulting to us-central1".into(),
                field: "vertex_ai.region",
            });
        }

        issues
    }

    pub fn has_errors(&self) -> bool {
        self.validate()
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_providers(names: &[&str]) -> CandelaConfig {
        CandelaConfig {
            providers: names
                .iter()
                .map(|name| ProviderConfig {
                    name: (*name).to_owned(),
                    models: Vec::new(),
                })
                .collect(),
            ..CandelaConfig::default()
        }
    }

    #[test]
    fn mode_is_derived_from_remote_then_providers() {
        assert_eq!(CandelaConfig::default().mode(), Mode::Solo);
        assert_eq!(with_providers(&["ollama"]).mode(), Mode::SoloCloud);
        assert_eq!(
            CandelaConfig {
                remote: Some("https://team.example".into()),
                ..with_providers(&["google"])
            }
            .mode(),
            Mode::Team
        );
        assert_eq!(
            CandelaConfig {
                remote: Some(String::new()),
                ..CandelaConfig::default()
            }
            .mode(),
            Mode::Solo
        );
    }

    #[test]
    fn team_mode_requires_audience_and_warns_about_service_account() {
        let issues = CandelaConfig {
            remote: Some("https://team.example".into()),
            ..CandelaConfig::default()
        }
        .validate();

        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[0].field, "audience");
        assert_eq!(issues[1].severity, Severity::Warning);
        assert_eq!(issues[1].field, "iap_service_account");
    }

    #[test]
    fn team_mode_skips_local_project_checks() {
        let issues = CandelaConfig {
            remote: Some("https://team.example".into()),
            audience: Some("aud".into()),
            iap_service_account: Some("sa@example.iam".into()),
            ..with_providers(&["anthropic"])
        }
        .validate();

        assert!(issues.is_empty());
    }

    #[test]
    fn solo_cloud_needs_project_and_warns_about_region() {
        let issues = with_providers(&["anthropic"]).validate();

        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].field, "vertex_ai.project");
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[1].field, "vertex_ai.region");
        assert_eq!(issues[1].severity, Severity::Warning);
    }

    #[test]
    fn local_providers_need_no_project() {
        let issues = with_providers(&["ollama", "vllm"]).validate();
        assert!(issues.is_empty());
    }

    #[test]
    fn project_present_keeps_region_warning_only() {
        let config = CandelaConfig {
            vertex_ai: Some(VertexAi {
                project: Some("my-project".into()),
                region: None,
                anthropic: AnthropicCache {
                    mode: CachingMode::Auto,
                    ttl: CacheTtl::FiveMinutes,
                },
            }),
            ..with_providers(&["google"])
        };

        let issues = config.validate();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(config.has_cloud_provider());
        assert!(!config.has_errors());
    }

    #[test]
    fn caching_accepts_legacy_booleans() {
        assert_eq!(CachingMode::from(true), CachingMode::Auto);
        assert_eq!(CachingMode::from(false), CachingMode::Off);
        assert_eq!(
            CachingMode::parse_str("system-only"),
            CachingMode::SystemOnly
        );
        assert_eq!(CachingMode::parse_str("nonsense"), CachingMode::Off);
    }

    #[test]
    fn unknown_cache_ttl_round_trips_instead_of_becoming_five_minutes() {
        let ttl = CacheTtl::parse("15m");
        assert_eq!(ttl, CacheTtl::Other("15m"));
        assert_eq!(ttl.as_str(), "15m");
        assert_eq!(CacheTtl::parse("1h"), CacheTtl::OneHour);
    }

    #[test]
    fn effective_region_defaults_without_losing_the_explicit_value() {
        let vertex = VertexAi {
            project: None,
            region: Some("europe-west4".into()),
            anthropic: AnthropicCache {
                mode: CachingMode::Off,
                ttl: CacheTtl::OneHour,
            },
        };
        assert_eq!(vertex.effective_region(), "europe-west4");
        assert!(!vertex.caching_enabled());

        let bare = VertexAi {
            region: None,
            ..vertex
        };
        assert_eq!(bare.effective_region(), "us-central1");
    }

    #[test]
    fn local_base_url_follows_the_configured_port() {
        assert_eq!(
            CandelaConfig::default().local_base_url(),
            "http://127.0.0.1:8181"
        );
        assert_eq!(
            CandelaConfig {
                port: 9090,
                ..CandelaConfig::default()
            }
            .local_base_url(),
            "http://127.0.0.1:9090"
        );
    }
}
