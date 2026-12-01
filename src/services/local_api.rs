//! The local proxy's plain-JSON endpoints.
//!
//! Solo mode does not speak Connect or protobuf at all: the sidecar exposes
//! `/_local/api/traces` over HTTP and that is the whole contract. Team mode is
//! a separate transport on top of this one.

use serde::Deserialize;

use crate::domain::dashboard::{TelemetryError, TelemetrySnapshot};
use crate::domain::usage::{SpanRecord, SpanStatus, TimeRange};
use jiff::Timestamp;

/// The sidecar's own ceiling for `/_local/api/traces`: it clamps `limit` to 200
/// and always answers from the last seven days (`traces_handler.go`). Asking
/// for more is wasted, so the client asks for exactly this and no longer
/// enforces a cap of its own.
pub const SIDECAR_MAX_SPANS: u16 = 200;

/// Seven days, the only window this endpoint serves.
pub const LOCAL_WINDOW_HOURS: i64 = 24 * 7;

/// Responses above this size are refused before parsing. 200 spans are a few
/// hundred kilobytes at most, so anything larger means the port is serving
/// something else.
const MAX_BODY_BYTES: u64 = 8 * 1024 * 1024;

const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone)]
pub struct LocalApi {
    agent: ureq::Agent,
    base_url: String,
}

impl LocalApi {
    pub fn new(port: u16) -> Self {
        Self::with_base_url(format!("http://localhost:{port}"))
    }

    pub fn with_base_url(base_url: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .build();
        Self {
            agent: config.into(),
            base_url: base_url.into(),
        }
    }

    pub fn fetch_spans(&self, limit: u16) -> Result<Vec<SpanRecord>, TelemetryError> {
        let url = format!("{}/_local/api/traces?limit={limit}", self.base_url);

        let response = self
            .agent
            .get(&url)
            .call()
            .map_err(|error| TelemetryError::Unreachable(unreachable_message(&error)))?;

        if let Some(length) = response
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            && length > MAX_BODY_BYTES
        {
            return Err(TelemetryError::Unreachable(format!(
                "response was {length} bytes, over the {MAX_BODY_BYTES} byte limit"
            )));
        }

        let body = response
            .into_body()
            .read_to_string()
            .map_err(|error| TelemetryError::Unreachable(error.to_string()))?;

        parse_spans(&body)
            .map(|parsed| parsed.spans)
            .map_err(TelemetryError::Unreachable)
    }
}

fn unreachable_message(error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(code) => format!("the proxy answered {code}"),
        ureq::Error::Timeout(_) => "the proxy did not answer within 5s".to_owned(),
        other => other.to_string(),
    }
}

#[derive(Debug, Default)]
pub struct ParsedSpans {
    pub spans: Vec<SpanRecord>,
    /// Entries the sidecar sent that could not be understood. Non-zero means a
    /// wire change, so it is reported instead of silently dropped.
    pub skipped: usize,
}

#[derive(Deserialize)]
struct TracesEnvelope {
    #[serde(default)]
    spans: Vec<SpanJson>,
}

#[derive(Deserialize)]
struct SpanJson {
    #[serde(default)]
    span_id: String,
    #[serde(default)]
    trace_id: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    input_tokens: i64,
    #[serde(default)]
    output_tokens: i64,
    #[serde(default)]
    total_tokens: i64,
    #[serde(default)]
    cost_usd: f64,
    #[serde(default)]
    duration_ms: f64,
    #[serde(default)]
    cache_read_tokens: i64,
    #[serde(default)]
    cache_creation_tokens: i64,
    #[serde(default)]
    status: String,
    #[serde(default)]
    timestamp: String,
    #[serde(default)]
    name: String,
}

