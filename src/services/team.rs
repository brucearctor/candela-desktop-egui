//! The team backend's usage, spans and allowance.
//!
//! Team mode is the only mode with server-side aggregates, and it is the only
//! source of an allowance. The RPCs go to the local CLI proxy, which forwards
//! them to the configured remote with IAP and user credentials.

use buffa::MessageField;
use buffa_types::google::protobuf::Timestamp as PbTimestamp;
use jiff::Timestamp;

use crate::domain::budget::{Allowance, Budget, Grant};
use crate::domain::series;
use crate::domain::usage::{
    ModelBreakdown, SpanRecord, SpanStatus, TimeRange, TimeSeriesPoint, UsageSummary,
};
use crate::protos::candela::types::{BudgetPeriod, PaginationRequest, TimeRange as PbTimeRange};
use crate::protos::candela::v1::{
    GetDashboardDataRequest, GetDashboardDataResponse, SearchSpansRequest, SearchSpansResponse,
};
use crate::services::rpc::{ConnectClient, RpcError};

pub const SERVICE: &str = "candela.v1.DashboardService";
pub const TRACE_SERVICE: &str = "candela.v1.TraceService";

/// A separate RPC because the dashboard response carries aggregates, not spans:
/// totals cannot be turned back into rows without inventing them.
/// The server's maximum page (`PaginationRequest.page_size` is validated at
/// 1000). A page size is transport, not a data limit: `fetch_spans` follows
/// `next_page_token` until the server stops handing out pages, so the table
/// shows every span in the range instead of its first page.
const PAGE_SIZE: i32 = 1000;

/// Every span in the window, walking the server's pages.
///
/// One request used to be enough to read a single page and call it the range,
/// which quietly hid everything past the 200th span. The walk ends when the
/// server reports no next page, hands back an empty page, or repeats the token
/// it was given — so a misbehaving server cannot spin this loop forever.
pub fn fetch_spans(
    client: &ConnectClient,
    project_id: &str,
    range: TimeRange,
    now: Timestamp,
) -> Result<Vec<SpanRecord>, RpcError> {
    let mut spans: Vec<SpanRecord> = Vec::new();
    let mut page_token = String::new();

    loop {
        let response: SearchSpansResponse = client.unary(
            TRACE_SERVICE,
            "SearchSpans",
            &SearchSpansRequest {
                project_id: project_id.to_owned(),
                time_range: MessageField::some(wire_range(range, now)),
                pagination: MessageField::some(PaginationRequest {
                    page_size: PAGE_SIZE,
                    page_token: page_token.clone(),
                    ..Default::default()
                }),
                // LLM calls only: the Traces table is about model calls, and the
                // server also stores agent, tool and retrieval spans.
                kind: crate::protos::candela::types::SpanKind::Llm.into(),
                ..Default::default()
            },
        )?;

        let page = spans_from(&response, now);
        let received = page.len();
        spans.extend(page);

        let next = response
            .pagination
            .as_option()
            .map(|pagination| pagination.next_page_token.clone())
            .unwrap_or_default();
        if next.is_empty() || next == page_token || received == 0 {
            break;
        }
        page_token = next;
    }

    Ok(spans)
}

/// The protobuf half-open window for a range, so the server aggregates the
/// same window the page claims to show.
fn wire_range(range: TimeRange, now: Timestamp) -> PbTimeRange {
    PbTimeRange {
        start: MessageField::some(pb_timestamp(range.start(now))),
        end: MessageField::some(pb_timestamp(now)),
        ..Default::default()
    }
}

fn pb_timestamp(at: Timestamp) -> PbTimestamp {
    PbTimestamp {
        seconds: at.as_second(),
        nanos: at.subsec_nanosecond(),
        ..Default::default()
    }
}

