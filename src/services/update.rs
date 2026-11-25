//! Checking the releases feed for a newer version.
//!
//! The check reads one GitHub release and compares its tag with the running
//! version. A failed check is reported, never fatal: an app that refuses to open
//! because GitHub is unreachable is worse than an app that cannot tell you about
//! an update.

use jiff::Timestamp;

use crate::domain::update::{InstallChannel, UpdateStatus};
use crate::domain::version;
use crate::services::brew;

/// The public releases feed for this app.
pub const RELEASE_FEED: &str =
    "https://api.github.com/repos/candelahq/candela-desktop/releases/latest";

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// What one check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    pub status: UpdateStatus,
    /// The version the feed advertised, when it named one.
    pub latest: Option<String>,
    /// Why the check failed, for the UI to show instead of a bare "error".
    pub error: Option<String>,
}

/// Asks the feed whether `current` is behind.
pub fn check(feed: &str, current: &str) -> Check {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();

    let response = match agent
        .get(feed)
        .header("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(response) => response,
        Err(error) => {
            return Check {
                status: UpdateStatus::Error,
                latest: None,
                error: Some(error.to_string()),
            };
        }
    };

    let status_code = response.status().as_u16();
    let body = response.into_body().read_to_string().unwrap_or_default();

    if status_code != 200 {
        return Check {
            status: UpdateStatus::Error,
            latest: None,
            error: Some(format!("the release feed answered {status_code}")),
        };
    }

    match tag_from_json(&body) {
        Some(tag) => evaluate(&tag, current),
        None => Check {
            status: UpdateStatus::Error,
            latest: None,
            error: Some("the release feed carried no tag".to_owned()),
        },
    }
}

/// Compares an advertised tag with the running version.
pub fn evaluate(tag: &str, current: &str) -> Check {
    let latest = version::clean(tag);

    if version::is_newer(&latest, current) {
        Check {
            status: UpdateStatus::Available,
            latest: Some(latest),
            error: None,
        }
    } else {
        Check {
            status: UpdateStatus::UpToDate,
            latest: Some(latest),
            error: None,
        }
    }
}

/// Reads `tag_name` from a GitHub release payload.
pub fn tag_from_json(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value
        .get("tag_name")
        .and_then(|tag| tag.as_str())
        .filter(|tag| !tag.trim().is_empty())
        .map(str::to_owned)
}

/// The running version, as compiled in.
pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Upgrades the cask this app ships as. Blocking: run it off the UI thread.
pub fn upgrade_cask(paths: &crate::services::paths::Paths) -> Result<(), String> {
    brew::upgrade_cask(paths, crate::domain::update::CASK).map_err(|error| error.to_string())
}

/// How this copy was installed, from the running executable and the cask receipt.
///
/// The receipt matters because a cask copies the app out of the Caskroom, leaving
/// the path indistinguishable from a direct download.
pub fn install_channel() -> InstallChannel {
    let executable = std::env::current_exe().unwrap_or_default();
    crate::domain::update::detect_channel(&executable, brew::has_cask_receipt("candela-desktop"))
}

/// When this check ran, for a "checked 2m ago" line.
pub fn stamp() -> Timestamp {
    Timestamp::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve(status: u16, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        format!("http://127.0.0.1:{port}/latest")
    }

    #[test]
    fn a_newer_tag_is_reported_as_available() {
        let check = evaluate("v0.9.0", "0.8.2");

        assert_eq!(check.status, UpdateStatus::Available);
        assert_eq!(check.latest.as_deref(), Some("0.9.0"), "the v is stripped");
        assert_eq!(check.error, None);
    }

    #[test]
    fn the_same_version_is_up_to_date() {
        let check = evaluate("0.8.2", "0.8.2");
        assert_eq!(check.status, UpdateStatus::UpToDate);
        assert_eq!(check.error, None);
    }

    #[test]
    fn an_older_tag_never_offers_a_downgrade() {
        assert_eq!(evaluate("0.7.0", "0.8.2").status, UpdateStatus::UpToDate);
    }

    #[test]
    fn the_tag_is_read_from_a_release_payload() {
        let body = r#"{"tag_name":"v1.2.3","name":"Release","draft":false}"#;
        assert_eq!(tag_from_json(body).as_deref(), Some("v1.2.3"));
    }

    #[test]
    fn a_payload_without_a_tag_is_nothing() {
        assert_eq!(tag_from_json(r#"{"name":"x"}"#), None);
        assert_eq!(tag_from_json(r#"{"tag_name":""}"#), None);
        assert_eq!(tag_from_json("not json"), None);
    }

    #[test]
    fn a_real_feed_response_drives_the_verdict() {
        let url = serve(200, r#"{"tag_name":"v99.0.0"}"#);
        let check = check(&url, "0.9.0");

        assert_eq!(check.status, UpdateStatus::Available);
        assert_eq!(check.latest.as_deref(), Some("99.0.0"));
    }

    #[test]
    fn a_failing_feed_reports_the_reason_without_a_verdict() {
        let url = serve(503, "unavailable");
        let check = check(&url, "0.9.0");

        assert_eq!(check.status, UpdateStatus::Error);
        assert_eq!(check.latest, None);
        assert!(check.error.unwrap().contains("503"));
    }

    #[test]
    fn an_unreachable_feed_is_an_error_not_a_panic() {
        let check = check("http://127.0.0.1:1/latest", "0.9.0");
        assert_eq!(check.status, UpdateStatus::Error);
        assert!(check.error.is_some());
    }

    #[test]
    fn a_payload_with_no_tag_says_so() {
        let url = serve(200, r#"{"message":"Not Found"}"#);
        let check = check(&url, "0.9.0");

        assert_eq!(check.status, UpdateStatus::Error);
        assert!(check.error.unwrap().contains("no tag"));
    }

    #[test]
    fn the_compiled_version_is_semver_shaped() {
        // The check compares against this, so a non-semver value would make every
        // update look available or none at all.
        assert!(
            crate::domain::version::Version::parse(current_version()).is_some(),
            "CARGO_PKG_VERSION is {}",
            current_version()
        );
    }
}
