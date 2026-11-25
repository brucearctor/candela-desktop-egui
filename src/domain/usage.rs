//! Token and cost telemetry: the shapes the dashboard renders, and the pure
//! aggregation that turns raw spans into summary numbers.

use jiff::Timestamp;

/// Seconds in a day. UTC days are always this long, which is what lets
/// [`TimeRange::TodayUtc`] snap without a timezone database lookup.
const DAY_SECS: i64 = 86_400;

/// One completed model call, as reported by the local proxy.
#[derive(Clone, Debug, PartialEq)]
pub struct SpanRecord {
    pub span_id: String,
    pub trace_id: String,
    pub model: String,
    pub provider: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub duration_ms: f64,
    /// Tokens served from the provider's prompt cache.
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub status: SpanStatus,
    pub timestamp: Timestamp,
    pub name: String,
    /// Prompt text, when the backend stores content. The local endpoint does
    /// not; a team backend may.
    pub input_content: Option<String>,
    pub output_content: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpanStatus {
    Ok,
    Error,
    #[default]
    Unset,
}

impl SpanStatus {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "ok" | "OK" | "Ok" => Self::Ok,
            "error" | "ERROR" | "Error" => Self::Error,
            _ => Self::Unset,
        }
    }

    pub fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

/// One point on a time-series chart. `label` is pre-formatted for display
/// because bucket labelling depends on the range, not on the metric.
#[derive(Clone, Debug, PartialEq)]
pub struct TimeSeriesPoint {
    pub label: String,
    pub value: f64,
}

/// The headline numbers on the dashboard's stat cards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageSummary {
    pub total_calls: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cost_usd: f64,
    pub avg_latency_ms: f64,
    pub cost_over_time: Vec<TimeSeriesPoint>,
    pub tokens_over_time: Vec<TimeSeriesPoint>,
    pub calls_over_time: Vec<TimeSeriesPoint>,
}

impl UsageSummary {
    pub fn total_tokens(&self) -> u64 {
        self.total_input_tokens + self.total_output_tokens
    }
}

/// One row of the per-model breakdown.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelBreakdown {
    pub model: String,
    pub provider: String,
    pub call_count: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub avg_latency_ms: f64,
    /// List price from the pricing registry. `None` for local or custom models,
    /// which have no list price to compare actual spend against.
    pub input_price_per_million: Option<f64>,
    pub output_price_per_million: Option<f64>,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
}

impl ModelBreakdown {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens + self.output_tokens
    }

    /// Fraction of input tokens served from cache (0.0–1.0), or `None` when the
    /// model reported no input tokens at all and the ratio would be a lie.
    pub fn cache_hit_rate(&self) -> Option<f64> {
        let cached = self.cache_read_tokens;
        let total_input = self.input_tokens + cached;
        (total_input > 0).then(|| cached as f64 / total_input as f64)
    }
}

/// The window the dashboard reports on.
///
/// [`TimeRange::TodayUtc`] is deliberately not "the last 24 hours": it matches
/// the web dashboard and the budget reset period, both of which are UTC days.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeRange {
    TodayUtc,
    Last24h,
    #[default]
    Last7d,
    Last30d,
}

impl TimeRange {
    pub const ALL: [Self; 4] = [Self::TodayUtc, Self::Last24h, Self::Last7d, Self::Last30d];

    pub fn label(self) -> &'static str {
        match self {
            Self::TodayUtc => "Today",
            Self::Last24h => "24h",
            Self::Last7d => "7d",
            Self::Last30d => "30d",
        }
    }

    /// Start of the window, given "now".
    ///
    /// UTC midnight is computed by flooring epoch seconds, so this never needs
    /// a timezone database and is total for every timestamp.
    pub fn start(self, now: Timestamp) -> Timestamp {
        match self {
            Self::TodayUtc => {
                let secs = now.as_second();
                Timestamp::from_second(secs - secs.rem_euclid(DAY_SECS))
                    .expect("floored epoch seconds are always representable")
            }
            Self::Last24h => now - jiff::SignedDuration::from_hours(24),
            Self::Last7d => now - jiff::SignedDuration::from_hours(24 * 7),
            Self::Last30d => now - jiff::SignedDuration::from_hours(24 * 30),
        }
    }
}

