//! The Connect unary transport.
//!
//! Connect over HTTP is a POST with the encoded message as the body, so this is
//! a thin wrapper rather than a generated client. Generated stubs would drag in
//! an async runtime that the rest of the app does not have, and every request
//! this app makes is unary.
//!
//! Wire details that matter:
//! - `Content-Type: application/proto`
//! - `Connect-Protocol-Version: 1`
//! - a non-200 carries a JSON envelope with `code` and `message`

use buffa::Message;

const PROTOCOL_VERSION: &str = "1";
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcError {
    /// 401: the token is missing or expired.
    AuthExpired,
    /// 404 or 501: this server does not implement the method yet. Callers use it
    /// to fall back, so it is distinct from a failure.
    Unimplemented,
    /// Anything else, already sanitised for display.
    Failed {
        code: String,
        message: String,
    },
    Transport(String),
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthExpired => write!(f, "Session expired. Run `candela auth login`."),
            Self::Unimplemented => write!(f, "The server does not implement this method"),
            Self::Failed { code, message } => write!(f, "{code}: {message}"),
            Self::Transport(detail) => write!(f, "cannot reach the backend: {detail}"),
        }
    }
}

impl std::error::Error for RpcError {}

#[derive(Clone)]
pub struct ConnectClient {
    agent: ureq::Agent,
    base_url: String,
    bearer: Option<String>,
}

impl ConnectClient {
    pub fn new(port: u16) -> Self {
        Self::with_base_url(format!("http://localhost:{port}"))
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            // Error envelopes are JSON with a body worth reading, so a non-2xx
            // must come back as a response rather than an error.
            .http_status_as_error(false)
            .build();

        Self {
            agent: config.into(),
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            bearer: None,
        }
    }

    /// Routes through the local proxy, which attaches IAP auth for team mode,
    /// so no token is needed here. Kept for backends that want one directly.
    pub fn with_bearer(mut self, token: impl Into<String>) -> Self {
        self.bearer = Some(token.into());
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Calls `{package.Service}/{Method}`.
    pub fn unary<Req, Res>(
        &self,
        service: &str,
        method: &str,
        request: &Req,
    ) -> Result<Res, RpcError>
    where
        Req: Message,
        Res: Message,
    {
        let url = format!("{}/{service}/{method}", self.base_url);
        let body = request.encode_to_vec();

        let mut call = self
            .agent
            .post(&url)
            .header("Content-Type", "application/proto")
            .header("Connect-Protocol-Version", PROTOCOL_VERSION);

        if let Some(token) = &self.bearer {
            call = call.header("Authorization", &format!("Bearer {token}"));
        }

        let response = call
            .send(body)
            .map_err(|error| RpcError::Transport(error.to_string()))?;

        let status = response.status().as_u16();
        let bytes = response
            .into_body()
            .read_to_vec()
            .map_err(|error| RpcError::Transport(error.to_string()))?;

        if status != 200 {
            return Err(classify(status, &bytes));
        }

        Res::decode_from_slice(&bytes).map_err(|error| RpcError::Failed {
            code: "decode".to_owned(),
            message: error.to_string(),
        })
    }
}

/// Maps a Connect error envelope to a typed error.
fn classify(status: u16, body: &[u8]) -> RpcError {
    let (code, message) = parse_error_envelope(body);

    match status {
        401 => RpcError::AuthExpired,
        404 | 501 => RpcError::Unimplemented,
        400 if code.as_deref() == Some("unimplemented") => RpcError::Unimplemented,
        _ => RpcError::Failed {
            code: code.unwrap_or_else(|| format!("http {status}")),
            message: message.unwrap_or_else(|| String::from("(no message)")),
        },
    }
}

/// Connect error bodies are `{"code": "...", "message": "..."}`.
fn parse_error_envelope(body: &[u8]) -> (Option<String>, Option<String>) {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return (None, None);
    };

    let field = |name: &str| {
        value
            .get(name)
            .and_then(|value| value.as_str())
            .map(str::to_owned)
    };

    (field("code"), field("message"))
}

/// Trimmed model catalog client.
pub mod catalog {
    use super::{ConnectClient, RpcError};
    use crate::protos::candela::types::ModelCatalogEntry;
    use crate::protos::candela::v1::{
        DeleteModelCatalogEntryRequest, DeleteModelCatalogEntryResponse, ListModelCatalogRequest,
        ListModelCatalogResponse, UpdateModelCatalogEntryRequest, UpdateModelCatalogEntryResponse,
    };
    use buffa::MessageField;
    use buffa_types::google::protobuf::FieldMask;

    pub const SERVICE: &str = "candela.v1.ModelCatalogService";

    pub struct CatalogApi {
        client: ConnectClient,
    }

    impl CatalogApi {
        pub fn new(client: ConnectClient) -> Self {
            Self { client }
        }

        pub fn list(&self, include_disabled: bool) -> Result<ListModelCatalogResponse, RpcError> {
            self.client.unary(
                SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest {
                    include_disabled,
                    ..Default::default()
                },
            )
        }