fn tokens(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

pub fn parse_spans(body: &str) -> Result<ParsedSpans, String> {
    let envelope: TracesEnvelope =
        serde_json::from_str(body).map_err(|error| format!("unreadable trace payload: {error}"))?;

    let mut parsed = ParsedSpans::default();
    for raw in envelope.spans {
        let Ok(timestamp) = raw.timestamp.parse::<Timestamp>() else {
            parsed.skipped += 1;
            continue;
        };

        parsed.spans.push(SpanRecord {
            span_id: raw.span_id,
            trace_id: raw.trace_id,
            model: if raw.model.is_empty() {
                "unknown".to_owned()
            } else {
                raw.model
            },
            provider: if raw.provider.is_empty() {
                "local".to_owned()
            } else {
                raw.provider
            },
            input_tokens: tokens(raw.input_tokens),
            output_tokens: tokens(raw.output_tokens),
            total_tokens: tokens(raw.total_tokens),
            cost_usd: raw.cost_usd,
            duration_ms: raw.duration_ms,
            cache_read_tokens: tokens(raw.cache_read_tokens),
            cache_creation_tokens: tokens(raw.cache_creation_tokens),
            status: SpanStatus::parse(&raw.status),
            timestamp,
            name: raw.name,
            // The local endpoint sends no prompt or completion text.
            input_content: None,
            output_content: None,
        });
    }

    parsed
        .spans
        .sort_by_key(|span| std::cmp::Reverse(span.timestamp));

    Ok(parsed)
}

pub fn snapshot_from_spans(
    mut spans: Vec<SpanRecord>,
    range: TimeRange,
    now: Timestamp,
    team_mode: bool,
) -> TelemetrySnapshot {
    let start = range.start(now);
    spans.retain(|span| span.timestamp >= start);
    spans.sort_by_key(|span| std::cmp::Reverse(span.timestamp));

    let summary = crate::domain::usage::summarize_window(&spans, range, now);
    let models = crate::domain::usage::breakdown_by_model(&spans);

    TelemetrySnapshot {
        summary,
        models,
        spans,
        allowance: crate::domain::budget::Allowance::default(),
        team_mode,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    const PAYLOAD: &str = r#"{
      "spans": [
        {
          "span_id": "a1", "trace_id": "t1", "model": "claude-opus-4",
          "provider": "anthropic", "input_tokens": 120, "output_tokens": 80,
          "total_tokens": 200, "cost_usd": 0.012, "duration_ms": 850,
          "status": "ok", "timestamp": "2026-11-25T11:00:00Z", "name": "chat"
        },
        {
          "span_id": "a2", "trace_id": "t2", "model": "claude-opus-4",
          "provider": "anthropic", "input_tokens": 60, "output_tokens": 40,
          "total_tokens": 100, "cost_usd": 0.004, "duration_ms": 300,
          "status": "error", "timestamp": "2026-11-25T12:00:00Z", "name": "chat"
        }
      ],
      "count": 2
    }"#;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn serve_once(body: &'static str, content_type: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 2048];
                let _ = stream.read(&mut buffer);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        format!("http://127.0.0.1:{port}")
    }

    #[test]
    fn parses_the_sidecar_envelope_into_domain_spans() {
        let parsed = parse_spans(PAYLOAD).unwrap();

        assert_eq!(parsed.spans.len(), 2);
        assert_eq!(parsed.skipped, 0);
        // Newest first, so the table does not need its own sort.
        assert_eq!(parsed.spans[0].span_id, "a2");
        assert_eq!(parsed.spans[0].status, SpanStatus::Error);
        assert_eq!(parsed.spans[1].input_tokens, 120);
        assert_eq!(parsed.spans[1].cost_usd, 0.012);
        assert_eq!(parsed.spans[1].timestamp, at("2026-11-25T11:00:00Z"));
    }

    #[test]
    fn an_unparsable_timestamp_is_counted_not_guessed() {
        let parsed = parse_spans(
            r#"{"spans":[{"span_id":"x","timestamp":"yesterday"},{"span_id":"y","timestamp":"2026-11-25T00:00:00Z"}]}"#,
        )
        .unwrap();

        assert_eq!(parsed.spans.len(), 1);
        assert_eq!(parsed.skipped, 1);
    }

    #[test]
    fn missing_genai_fields_fall_back_to_placeholders() {
        let parsed = parse_spans(r#"{"spans":[{"timestamp":"2026-11-25T00:00:00Z"}]}"#).unwrap();
        let span = &parsed.spans[0];

        assert_eq!(span.model, "unknown");
        assert_eq!(span.provider, "local");
        assert_eq!(span.status, SpanStatus::Unset);
        assert_eq!(span.input_tokens, 0);
    }

    #[test]
    fn a_negative_token_count_does_not_wrap_around() {
        let parsed =
            parse_spans(r#"{"spans":[{"timestamp":"2026-11-25T00:00:00Z","input_tokens":-5}]}"#)
                .unwrap();
        assert_eq!(parsed.spans[0].input_tokens, 0);
    }

    #[test]
    fn a_body_that_is_not_the_envelope_reports_why() {
        let error = parse_spans("<html>not json</html>").unwrap_err();
        assert!(error.contains("unreadable trace payload"), "{error}");
    }

    #[test]
    fn fetches_and_parses_over_http() {
        let base = serve_once(PAYLOAD, "application/json");
        let spans = LocalApi::with_base_url(base).fetch_spans(50).unwrap();

        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].span_id, "a2");
    }

    #[test]
    fn a_refused_connection_is_unreachable_not_a_panic() {
        let error = LocalApi::with_base_url("http://127.0.0.1:1")
            .fetch_spans(50)
            .unwrap_err();
        assert!(matches!(error, TelemetryError::Unreachable(_)));
    }

    #[test]
    fn the_client_sends_the_limit_it_was_given() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 2048];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let _ = tx.send(String::from_utf8_lossy(&buffer[..read]).to_string());

                let body = r#"{"spans":[],"count":0}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });

        let base = format!("http://127.0.0.1:{port}");
        let _ = LocalApi::with_base_url(base).fetch_spans(500);

        let request = rx.recv().unwrap();
        assert!(
            request.contains("limit=500"),
            "the client must not clamp its own request: {request}"
        );
    }

    #[test]
    fn snapshot_drops_spans_outside_the_window() {
        let spans = parse_spans(
            r#"{"spans":[
                {"span_id":"old","timestamp":"2026-11-01T00:00:00Z"},
                {"span_id":"new","timestamp":"2026-11-25T00:00:00Z"}
            ]}"#,
        )
        .unwrap()
        .spans;

        let snapshot =
            snapshot_from_spans(spans, TimeRange::Last7d, at("2026-11-25T12:00:00Z"), false);

        assert_eq!(snapshot.spans.len(), 1);
        assert_eq!(snapshot.spans[0].span_id, "new");
        assert_eq!(snapshot.summary.total_calls, 1);
        assert_eq!(snapshot.models.len(), 1);
    }

    #[test]
    fn an_empty_result_is_an_empty_state_not_an_error() {
        let snapshot = snapshot_from_spans(
            Vec::new(),
            TimeRange::Today,
            at("2026-11-25T12:00:00Z"),
            false,
        );

        assert!(snapshot.spans.is_empty());
        assert_eq!(snapshot.summary.total_calls, 0);
        assert_eq!(snapshot.summary.avg_latency_ms, 0.0);
        assert!(snapshot.models.is_empty());
    }
}