/// Aggregates raw spans into the headline summary.
///
/// Chart series are left empty: they are bucketed per range by the caller that
/// knows the range, so this stays independent of the window.
pub fn summarize(spans: &[SpanRecord]) -> UsageSummary {
    let mut summary = UsageSummary {
        total_calls: spans.len() as u64,
        ..UsageSummary::default()
    };

    let mut latency_total = 0.0;
    for span in spans {
        summary.total_input_tokens += span.input_tokens;
        summary.total_output_tokens += span.output_tokens;
        summary.total_cost_usd += span.cost_usd;
        latency_total += span.duration_ms;
    }

    if !spans.is_empty() {
        summary.avg_latency_ms = latency_total / spans.len() as f64;
    }

    summary
}

/// Totals plus the three chart series for a window.
pub fn summarize_window(spans: &[SpanRecord], range: TimeRange, now: Timestamp) -> UsageSummary {
    let mut summary = summarize(spans);
    summary.cost_over_time = super::series::series(spans, range, now, |span| span.cost_usd);
    summary.tokens_over_time =
        super::series::series(spans, range, now, |span| span.total_tokens as f64);
    summary.calls_over_time = super::series::series(spans, range, now, |_| 1.0);
    summary
}

/// Spans inside a window, newest first.
pub fn window(spans: &[SpanRecord], range: TimeRange, now: Timestamp) -> Vec<SpanRecord> {
    let start = range.start(now);
    let mut out: Vec<SpanRecord> = spans
        .iter()
        .filter(|span| span.timestamp >= start)
        .cloned()
        .collect();
    out.sort_by_key(|span| std::cmp::Reverse(span.timestamp));
    out
}

/// Totals and series for one model, or the whole window when `model` is `None`.
///
/// The model filter is a view of the same fetch, not a second request: the rows
/// and the cards cannot disagree about what was fetched.
pub fn summarize_window_for(
    spans: &[SpanRecord],
    model: Option<&str>,
    range: TimeRange,
    now: Timestamp,
) -> UsageSummary {
    match model {
        Some(model) => {
            let filtered: Vec<SpanRecord> = spans
                .iter()
                .filter(|span| span.model == model)
                .cloned()
                .collect();
            summarize_window(&filtered, range, now)
        }
        None => summarize_window(spans, range, now),
    }
}

