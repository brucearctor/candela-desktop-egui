//! Reading ADC credentials and refreshing access tokens.
//!
//! No `gcloud` subprocess: the ADC file for a user holds a client id, a client
//! secret and a refresh token, which is everything the OAuth2 token endpoint
//! needs. This is the same path the Go CLI takes.

use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Timestamp};

use crate::domain::auth::{AdcCredentials, AdcKind, CredentialOverride, Identity, TokenInfo};
use crate::services::paths::Paths;

/// Google's token endpoint. Overridable so tests can point at a local server.
pub const DEFAULT_TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";

const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Debug)]
pub enum AuthError {
    NoCredentials,
    /// The credential kind cannot refresh directly, or the file is missing a
    /// field the refresh needs.
    NotRefreshable(AdcKind),
    Io(String),
    BadResponse(String),
    /// The server answered, and refused.
    Rejected {
        status: u16,
        message: String,
    },
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCredentials => write!(
                f,
                "No ADC credentials. Run `candela auth login` to create them."
            ),
            Self::NotRefreshable(kind) => write!(
                f,
                "{} credentials cannot be refreshed with a refresh token",
                kind.label()
            ),
            Self::Io(detail) => write!(f, "{detail}"),
            Self::BadResponse(detail) => write!(f, "unreadable token response: {detail}"),
            Self::Rejected { status, message } => {
                write!(f, "the token endpoint answered {status}: {message}")
            }
        }
    }
}

impl std::error::Error for AuthError {}

/// Parses an ADC file's contents. Pure, so every credential shape is testable
/// without a file or a network.
pub fn parse_adc(path: &Path, contents: &str) -> Result<AdcCredentials, AuthError> {
    let value: serde_json::Value = serde_json::from_str(contents)
        .map_err(|error| AuthError::BadResponse(format!("ADC file is not JSON: {error}")))?;

    let field = |name: &str| {
        value
            .get(name)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };

    let kind = value
        .get("type")
        .and_then(|value| value.as_str())
        .map(AdcKind::parse)
        .unwrap_or(AdcKind::Unknown);

    Ok(AdcCredentials {
        path: path.to_path_buf(),
        kind,
        client_email: field("client_email"),
        quota_project: field("quota_project_id"),
        client_id: field("client_id"),
        client_secret: field("client_secret"),
        refresh_token: field("refresh_token"),
    })
}

/// Reads the ADC file at `path`. `Ok(None)` when the file does not exist: that
/// is a normal first run, not an error.
pub fn read_adc(path: &Path) -> Result<Option<AdcCredentials>, AuthError> {
    let contents = match std::fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(AuthError::Io(error.to_string())),
    };

    parse_adc(path, &contents).map(Some)
}

/// Decodes the `email` claim from a JWT id token.
///
/// The signature is not verified: this token came straight from Google over TLS
/// in the same response that issued the access token, and it is used for a label,
/// not for an authorization decision.
pub fn email_from_id_token(id_token: &str) -> Option<String> {
    let mut parts = id_token.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;

    let bytes = base64_decode_url(payload)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let email = value.get("email")?.as_str()?;

    (email.len() <= 254).then(|| email.to_owned())
}

/// base64url without padding, as JWT segments use.
fn base64_decode_url(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer: u32 = 0;
    let mut bits = 0u32;

    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let value = ALPHABET.iter().position(|candidate| *candidate == byte)? as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }

    Some(out)
}