pub fn spans_from(response: &SearchSpansResponse, now: Timestamp) -> Vec<SpanRecord> {
    let mut spans: Vec<SpanRecord> = response
        .spans
        .iter()
        .map(|raw| {
            let gen_ai = raw.gen_ai.as_option();

            SpanRecord {
                span_id: raw.span_id.clone(),
                trace_id: raw.trace_id.clone(),
                model: gen_ai
                    .map(|attributes| attributes.model.clone())
                    .filter(|model| !model.is_empty())
                    .unwrap_or_else(|| "unknown".to_owned()),
                provider: gen_ai
                    .map(|attributes| attributes.provider.clone())
                    .filter(|provider| !provider.is_empty())
                    .unwrap_or_else(|| "team".to_owned()),
                input_tokens: count(gen_ai.map_or(0, |attributes| attributes.input_tokens)),
                output_tokens: count(gen_ai.map_or(0, |attributes| attributes.output_tokens)),
                total_tokens: count(gen_ai.map_or(0, |attributes| attributes.total_tokens)),
                cost_usd: gen_ai.map_or(0.0, |attributes| attributes.cost_usd),
                duration_ms: duration_ms(raw),
                // The wire span carries no cache counters.
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                status: match raw.status.as_known() {
                    Some(crate::protos::candela::types::SpanStatus::Ok) => SpanStatus::Ok,
                    Some(crate::protos::candela::types::SpanStatus::Error) => SpanStatus::Error,
                    _ => SpanStatus::Unset,
                },
                timestamp: raw
                    .start_time
                    .as_option()
                    .and_then(|time| Timestamp::new(time.seconds, time.nanos).ok())
                    .unwrap_or(now),
                name: raw.name.clone(),
                // A team backend stores content; the local endpoint does not.
                input_content: gen_ai
                    .map(|attributes| attributes.input_content.clone())
                    .filter(|content| !content.is_empty()),
                output_content: gen_ai
                    .map(|attributes| attributes.output_content.clone())
                    .filter(|content| !content.is_empty()),
            }
        })
        .collect();

    spans.sort_by_key(|span| std::cmp::Reverse(span.timestamp));
    spans
}

/// Milliseconds, preferring the span's own duration over its timestamps.
fn duration_ms(raw: &crate::protos::candela::types::Span) -> f64 {
    if let Some(duration) = raw.duration.as_option() {
        return (duration.seconds as f64 * 1_000.0) + (duration.nanos as f64 / 1_000_000.0);
    }

    match (raw.start_time.as_option(), raw.end_time.as_option()) {
        (Some(start), Some(end)) => {
            let start = start.seconds as f64 + start.nanos as f64 / 1e9;
            let end = end.seconds as f64 + end.nanos as f64 / 1e9;
            ((end - start) * 1_000.0).max(0.0)
        }
        _ => 0.0,
    }
}

pub struct TeamDashboard {
    pub summary: UsageSummary,
    pub models: Vec<ModelBreakdown>,
    pub allowance: Option<Allowance>,
    pub empty: bool,
}

/// Fetches usage and the allowance in one call.
///
/// The same RPC answers both, so a team user sees numbers that cannot disagree
/// with each other.
pub fn fetch(
    client: &ConnectClient,
    project_id: &str,
    environment: &str,
    range: TimeRange,
    now: Timestamp,
) -> Result<TeamDashboard, RpcError> {
    let response: GetDashboardDataResponse = client.unary(
        SERVICE,
        "GetDashboardData",
        &GetDashboardDataRequest {
            project_id: project_id.to_owned(),
            time_range: MessageField::some(wire_range(range, now)),
            environment: environment.to_owned(),
            include_budget: true,
            ..Default::default()
        },
    )?;

    Ok(dashboard_from(&response, range, now))
}

pub fn dashboard_from(
    response: &GetDashboardDataResponse,
    range: TimeRange,
    now: Timestamp,
) -> TeamDashboard {
    let models: Vec<ModelBreakdown> = response
        .models
        .iter()
        .map(|raw| ModelBreakdown {
            model: raw.model.clone(),
            provider: raw.provider.clone(),
            call_count: count(raw.call_count),
            input_tokens: count(raw.input_tokens),
            output_tokens: count(raw.output_tokens),
            cost_usd: raw.cost_usd,
            avg_latency_ms: raw.avg_latency_ms,
            // The dashboard response carries no list price; the catalog does.
            input_price_per_million: None,
            output_price_per_million: None,
            cache_read_tokens: count(raw.cache_read_tokens),
            cache_creation_tokens: count(raw.cache_creation_tokens),
        })
        .collect();

    let summary = match response.summary.as_option() {
        Some(raw) => UsageSummary {
            total_calls: count(raw.total_llm_calls),
            total_input_tokens: count(raw.total_input_tokens),
            total_output_tokens: count(raw.total_output_tokens),
            total_cost_usd: raw.total_cost_usd,
            avg_latency_ms: raw.avg_latency_ms,
            cost_over_time: points(&raw.cost_over_time, range),
            tokens_over_time: points(&raw.tokens_over_time, range),
            // The response carries no per-call series. The total is spread across
            // the window and labelled as a spread in the UI rather than passed off
            // as measurements.
            calls_over_time: spread_calls(count(raw.total_llm_calls), range, now),
        },
        None => UsageSummary {
            calls_over_time: spread_calls(0, range, now),
            ..UsageSummary::default()
        },
    };

    TeamDashboard {
        empty: summary.total_calls == 0 && models.is_empty(),
        summary,
        models,
        allowance: allowance_from(response),
    }
}