        /// Toggles one field. An empty mask would rewrite every field, which is
        /// how a toggle silently wipes pricing the UI never showed.
        pub fn update(
            &self,
            entry: ModelCatalogEntry,
            fields: &[&str],
        ) -> Result<UpdateModelCatalogEntryResponse, RpcError> {
            self.client.unary(
                SERVICE,
                "UpdateModelCatalogEntry",
                &UpdateModelCatalogEntryRequest {
                    entry: MessageField::some(entry),
                    update_mask: MessageField::some(FieldMask {
                        paths: fields.iter().map(|field| (*field).to_owned()).collect(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
        }

        pub fn delete(
            &self,
            provider: &str,
            model_id: &str,
        ) -> Result<DeleteModelCatalogEntryResponse, RpcError> {
            self.client.unary(
                SERVICE,
                "DeleteModelCatalogEntry",
                &DeleteModelCatalogEntryRequest {
                    provider: provider.to_owned(),
                    model_id: model_id.to_owned(),
                    ..Default::default()
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use crate::protos::candela::v1::{ListModelCatalogRequest, ListModelCatalogResponse};

    /// Serves one canned response, recording the request head it received.
    fn serve_once(
        status: u16,
        content_type: &'static str,
        body: Vec<u8>,
    ) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                    if head.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&head).to_string());

                let mut response = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                response.extend_from_slice(&body);
                let _ = stream.write_all(&response);
            }
        });

        (format!("http://127.0.0.1:{port}"), rx)
    }

    #[test]
    fn a_unary_call_sends_the_connect_headers_and_decodes_the_reply() {
        let reply = ListModelCatalogResponse {
            source: "config".to_owned(),
            admin_editable: true,
            ..Default::default()
        };
        let (base, head) = serve_once(200, "application/proto", reply.encode_to_vec());

        let client = ConnectClient::with_base_url(base);
        let response: ListModelCatalogResponse = client
            .unary(
                catalog::SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest::default(),
            )
            .unwrap();

        assert_eq!(response.source, "config");
        assert!(response.admin_editable);

        let head = head.recv().unwrap();
        assert!(head.starts_with("POST /candela.v1.ModelCatalogService/ListModelCatalog"));
        assert!(
            head.to_lowercase()
                .contains("content-type: application/proto")
        );
        assert!(head.to_lowercase().contains("connect-protocol-version: 1"));
    }

    #[test]
    fn a_401_becomes_auth_expired() {
        let (base, _head) = serve_once(
            401,
            "application/json",
            br#"{"code":"unauthenticated","message":"token expired"}"#.to_vec(),
        );

        let error = ConnectClient::with_base_url(base)
            .unary::<_, ListModelCatalogResponse>(
                catalog::SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest::default(),
            )
            .unwrap_err();

        assert_eq!(error, RpcError::AuthExpired);
    }

    #[test]
    fn a_501_becomes_unimplemented_so_callers_can_fall_back() {
        let (base, _head) = serve_once(
            501,
            "application/json",
            br#"{"code":"unimplemented","message":"read-only catalog"}"#.to_vec(),
        );

        let error = ConnectClient::with_base_url(base)
            .unary::<_, ListModelCatalogResponse>(
                catalog::SERVICE,
                "UpdateModelCatalogEntry",
                &ListModelCatalogRequest::default(),
            )
            .unwrap_err();

        assert_eq!(error, RpcError::Unimplemented);
    }

    #[test]
    fn other_failures_keep_the_server_code_and_message() {
        let (base, _head) = serve_once(
            403,
            "application/json",
            br#"{"code":"permission_denied","message":"admin only"}"#.to_vec(),
        );

        let error = ConnectClient::with_base_url(base)
            .unary::<_, ListModelCatalogResponse>(
                catalog::SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest::default(),
            )
            .unwrap_err();

        assert_eq!(
            error,
            RpcError::Failed {
                code: "permission_denied".to_owned(),
                message: "admin only".to_owned()
            }
        );
    }

    #[test]
    fn a_refused_connection_is_a_transport_error() {
        let error = ConnectClient::with_base_url("http://127.0.0.1:1")
            .unary::<_, ListModelCatalogResponse>(
                catalog::SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest::default(),
            )
            .unwrap_err();

        assert!(matches!(error, RpcError::Transport(_)));
    }

    #[test]
    fn an_error_body_that_is_not_json_still_classifies() {
        let (base, _head) = serve_once(500, "text/plain", b"boom".to_vec());
        let error = ConnectClient::with_base_url(base)
            .unary::<_, ListModelCatalogResponse>(
                catalog::SERVICE,
                "ListModelCatalog",
                &ListModelCatalogRequest::default(),
            )
            .unwrap_err();

        assert!(matches!(error, RpcError::Failed { .. }));
        assert!(error.to_string().contains("http 500"), "{error}");
    }
}
