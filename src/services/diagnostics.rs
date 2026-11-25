//! The checks behind the Diagnostics page.
//!
//! Every check answers one question a user can act on, and reports the reason
//! rather than a bare red dot. The sequence is deliberately ordered from "is the
//! app even pointed at a proxy" to "can the providers it names be reached".

use std::io::Read;
use std::path::Path;

use crate::domain::config::CandelaConfig;
use crate::domain::diagnostics::DiagnosticEntry;
use crate::services::config::{ConfigStore, LoadedConfig};
use crate::services::paths::Paths;

/// Timeout for the connectivity probes. A check that hangs is worse than one
/// that fails: the page would never finish.
const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

pub struct Report {
    pub entries: Vec<DiagnosticEntry>,
    pub config: Option<LoadedConfig>,
}

/// Runs every check. Blocking: the caller runs this off the UI thread.
pub fn run() -> Report {
    let paths = Paths::from_env();
    let mut entries = Vec::new();

    let store = ConfigStore::new(paths.clone());
    let loaded = store.load();

    let config = match &loaded {
        Ok(loaded) => {
            if loaded.exists() {
                entries.push(DiagnosticEntry::pass(
                    "Config file",
                    loaded.path.display().to_string(),
                ));
            } else {
                entries.push(DiagnosticEntry::warn(
                    "Config file",
                    format!("no file at {} — defaults in use", loaded.path.display()),
                ));
            }
            Some(loaded.clone())
        }
        Err(error) => {
            entries.push(DiagnosticEntry::fail("Config file", error.to_string()));
            None
        }
    };

    if let Some(loaded) = &config {
        let issues = loaded.config.validate();
        if issues.is_empty() {
            entries.push(DiagnosticEntry::pass("Config validation", "no problems"));
        }
        for issue in issues {
            let detail = format!("{} ({})", issue.message, issue.field);
            entries.push(match issue.severity {
                crate::domain::config::Severity::Error => {
                    DiagnosticEntry::fail("Config validation", detail)
                }
                crate::domain::config::Severity::Warning => {
                    DiagnosticEntry::warn("Config validation", detail)
                }
            });
        }

        for warning in &loaded.warnings {
            entries.push(DiagnosticEntry::warn("Config parse", warning.clone()));
        }

        entries.push(proxy_check(&loaded.config));
        entries.extend(provider_checks(&loaded.config, &paths));
    }

    entries.push(cli_check(&paths));
    entries.push(adc_check(&paths));

    Report { entries, config }
}

/// Is anything answering on the proxy port, and does it serve traces?
fn proxy_check(config: &CandelaConfig) -> DiagnosticEntry {
    let url = format!("{}/_local/api/traces?limit=1", config.local_base_url());

    match http_get(&url) {
        Ok((200, _body)) => {
            DiagnosticEntry::pass("Local proxy", format!("answering on port {}", config.port))
        }
        Ok((code, body)) => DiagnosticEntry::fail(
            "Local proxy",
            format!(
                "port {} answered {code}: {}",
                config.port,
                truncate(body.trim(), 120)
            ),
        ),
        Err(error) => DiagnosticEntry::fail(
            "Local proxy",
            format!(
                "nothing on port {} ({error}). Start it with `candela start`.",
                config.port
            ),
        ),
    }
}

/// Local runtimes the config names, probed on their own ports.
fn provider_checks(config: &CandelaConfig, _paths: &Paths) -> Vec<DiagnosticEntry> {
    let mut entries = Vec::new();

    for provider in &config.providers {
        let probe = match provider.name.as_str() {
            "ollama" => Some(("Ollama", "http://127.0.0.1:11434/api/tags".to_owned())),
            "lmstudio" => Some((
                "LM Studio",
                format!("http://127.0.0.1:{}/v1/models", config.lm_studio_port),
            )),
            "vllm" => Some(("vLLM", "http://127.0.0.1:8000/v1/models".to_owned())),
            // Cloud providers are reached through the proxy, and verifying them
            // needs credentials this check does not carry.
            _ => None,
        };

        let Some((label, url)) = probe else {
            entries.push(DiagnosticEntry::info(
                format!("Provider {}", provider.name),
                "reached through the proxy; no local probe",
            ));
            continue;
        };

        entries.push(match http_get(&url) {
            Ok((200, _)) => DiagnosticEntry::pass(label, format!("healthy at {url}")),
            Ok((code, _)) => DiagnosticEntry::warn(label, format!("{url} answered {code}")),
            Err(_) => DiagnosticEntry::info(label, format!("not running at {url}")),
        });
    }

    entries
}