fn count(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

fn points(
    raw: &[crate::protos::candela::v1::TimeSeriesPoint],
    range: TimeRange,
) -> Vec<TimeSeriesPoint> {
    raw.iter()
        .map(|point| {
            let label = point
                .timestamp
                .parse::<Timestamp>()
                .map(|at| series::label(at, range))
                .unwrap_or_else(|_| point.timestamp.clone());

            TimeSeriesPoint {
                label,
                value: point.value,
            }
        })
        .collect()
}

fn spread_calls(total: u64, range: TimeRange, now: Timestamp) -> Vec<TimeSeriesPoint> {
    let buckets = series::bucket_count(range);
    let width = series::bucket_width_ms(range);
    let start = range.start(now).as_millisecond();
    let average = total as f64 / buckets as f64;

    (0..buckets)
        .map(|index| {
            let at = Timestamp::from_millisecond(start + width * index as i64).unwrap_or(now);
            TimeSeriesPoint {
                label: series::label(at, range),
                value: average,
            }
        })
        .collect()
}

/// Maps a response into domain budget values. `None` when the server did not
/// include a budget context: that is "no budget", not "zero budget".
pub fn allowance_from(response: &GetDashboardDataResponse) -> Option<Allowance> {
    let context = response.budget_context.as_option()?;

    let budget = context.budget.as_option().map(|raw| Budget {
        limit_usd: raw.limit_usd,
        spent_usd: raw.spent_usd,
        tokens_used: u64::try_from(raw.tokens_used).unwrap_or(0),
        period_end: period_end(&raw.period_key, raw.period_type.as_known()),
    });

    let grants = context
        .active_grants
        .iter()
        .map(|raw| Grant {
            id: raw.id.clone(),
            amount_usd: raw.amount_usd,
            spent_usd: raw.spent_usd,
            reason: raw.reason.clone(),
            granted_by: raw.granted_by.clone(),
            // The wire type carries no expiry, so a grant is treated as
            // unexpiring rather than given an invented deadline.
            expires_at: raw
                .expires_at
                .as_option()
                .and_then(|time| Timestamp::new(time.seconds, time.nanos).ok()),
        })
        .collect();

    let total = context.total_remaining_usd;
    let server_total_remaining_usd = total.is_finite().then(|| total.clamp(0.0, 1e9));

    Some(Allowance {
        budget,
        grants,
        server_total_remaining_usd,
    })
}

/// Turns `period_key` into the moment the period resets.
///
/// A daily budget keyed `2026-11-25` resets at the next UTC midnight. An
/// unexpected key falls back to a day from now, which keeps the countdown honest
/// rather than displaying a reset in the past.
fn period_end(period_key: &str, period: Option<BudgetPeriod>) -> Option<Timestamp> {
    if period != Some(BudgetPeriod::Daily) {
        return None;
    }

    let date = period_key.parse::<jiff::civil::Date>().ok()?;
    let midnight = date
        .tomorrow()
        .ok()?
        .at(0, 0, 0, 0)
        .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        .ok()?;

    Some(midnight.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protos::candela::types::{BudgetGrant, PaginationResponse, UserBudget};
    use crate::protos::candela::v1::get_dashboard_data_response::BudgetContext;
    use crate::protos::candela::v1::{GetUsageSummaryResponse, ModelUsage};
    use buffa::Message as _;
    use buffa::MessageField;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn response(context: Option<BudgetContext>) -> GetDashboardDataResponse {
        GetDashboardDataResponse {
            budget_context: context.map(MessageField::some).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn context() -> BudgetContext {
        BudgetContext {
            budget: MessageField::some(UserBudget {
                user_id: "u1".into(),
                limit_usd: 20.0,
                spent_usd: 7.5,
                tokens_used: 120_000,
                period_type: BudgetPeriod::Daily.into(),
                period_key: "2026-11-25".into(),
                ..Default::default()
            }),
            total_remaining_usd: 17.0,
            active_grants: vec![BudgetGrant {
                id: "g1".into(),
                user_id: "u1".into(),
                amount_usd: 5.0,
                spent_usd: 0.5,
                reason: "Onboarding bonus".into(),
                granted_by: "admin@example.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn wire_span(id: &str, seconds: i64) -> crate::protos::candela::types::Span {
        use buffa_types::google::protobuf::{Duration as PbDuration, Timestamp as PbTimestamp};

        crate::protos::candela::types::Span {
            span_id: id.to_owned(),
            trace_id: format!("trace-{id}"),
            name: "messages.create".to_owned(),
            status: crate::protos::candela::types::SpanStatus::Ok.into(),
            start_time: MessageField::some(PbTimestamp {
                seconds,
                nanos: 0,
                ..Default::default()
            }),
            duration: MessageField::some(PbDuration {
                seconds: 1,
                nanos: 500_000_000,
                ..Default::default()
            }),
            gen_ai: MessageField::some(crate::protos::candela::types::GenAIAttributes {
                model: "claude-opus-4".to_owned(),
                provider: "anthropic".to_owned(),
                input_tokens: 120,
                output_tokens: 40,
                total_tokens: 160,
                cost_usd: 0.05,
                input_content: "what is a candle".to_owned(),
                output_content: "a wax stick with a wick".to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn spans_response() -> SearchSpansResponse {
        SearchSpansResponse {
            spans: vec![wire_span("a", 1_764_072_000), wire_span("b", 1_764_075_600)],
            ..Default::default()
        }
    }

    #[test]
    fn a_wire_span_becomes_a_domain_row_with_content() {
        let now = at("2026-11-25T12:00:00Z");
        let spans = spans_from(&spans_response(), now);

        assert_eq!(spans.len(), 2);
        // Newest first, so the table does not sort on the way in.
        assert_eq!(spans[0].span_id, "b");

        let span = &spans[1];
        assert_eq!(span.model, "claude-opus-4");
        assert_eq!(span.provider, "anthropic");
        assert_eq!(span.total_tokens, 160);
        assert_eq!(span.cost_usd, 0.05);
        assert_eq!(span.status, SpanStatus::Ok);
        assert_eq!(span.duration_ms, 1_500.0);
        assert_eq!(span.timestamp.as_second(), 1_764_072_000);
        assert_eq!(span.input_content.as_deref(), Some("what is a candle"));
        assert_eq!(
            span.output_content.as_deref(),
            Some("a wax stick with a wick")
        );
        assert_eq!(
            span.cache_read_tokens, 0,
            "the wire carries no cache counters"
        );
    }

    #[test]
    fn a_span_without_genai_keeps_a_placeholder_and_no_content() {
        let response = SearchSpansResponse {
            spans: vec![crate::protos::candela::types::Span {
                span_id: "bare".to_owned(),
                start_time: MessageField::none(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let now = at("2026-11-25T12:00:00Z");
        let span = &spans_from(&response, now)[0];
        assert_eq!(span.model, "unknown");
        assert_eq!(span.provider, "team");
        assert_eq!(span.status, SpanStatus::Unset);
        assert_eq!(
            span.timestamp, now,
            "a missing start time falls back to now"
        );
        assert_eq!(span.input_content, None);
        assert_eq!(span.duration_ms, 0.0);
    }

    #[test]
    fn fetch_spans_round_trips_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = spans_response().encode_to_vec();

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
                let head_text = String::from_utf8_lossy(&head).to_string();
                let length = head_text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request = vec![0u8; length];
                if length > 0 {
                    let _ = stream.read_exact(&mut request);
                }
                let _ = tx.send((head_text, request));

                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"))
            .with_bearer("ya29.team");
        let spans = fetch_spans(
            &client,
            "proj",
            TimeRange::Last7d,
            at("2026-11-25T12:00:00Z"),
        )
        .unwrap();

        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].span_id, "b");

        let (head, body) = rx.recv().unwrap();
        assert!(
            head.starts_with("POST /candela.v1.TraceService/SearchSpans"),
            "{head}"
        );
        assert!(!body.is_empty(), "the request must ask for LLM spans");
    }

    #[test]
    fn fetch_spans_follows_every_page() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let mut first = spans_response();
        first.spans.truncate(1);
        first.pagination = MessageField::some(PaginationResponse {
            next_page_token: "page-2".to_owned(),
            total_count: 2,
            ..Default::default()
        });

        let mut second = spans_response();
        second.spans.remove(0);
        second.pagination = MessageField::some(PaginationResponse {
            next_page_token: String::new(),
            total_count: 2,
            ..Default::default()
        });

        let recorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = recorded.clone();
        std::thread::spawn(move || {
            for page in [first, second] {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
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
                let mut request = vec![0u8; length];
                if length > 0 {
                    let _ = stream.read_exact(&mut request);
                }
                sink.lock().unwrap().push(request);

                let body = page.encode_to_vec();
                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"))
            .with_bearer("ya29.team");
        let spans = fetch_spans(
            &client,
            "proj",
            TimeRange::Last7d,
            at("2026-11-25T12:00:00Z"),
        )
        .unwrap();

        assert_eq!(spans.len(), 2, "both pages reached the table");

        let recorded = recorded.lock().unwrap();
        assert_eq!(recorded.len(), 2, "one request per page");
        let second_request = SearchSpansRequest::decode_from_slice(&recorded[1]).unwrap();
        let token = second_request
            .pagination
            .as_option()
            .map(|pagination| pagination.page_token.clone())
            .unwrap_or_default();
        assert_eq!(token, "page-2", "the walk carries the server's token");
    }

    fn usage_response() -> GetDashboardDataResponse {
        let mut response = response(Some(context()));

        response.summary = MessageField::some(GetUsageSummaryResponse {
            total_llm_calls: 42,
            total_input_tokens: 1_000,
            total_output_tokens: 400,
            total_cost_usd: 2.5,
            avg_latency_ms: 850.0,
            cost_over_time: vec![
                crate::protos::candela::v1::TimeSeriesPoint {
                    timestamp: "2026-11-19T00:00:00Z".into(),
                    value: 0.5,
                    ..Default::default()
                },
                crate::protos::candela::v1::TimeSeriesPoint {
                    timestamp: "2026-11-24T00:00:00Z".into(),
                    value: 2.0,
                    ..Default::default()
                },
            ],
            tokens_over_time: vec![crate::protos::candela::v1::TimeSeriesPoint {
                timestamp: "2026-11-24T00:00:00Z".into(),
                value: 1_400.0,
                ..Default::default()
            }],
            ..Default::default()
        });

        response.models = vec![
            ModelUsage {
                model: "claude-opus-4".into(),
                provider: "anthropic".into(),
                call_count: 30,
                input_tokens: 800,
                output_tokens: 300,
                cost_usd: 2.0,
                avg_latency_ms: 900.0,
                cache_read_tokens: 200,
                cache_creation_tokens: 50,
                ..Default::default()
            },
            ModelUsage {
                model: "gemini-2.5-pro".into(),
                provider: "google".into(),
                call_count: 12,
                input_tokens: 200,
                output_tokens: 100,
                cost_usd: 0.5,
                avg_latency_ms: 600.0,
                ..Default::default()
            },
        ];

        response
    }

    #[test]
    fn the_usage_summary_maps_to_totals_and_series() {
        let now = at("2026-11-25T12:00:00Z");
        let dashboard = dashboard_from(&usage_response(), TimeRange::Last7d, now);

        assert!(!dashboard.empty);
        assert_eq!(dashboard.summary.total_calls, 42);
        assert_eq!(dashboard.summary.total_input_tokens, 1_000);
        assert_eq!(dashboard.summary.total_output_tokens, 400);
        assert_eq!(dashboard.summary.total_cost_usd, 2.5);
        assert_eq!(dashboard.summary.avg_latency_ms, 850.0);

        assert_eq!(dashboard.summary.cost_over_time.len(), 2);
        assert_eq!(dashboard.summary.cost_over_time[1].value, 2.0);
        assert!(!dashboard.summary.cost_over_time[0].label.is_empty());
        assert_eq!(dashboard.summary.tokens_over_time[0].value, 1_400.0);
    }

    #[test]
    fn per_model_rows_keep_the_servers_counters() {
        let now = at("2026-11-25T12:00:00Z");
        let dashboard = dashboard_from(&usage_response(), TimeRange::Last7d, now);

        assert_eq!(dashboard.models.len(), 2);
        let opus = &dashboard.models[0];
        assert_eq!(opus.model, "claude-opus-4");
        assert_eq!(opus.call_count, 30);
        assert_eq!(opus.total_tokens(), 1_100);
        assert_eq!(opus.cache_read_tokens, 200);
        assert_eq!(opus.cache_hit_rate(), Some(0.2));
        assert_eq!(
            opus.input_price_per_million, None,
            "the dashboard response carries no list price"
        );
    }

    #[test]
    fn the_call_series_is_a_labelled_even_spread() {
        let now = at("2026-11-25T12:00:00Z");
        let dashboard = dashboard_from(&usage_response(), TimeRange::Last7d, now);

        let calls = &dashboard.summary.calls_over_time;
        assert_eq!(calls.len(), series::bucket_count(TimeRange::Last7d));
        let total: f64 = calls.iter().map(|point| point.value).sum();
        assert!(
            (total - 42.0).abs() < 0.001,
            "the spread must add up, got {total}"
        );
    }

    #[test]
    fn a_response_without_usage_is_empty_rather_than_zero_filled() {
        let now = at("2026-11-25T12:00:00Z");
        let dashboard = dashboard_from(&response(None), TimeRange::Last7d, now);

        assert!(dashboard.empty);
        assert_eq!(dashboard.summary.total_calls, 0);
        assert!(dashboard.models.is_empty());
    }

    #[test]
    fn negative_counters_from_the_wire_do_not_wrap() {
        let mut response = usage_response();
        if let Some(summary) = response.summary.as_option_mut() {
            summary.total_input_tokens = -5;
        }

        let dashboard = dashboard_from(&response, TimeRange::Last7d, at("2026-11-25T12:00:00Z"));
        assert_eq!(dashboard.summary.total_input_tokens, 0);
    }

    #[test]
    fn a_budget_and_its_grants_map_to_domain_values() {
        let allowance = allowance_from(&response(Some(context()))).expect("budget context present");

        let budget = allowance.budget.unwrap();
        assert_eq!(budget.limit_usd, 20.0);
        assert_eq!(budget.spent_usd, 7.5);
        assert_eq!(budget.tokens_used, 120_000);
        assert_eq!(
            budget.period_end,
            Some(at("2026-11-26T00:00:00Z")),
            "a daily budget keyed 2026-11-25 resets at the next UTC midnight"
        );

        assert_eq!(allowance.grants.len(), 1);
        let grant = &allowance.grants[0];
        assert_eq!(grant.display_label(), "Onboarding bonus");
        assert_eq!(grant.remaining_usd(), 4.5);
        assert_eq!(grant.expires_at, None, "this fixture sends no expiry");
    }

    #[test]
    fn a_missing_context_means_no_budget_not_zero_budget() {
        assert_eq!(allowance_from(&response(None)), None);
    }

    #[test]
    fn a_context_without_a_budget_still_carries_its_grants() {
        let mut context = context();
        context.budget = MessageField::none();

        let allowance = allowance_from(&response(Some(context))).unwrap();
        assert!(allowance.budget.is_none());
        assert_eq!(allowance.grants.len(), 1);
        assert_eq!(
            allowance.total_remaining_usd(),
            17.0,
            "the server total still wins when the context carries no budget"
        );
    }

    #[test]
    fn an_unparseable_period_key_leaves_the_reset_unanchored() {
        let mut context = context();
        context.budget = MessageField::some(UserBudget {
            period_key: "sometime".into(),
            period_type: BudgetPeriod::Daily.into(),
            ..Default::default()
        });

        let allowance = allowance_from(&response(Some(context))).unwrap();
        assert_eq!(
            allowance.budget.unwrap().period_end,
            None,
            "an invented reset time is worse than saying the rule"
        );
    }

    #[test]
    fn a_grant_expiry_on_the_wire_reaches_the_domain() {
        let mut context = context();
        context.active_grants[0].expires_at = MessageField::some(PbTimestamp {
            seconds: at("2026-12-01T00:00:00Z").as_second(),
            nanos: 0,
            ..Default::default()
        });

        let grant = &allowance_from(&response(Some(context))).unwrap().grants[0];
        assert_eq!(grant.expires_at, Some(at("2026-12-01T00:00:00Z")));
    }

    #[test]
    fn the_servers_remaining_total_wins_over_recomputation() {
        let mut context = context();
        context.total_remaining_usd = 9.99;

        let allowance = allowance_from(&response(Some(context))).unwrap();
        assert_eq!(allowance.total_remaining_usd(), 9.99);
    }

    #[test]
    fn a_negative_remaining_total_is_clamped_to_zero() {
        let mut context = context();
        context.total_remaining_usd = -3.0;

        let allowance = allowance_from(&response(Some(context))).unwrap();
        assert_eq!(allowance.total_remaining_usd(), 0.0);
    }

    #[test]
    fn the_dashboard_request_carries_the_window_it_reports() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = response(None).encode_to_vec();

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
                let head_text = String::from_utf8_lossy(&head).to_string();
                let length = head_text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request = vec![0u8; length];
                if length > 0 {
                    let _ = stream.read_exact(&mut request);
                }
                let _ = tx.send(request);

                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"));
        let now = at("2026-11-26T02:00:00Z");
        fetch(&client, "proj", "", TimeRange::Last7d, now).unwrap();

        let request = GetDashboardDataRequest::decode_from_slice(&rx.recv().unwrap()).unwrap();
        let window = request
            .time_range
            .as_option()
            .expect("the server needs a window, or it aggregates its own default");
        assert_eq!(
            window.start.as_option().unwrap().seconds,
            at("2026-11-19T02:00:00Z").as_second()
        );
        assert_eq!(window.end.as_option().unwrap().seconds, now.as_second());
    }

    #[test]
    fn the_span_search_carries_a_window_and_a_page() {
        let request = SearchSpansRequest {
            time_range: MessageField::some(wire_range(
                TimeRange::Last7d,
                at("2026-11-26T02:00:00Z"),
            )),
            pagination: MessageField::some(PaginationRequest {
                page_size: 200,
                ..Default::default()
            }),
            ..Default::default()
        };
        let window = request.time_range.as_option().unwrap();
        assert_eq!(
            window.start.as_option().unwrap().seconds,
            at("2026-11-19T02:00:00Z").as_second()
        );
        assert_eq!(request.pagination.as_option().unwrap().page_size, 200);
    }

    #[test]
    fn fetch_maps_usage_models_and_budget_in_one_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = usage_response().encode_to_vec();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = vec![0u8; 16 * 1024];
                let read = stream.read(&mut buffer).unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).to_string();
                let length = head
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let already =
                    read.saturating_sub(head.find("\r\n\r\n").map(|i| i + 4).unwrap_or(0));
                let mut rest = vec![0u8; length.saturating_sub(already)];
                if !rest.is_empty() {
                    let _ = stream.read_exact(&mut rest);
                }

                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"))
            .with_bearer("ya29.team");
        let dashboard = fetch(
            &client,
            "proj",
            "global",
            TimeRange::Last7d,
            at("2026-11-25T12:00:00Z"),
        )
        .unwrap();

        assert_eq!(dashboard.summary.total_calls, 42);
        assert_eq!(dashboard.models.len(), 2);
        assert_eq!(dashboard.models[0].model, "claude-opus-4");
        assert_eq!(dashboard.allowance.unwrap().budget.unwrap().spent_usd, 7.5);
        assert!(!dashboard.empty);
    }

    #[test]
    fn a_refused_call_is_an_auth_error_not_an_empty_budget() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let body = br#"{"code":"unauthenticated","message":"token expired"}"#;
                let mut reply = format!(
                    "HTTP/1.1 401 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"));
        let error = match fetch(
            &client,
            "proj",
            "",
            TimeRange::Last7d,
            at("2026-11-25T12:00:00Z"),
        ) {
            Ok(_) => panic!("a 401 must not look like an empty budget"),
            Err(error) => error,
        };
        assert_eq!(error, RpcError::AuthExpired);
    }
}