/// Groups spans by model, sorted by cost descending so the expensive rows are
/// the ones a reader sees first.
pub fn breakdown_by_model(spans: &[SpanRecord]) -> Vec<ModelBreakdown> {
    let mut groups: Vec<ModelBreakdown> = Vec::new();

    for span in spans {
        let index = match groups.iter().position(|row| row.model == span.model) {
            Some(index) => index,
            None => {
                groups.push(ModelBreakdown {
                    model: span.model.clone(),
                    provider: span.provider.clone(),
                    call_count: 0,
                    input_tokens: 0,
                    output_tokens: 0,
                    cost_usd: 0.0,
                    avg_latency_ms: 0.0,
                    input_price_per_million: None,
                    output_price_per_million: None,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                });
                groups.len() - 1
            }
        };

        // Latency is summed here and averaged once the group is complete, so a
        // running mean does not drift as spans arrive.
        let row = &mut groups[index];
        row.call_count += 1;
        row.input_tokens += span.input_tokens;
        row.output_tokens += span.output_tokens;
        row.cost_usd += span.cost_usd;
        row.avg_latency_ms += span.duration_ms;
        row.cache_read_tokens += span.cache_read_tokens;
        row.cache_creation_tokens += span.cache_creation_tokens;
    }

    for row in &mut groups {
        if row.call_count > 0 {
            row.avg_latency_ms /= row.call_count as f64;
        }
    }

    groups.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(model: &str, cost: f64, latency: f64) -> SpanRecord {
        SpanRecord {
            span_id: "s".into(),
            trace_id: "t".into(),
            model: model.into(),
            provider: "anthropic".into(),
            input_tokens: 100,
            output_tokens: 50,
            total_tokens: 150,
            cost_usd: cost,
            duration_ms: latency,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: "2026-11-25T00:00:00Z".parse().unwrap(),
            name: "chat".into(),
            input_content: None,
            output_content: None,
        }
    }

    #[test]
    fn empty_input_summarises_to_zeros_not_nan() {
        let summary = summarize(&[]);
        assert_eq!(summary.total_calls, 0);
        assert_eq!(summary.avg_latency_ms, 0.0);
    }

    #[test]
    fn summary_totals_tokens_and_averages_latency() {
        let summary = summarize(&[span("a", 0.5, 100.0), span("b", 1.5, 300.0)]);
        assert_eq!(summary.total_calls, 2);
        assert_eq!(summary.total_tokens(), 300);
        assert_eq!(summary.total_cost_usd, 2.0);
        assert_eq!(summary.avg_latency_ms, 200.0);
    }

    #[test]
    fn a_model_filter_narrows_totals_and_series_together() {
        let now: Timestamp = "2026-11-25T00:00:00Z".parse().unwrap();
        let spans = vec![
            SpanRecord {
                timestamp: "2026-11-24T12:00:00Z".parse().unwrap(),
                ..span("keep", 2.0, 10.0)
            },
            SpanRecord {
                model: "other".into(),
                timestamp: "2026-11-24T13:00:00Z".parse().unwrap(),
                ..span("drop", 5.0, 10.0)
            },
        ];

        let all = summarize_window_for(&spans, None, TimeRange::Last7d, now);
        let only = summarize_window_for(&spans, Some("keep"), TimeRange::Last7d, now);

        assert_eq!(all.total_calls, 2);
        assert_eq!(only.total_calls, 1);
        assert_eq!(only.total_cost_usd, 2.0);
        assert_eq!(
            only.cost_over_time.iter().map(|p| p.value).sum::<f64>(),
            2.0
        );
    }

    #[test]
    fn summarize_window_fills_all_three_series() {
        let now: Timestamp = "2026-11-25T00:00:00Z".parse().unwrap();
        let summary = summarize_window(
            &[SpanRecord {
                timestamp: "2026-11-24T12:00:00Z".parse().unwrap(),
                ..span("a", 0.5, 10.0)
            }],
            TimeRange::Last7d,
            now,
        );

        assert_eq!(summary.cost_over_time.len(), 28);
        assert_eq!(summary.tokens_over_time.len(), 28);
        assert_eq!(summary.calls_over_time.len(), 28);
        // Totals still come from the spans, not from the buckets.
        assert_eq!(summary.total_calls, 1);
        assert_eq!(
            summary.cost_over_time.iter().map(|p| p.value).sum::<f64>(),
            0.5
        );
        assert_eq!(
            summary.calls_over_time.iter().map(|p| p.value).sum::<f64>(),
            1.0
        );
    }

    #[test]
    fn breakdown_groups_by_model_and_sorts_by_cost() {
        let rows = breakdown_by_model(&[
            span("cheap", 0.1, 10.0),
            span("pricey", 2.0, 20.0),
            span("cheap", 0.2, 30.0),
        ]);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model, "pricey");
        assert_eq!(rows[1].model, "cheap");
        assert_eq!(rows[1].call_count, 2);
        assert!((rows[1].cost_usd - 0.30000000000000004).abs() < 1e-12);
        assert_eq!(rows[1].avg_latency_ms, 20.0);
    }

    #[test]
    fn today_range_snaps_to_utc_midnight() {
        let now: Timestamp = "2026-11-25T13:47:09Z".parse().unwrap();
        let start = TimeRange::TodayUtc.start(now);
        assert_eq!(start.to_string(), "2026-11-25T00:00:00Z");
    }

    #[test]
    fn today_range_is_never_in_the_future() {
        let midnight: Timestamp = "2026-11-25T00:00:00Z".parse().unwrap();
        assert_eq!(TimeRange::TodayUtc.start(midnight), midnight);
    }

    #[test]
    fn rolling_ranges_subtract_their_window() {
        let now: Timestamp = "2026-11-25T12:00:00Z".parse().unwrap();
        assert_eq!(
            TimeRange::Last24h.start(now).to_string(),
            "2026-11-24T12:00:00Z"
        );
        assert_eq!(
            TimeRange::Last7d.start(now).to_string(),
            "2026-11-18T12:00:00Z"
        );
        assert_eq!(
            TimeRange::Last30d.start(now).to_string(),
            "2026-10-26T12:00:00Z"
        );
    }

    #[test]
    fn cache_hit_rate_is_none_without_input() {
        let mut row = breakdown_by_model(&[span("a", 0.1, 1.0)]).remove(0);
        assert_eq!(row.cache_hit_rate(), Some(0.0));
        row.input_tokens = 0;
        assert_eq!(row.cache_hit_rate(), None);
        row.cache_read_tokens = 100;
        assert_eq!(row.cache_hit_rate(), Some(1.0));
    }

    #[test]
    fn span_status_parses_the_wire_spellings() {
        assert_eq!(SpanStatus::parse("ok"), SpanStatus::Ok);
        assert_eq!(SpanStatus::parse("error"), SpanStatus::Error);
        assert_eq!(SpanStatus::parse(""), SpanStatus::Unset);
        assert!(SpanStatus::parse("error").is_error());
    }
}