/// Is the CLI this app drives actually installed?
fn cli_check(paths: &Paths) -> DiagnosticEntry {
    let Some(path_var) = std::env::var_os("PATH") else {
        return DiagnosticEntry::fail("Candela CLI", "PATH is not set");
    };

    let extras = paths.extra_cli_paths().unwrap_or_default();
    let mut candidates: Vec<std::path::PathBuf> = std::env::split_paths(&path_var).collect();
    candidates.extend(extras);

    for dir in candidates {
        let candidate = dir.join("candela");
        if candidate.is_file() {
            return DiagnosticEntry::pass("Candela CLI", candidate.display().to_string());
        }
    }

    DiagnosticEntry::fail(
        "Candela CLI",
        "not found on PATH or in the usual install locations",
    )
}

/// Application Default Credentials, which the CLI and this app both read.
fn adc_check(paths: &Paths) -> DiagnosticEntry {
    let Ok(path) = paths.adc_credential_path() else {
        return DiagnosticEntry::warn("ADC credentials", "cannot resolve the credentials path");
    };

    if !path.is_file() {
        return DiagnosticEntry::warn(
            "ADC credentials",
            format!("no file at {}. Run `candela auth login`.", path.display()),
        );
    }

    match std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
    {
        Some(value) => {
            let kind = value
                .get("type")
                .and_then(|value| value.as_str())
                .unwrap_or("unknown");
            let identity = value
                .get("client_email")
                .or_else(|| value.get("account"))
                .and_then(|value| value.as_str())
                .unwrap_or("identity not recorded");

            DiagnosticEntry::pass("ADC credentials", format!("{kind} · {identity}"))
        }
        None => DiagnosticEntry::fail(
            "ADC credentials",
            format!("{} is not readable JSON", path.display()),
        ),
    }
}

fn http_get(url: &str) -> Result<(u16, String), String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(PROBE_TIMEOUT))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();

    let response = agent.get(url).call().map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let mut body = String::new();
    let _ = response
        .into_body()
        .as_reader()
        .take(4_096)
        .read_to_string(&mut body);

    Ok((status, body))
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(limit).collect();
    out.push('…');
    out
}

/// Parses an ADC file's identity fields. Pure, so the shape is testable without
/// credentials on disk.
pub fn adc_identity(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    let kind = value.get("type").and_then(|value| value.as_str())?;
    let identity = value
        .get("client_email")
        .or_else(|| value.get("account"))
        .and_then(|value| value.as_str())
        .unwrap_or("identity not recorded");

    Some(format!("{kind} · {identity}"))
}

/// True when a path looks like an existing regular file.
pub fn file_exists(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diagnostics::CheckStatus;

    #[test]
    fn adc_identity_reads_authorized_user_files() {
        let json = r#"{"type":"authorized_user","account":"dev@example.com","refresh_token":"x"}"#;
        assert_eq!(
            adc_identity(json).unwrap(),
            "authorized_user · dev@example.com"
        );
    }

    #[test]
    fn adc_identity_reads_service_account_files() {
        let json = r#"{"type":"service_account","client_email":"sa@proj.iam.gserviceaccount.com"}"#;
        assert_eq!(
            adc_identity(json).unwrap(),
            "service_account · sa@proj.iam.gserviceaccount.com"
        );
    }

    #[test]
    fn adc_identity_reports_missing_identity_without_failing() {
        let json = r#"{"type":"external_account"}"#;
        assert_eq!(
            adc_identity(json).unwrap(),
            "external_account · identity not recorded"
        );
    }

    #[test]
    fn adc_identity_rejects_non_json() {
        assert_eq!(adc_identity("<html>"), None);
        assert_eq!(adc_identity("{}"), None);
    }

    /// Runs the whole sequence on this machine. The statuses depend on what is
    /// installed, so the assertions are about structure: every check reports
    /// once, and every non-passing check explains itself.
    #[test]
    fn a_full_run_always_reports_a_proxy_verdict_and_explains_failures() {
        let report = run();

        assert!(!report.entries.is_empty());
        assert_eq!(
            report
                .entries
                .iter()
                .filter(|entry| entry.label == "Local proxy")
                .count(),
            1,
            "the proxy is checked exactly once"
        );

        for entry in &report.entries {
            if entry.status != CheckStatus::Pass {
                assert!(
                    entry
                        .detail
                        .as_deref()
                        .is_some_and(|detail| !detail.is_empty()),
                    "{:?} has no explanation",
                    entry.label
                );
            }
        }
    }

    #[test]
    fn long_details_are_truncated_on_a_char_boundary() {
        let text = "é".repeat(10);
        let out = truncate(&text, 4);
        assert_eq!(out.chars().count(), 5);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn a_failed_probe_names_the_port_and_the_fix() {
        use crate::domain::diagnostics::CheckStatus;
        let config = CandelaConfig {
            port: 1,
            ..CandelaConfig::default()
        };
        let entry = proxy_check(&config);

        assert_eq!(entry.status, CheckStatus::Fail);
        let detail = entry.detail.unwrap();
        assert!(detail.contains("port 1"), "{detail}");
        assert!(detail.contains("candela start"), "{detail}");
    }
}