/// Exchanges a refresh token for an access token.
pub fn refresh(
    adc: &AdcCredentials,
    endpoint: &str,
    now: Timestamp,
) -> Result<TokenInfo, AuthError> {
    if !adc.can_direct_refresh() {
        return Err(AuthError::NotRefreshable(adc.kind));
    }

    let client_id = adc.client_id.as_deref().unwrap_or_default();
    let client_secret = adc.client_secret.as_deref().unwrap_or_default();
    let refresh_token = adc.refresh_token.as_deref().unwrap_or_default();

    let config = ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .http_status_as_error(false)
        .build();
    let agent: ureq::Agent = config.into();

    let response = agent
        .post(endpoint)
        .send_form([
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .map_err(|error| AuthError::Io(error.to_string()))?;

    let status = response.status().as_u16();
    let body = response
        .into_body()
        .read_to_string()
        .map_err(|error| AuthError::Io(error.to_string()))?;

    if status != 200 {
        let message = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|value| {
                value
                    .get("error_description")
                    .or_else(|| value.get("error"))
                    .and_then(|value| value.as_str())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| body.trim().chars().take(160).collect());

        return Err(AuthError::Rejected { status, message });
    }

    let value: serde_json::Value =
        serde_json::from_str(&body).map_err(|error| AuthError::BadResponse(error.to_string()))?;

    let access_token = value
        .get("access_token")
        .and_then(|value| value.as_str())
        .ok_or_else(|| AuthError::BadResponse("no access_token in the response".to_owned()))?
        .to_owned();

    // Google returns 3599 seconds, not 3600. Defaulting to an hour is what the
    // Flutter app did and is safe: the skew window covers the difference.
    let expires_in = value
        .get("expires_in")
        .and_then(|value| value.as_i64())
        .unwrap_or(3_600);

    let email = value
        .get("id_token")
        .and_then(|value| value.as_str())
        .and_then(email_from_id_token);

    Ok(TokenInfo {
        access_token,
        expires_at: now + SignedDuration::from_secs(expires_in),
        email,
    })
}

/// Detects `GOOGLE_APPLICATION_CREDENTIALS` pointing away from the default file.
pub fn detect_override(paths: &Paths) -> Option<CredentialOverride> {
    let configured = paths.env_var("GOOGLE_APPLICATION_CREDENTIALS")?;
    let configured = PathBuf::from(configured);

    let default = paths.adc_credential_path().ok();
    if default.as_deref() == Some(configured.as_path()) {
        return None;
    }

    Some(CredentialOverride { path: configured })
}

/// Holds the current token so a page render never triggers a network call.
pub struct AuthService {
    paths: Paths,
    endpoint: String,
    token: Option<TokenInfo>,
}

impl AuthService {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            endpoint: DEFAULT_TOKEN_ENDPOINT.to_owned(),
            token: None,
        }
    }

    pub fn with_endpoint(paths: Paths, endpoint: impl Into<String>) -> Self {
        Self {
            paths,
            endpoint: endpoint.into(),
            token: None,
        }
    }

    pub fn read_credentials(&self) -> Result<Option<AdcCredentials>, AuthError> {
        let path = self
            .paths
            .adc_credential_path()
            .map_err(|error| AuthError::Io(error.to_string()))?;
        read_adc(&path)
    }

    /// Returns a usable token, refreshing only when the cached one is about to
    /// expire. Blocking: callers run it off the UI thread.
    pub fn token(&mut self, now: Timestamp) -> Result<TokenInfo, AuthError> {
        if let Some(token) = &self.token
            && token.is_valid(now)
        {
            return Ok(token.clone());
        }

        let adc = self.read_credentials()?.ok_or(AuthError::NoCredentials)?;
        let token = refresh(&adc, &self.endpoint, now)?;
        self.token = Some(token.clone());
        Ok(token)
    }

    pub fn cached(&self) -> Option<&TokenInfo> {
        self.token.as_ref()
    }

    pub fn identity(&self) -> Identity {
        Identity {
            adc: self.read_credentials().ok().flatten(),
            token: self.token.clone(),
            override_path: detect_override(&self.paths),
        }
    }

    pub fn with_token(mut self, token: TokenInfo) -> Self {
        self.token = Some(token);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    const USER_ADC: &str = r#"{
        "type": "authorized_user",
        "client_id": "123.apps.googleusercontent.com",
        "client_secret": "secret-value",
        "refresh_token": "1//refresh",
        "account": "dev@example.com"
    }"#;

    /// Serves one token response, returning the request body it received.
    fn serve_token(status: u16, body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                // Read the head, then exactly the declared body: the client may
                // write the two in separate syscalls.
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                    if head.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }

                let head_text = String::from_utf8_lossy(&head).to_string();
                let length = head_text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);

                let mut request_body = vec![0u8; length];
                if length > 0 {
                    let _ = stream.read_exact(&mut request_body);
                }

                let request = format!("{head_text}{}", String::from_utf8_lossy(&request_body));
                let _ = tx.send(request);

                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });

        (format!("http://127.0.0.1:{port}/token"), rx)
    }

    #[test]
    fn a_user_credential_parses_into_the_fields_a_refresh_needs() {
        let adc = parse_adc(Path::new("/tmp/adc.json"), USER_ADC).unwrap();

        assert_eq!(adc.kind, AdcKind::AuthorizedUser);
        assert_eq!(
            adc.client_id.as_deref(),
            Some("123.apps.googleusercontent.com")
        );
        assert_eq!(adc.refresh_token.as_deref(), Some("1//refresh"));
        assert!(adc.can_direct_refresh());
    }

    #[test]
    fn a_service_account_file_parses_but_cannot_direct_refresh() {
        let json = r#"{"type":"service_account","client_email":"sa@proj.iam.gserviceaccount.com"}"#;
        let adc = parse_adc(Path::new("/tmp/sa.json"), json).unwrap();

        assert_eq!(adc.kind, AdcKind::ServiceAccount);
        assert_eq!(adc.account(), Some("sa@proj.iam.gserviceaccount.com"));
        assert!(!adc.can_direct_refresh());
        assert_eq!(
            adc.kind.label(),
            "Service Account",
            "the label names the kind a reader sees"
        );
    }

    #[test]
    fn empty_strings_are_treated_as_absent() {
        let json = r#"{"type":"authorized_user","client_id":"","refresh_token":"r"}"#;
        let adc = parse_adc(Path::new("/tmp/adc.json"), json).unwrap();

        assert_eq!(adc.client_id, None, "an empty id is not an id");
        assert!(!adc.can_direct_refresh());
    }

    #[test]
    fn a_file_that_is_not_json_is_reported_not_ignored() {
        let error = parse_adc(Path::new("/tmp/adc.json"), "<html>").unwrap_err();
        assert!(error.to_string().contains("not JSON"), "{error}");
    }

    #[test]
    fn a_missing_file_is_a_normal_first_run() {
        let path = std::env::temp_dir().join("candela-auth-tests/absent.json");
        assert_eq!(read_adc(&path).unwrap(), None);
    }

    #[test]
    fn the_email_claim_is_read_from_the_id_token() {
        let payload = r#"{"email":"dev@example.com","sub":"1"}"#;
        let encoded = base64_url(payload.as_bytes());
        let token = format!("header.{encoded}.signature");

        assert_eq!(
            email_from_id_token(&token).as_deref(),
            Some("dev@example.com")
        );
        assert_eq!(email_from_id_token("not-a-jwt"), None);
        assert_eq!(email_from_id_token("a.!!!.c"), None);
    }

    fn base64_url(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();

        for chunk in bytes.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let value = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            let chars = chunk.len() + 1;

            for index in 0..chars {
                let shift = 18 - index * 6;
                out.push(ALPHABET[((value >> shift) & 0x3f) as usize] as char);
            }
        }

        out
    }

    #[test]
    fn refreshing_posts_the_four_form_fields_google_expects() {
        let (endpoint, request) =
            serve_token(200, r#"{"access_token":"ya29.new","expires_in":3599}"#);

        let adc = parse_adc(Path::new("/tmp/adc.json"), USER_ADC).unwrap();
        let now = at("2026-11-25T12:00:00Z");
        let token = refresh(&adc, &endpoint, now).unwrap();

        assert_eq!(token.access_token, "ya29.new");
        assert_eq!(token.expires_at, at("2026-11-25T12:59:59Z"));

        let request = request.recv().unwrap().to_lowercase();
        assert!(request.contains("content-type: application/x-www-form-urlencoded"));
        assert!(request.contains("grant_type=refresh_token"));
        assert!(request.contains("client_id=123.apps.googleusercontent.com"));
        assert!(
            request.contains("refresh_token=1%2f%2frefresh")
                || request.contains("refresh_token=1//refresh")
        );
    }

    #[test]
    fn an_id_token_in_the_response_names_the_account() {
        let payload = base64_url(br#"{"email":"dev@example.com"}"#);
        let body = format!(
            r#"{{"access_token":"ya29.new","expires_in":3600,"id_token":"h.{payload}.s"}}"#
        );
        let (endpoint, _request) = serve_token(200, Box::leak(body.into_boxed_str()));

        let adc = parse_adc(Path::new("/tmp/adc.json"), USER_ADC).unwrap();
        let token = refresh(&adc, &endpoint, at("2026-11-25T12:00:00Z")).unwrap();

        assert_eq!(token.email.as_deref(), Some("dev@example.com"));
    }

    #[test]
    fn a_refused_refresh_keeps_the_server_reason() {
        let (endpoint, _request) = serve_token(
            400,
            r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#,
        );

        let adc = parse_adc(Path::new("/tmp/adc.json"), USER_ADC).unwrap();
        let error = refresh(&adc, &endpoint, at("2026-11-25T12:00:00Z")).unwrap_err();

        let text = error.to_string();
        assert!(text.contains("400"), "{text}");
        assert!(text.contains("expired or revoked"), "{text}");
    }

    #[test]
    fn a_service_account_refresh_fails_before_any_request() {
        let adc = parse_adc(
            Path::new("/tmp/sa.json"),
            r#"{"type":"service_account","client_email":"sa@proj.iam"}"#,
        )
        .unwrap();

        let error =
            refresh(&adc, "http://127.0.0.1:1/token", at("2026-11-25T12:00:00Z")).unwrap_err();
        assert!(matches!(
            error,
            AuthError::NotRefreshable(AdcKind::ServiceAccount)
        ));
    }

    #[test]
    fn a_cached_token_is_reused_until_it_is_about_to_expire() {
        let paths = Paths::new(
            std::env::vars(),
            crate::services::paths::Platform::current(),
        );
        let token = TokenInfo {
            access_token: "cached".into(),
            expires_at: at("2026-11-25T13:00:00Z"),
            email: None,
        };
        let mut service =
            AuthService::with_endpoint(paths, "http://127.0.0.1:1/token").with_token(token);

        // No server is listening on port 1: a refresh attempt would fail.
        assert_eq!(
            service
                .token(at("2026-11-25T12:00:00Z"))
                .unwrap()
                .access_token,
            "cached"
        );
        assert!(service.token(at("2026-11-25T12:59:30Z")).is_err());
    }

    #[test]
    fn missing_credentials_say_which_command_creates_them() {
        let paths = Paths::new(
            [("HOME".to_owned(), "/nonexistent-home".to_owned())],
            crate::services::paths::Platform::Linux,
        );
        let mut service = AuthService::new(paths);

        let error = service.token(at("2026-11-25T12:00:00Z")).unwrap_err();
        assert!(matches!(error, AuthError::NoCredentials));
        assert!(error.to_string().contains("candela auth login"), "{error}");
    }

    #[test]
    fn an_override_is_reported_only_when_it_differs_from_the_default() {
        let default_path = "/home/dev/.config/gcloud/application_default_credentials.json";

        let same = Paths::new(
            [
                ("HOME".to_owned(), "/home/dev".to_owned()),
                (
                    "GOOGLE_APPLICATION_CREDENTIALS".to_owned(),
                    default_path.to_owned(),
                ),
            ],
            crate::services::paths::Platform::Linux,
        );
        assert_eq!(detect_override(&same), None);

        let different = Paths::new(
            [
                ("HOME".to_owned(), "/home/dev".to_owned()),
                (
                    "GOOGLE_APPLICATION_CREDENTIALS".to_owned(),
                    "/tmp/other.json".to_owned(),
                ),
            ],
            crate::services::paths::Platform::Linux,
        );
        assert_eq!(
            detect_override(&different),
            Some(CredentialOverride {
                path: PathBuf::from("/tmp/other.json")
            })
        );
    }
}
