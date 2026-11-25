//! Per-model usage: what one model cost, how it behaved, and how well its prompt
//! cache worked.
//!
//! The cache tier thresholds are the Flutter app's, kept so a badge that said
//! "Excellent" there still says it here.

use super::usage::SpanRecord;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheTier {
    Excellent,
    Good,
    Low,
}

impl CacheTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Excellent => "Excellent",
            Self::Good => "Good",
            Self::Low => "Low",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CacheEfficiency {
    /// Cached reads as a fraction of input tokens, in `0.0..=1.0`.
    pub rate: f64,
    pub tier: CacheTier,
}

/// `None` when the model reported no cache reads or no input: a percentage over
/// zero is not a measurement.
pub fn cache_efficiency(cache_read_tokens: u64, input_tokens: u64) -> Option<CacheEfficiency> {
    if input_tokens == 0 || cache_read_tokens == 0 {
        return None;
    }

    let rate = (cache_read_tokens as f64 / input_tokens as f64).clamp(0.0, 1.0);
    let tier = if rate >= 0.5 {
        CacheTier::Excellent
    } else if rate >= 0.2 {
        CacheTier::Good
    } else {
        CacheTier::Low
    };

    Some(CacheEfficiency { rate, tier })
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelUsage {
    pub model: String,
    pub provider: String,
    pub calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cost_usd: f64,
    pub latency_total_ms: f64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
}

impl ModelUsage {
    pub fn avg_latency_ms(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.latency_total_ms / self.calls as f64
        }
    }

    pub fn avg_cost_per_call(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.cost_usd / self.calls as f64
        }
    }

    pub fn avg_tokens_per_call(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            (self.input_tokens + self.output_tokens) as f64 / self.calls as f64
        }
    }

    /// Output share of all tokens. `None` with no tokens at all.
    pub fn output_ratio(&self) -> Option<f64> {
        let total = self.input_tokens + self.output_tokens;
        (total > 0).then(|| self.output_tokens as f64 / total as f64)
    }

    /// Cost per million tokens actually processed, which is the number to
    /// compare against a list price quoted per million.
    pub fn effective_cost_per_million(&self) -> Option<f64> {
        let tokens = self.input_tokens + self.output_tokens;
        (tokens > 0).then(|| self.cost_usd / tokens as f64 * 1_000_000.0)
    }

    pub fn cache_efficiency(&self) -> Option<CacheEfficiency> {
        cache_efficiency(self.cache_read_tokens, self.input_tokens)
    }
}

/// Groups spans per model, most expensive first.
pub fn from_spans(spans: &[SpanRecord]) -> Vec<ModelUsage> {
    let mut rows: Vec<ModelUsage> = Vec::new();

    for span in spans {
        let index = match rows.iter().position(|row| row.model == span.model) {
            Some(index) => index,
            None => {
                rows.push(ModelUsage {
                    model: span.model.clone(),
                    provider: span.provider.clone(),
                    calls: 0,
                    input_tokens: 0,
                    output_tokens: 0,
                    cost_usd: 0.0,
                    latency_total_ms: 0.0,
                    cache_read_tokens: 0,
                    cache_creation_tokens: 0,
                });
                rows.len() - 1
            }
        };

        let row = &mut rows[index];
        row.calls += 1;
        row.input_tokens += span.input_tokens;
        row.output_tokens += span.output_tokens;
        row.cost_usd += span.cost_usd;
        row.latency_total_ms += span.duration_ms;
        row.cache_read_tokens += span.cache_read_tokens;
        row.cache_creation_tokens += span.cache_creation_tokens;
    }

    rows.sort_by(|a, b| b.cost_usd.total_cmp(&a.cost_usd));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::usage::SpanStatus;
    use jiff::Timestamp;

    fn span(model: &str, cost: f64, input: u64, output: u64, cache_read: u64) -> SpanRecord {
        SpanRecord {
            span_id: "s".into(),
            trace_id: "t".into(),
            model: model.into(),
            provider: "anthropic".into(),
            input_tokens: input,
            output_tokens: output,
            total_tokens: input + output,
            cost_usd: cost,
            duration_ms: 1_000.0,
            cache_read_tokens: cache_read,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: "2026-11-25T10:00:00Z".parse::<Timestamp>().unwrap(),
            name: "chat".into(),
            input_content: None,
            output_content: None,
        }
    }

    #[test]
    fn cache_tiers_follow_the_thresholds() {
        assert_eq!(
            cache_efficiency(500, 1_000).unwrap().tier,
            CacheTier::Excellent
        );
        assert_eq!(cache_efficiency(200, 1_000).unwrap().tier, CacheTier::Good);
        assert_eq!(cache_efficiency(10, 1_000).unwrap().tier, CacheTier::Low);
        assert_eq!(cache_efficiency(500, 1_000).unwrap().rate, 0.5);
    }

    #[test]
    fn no_cache_reads_or_no_input_has_no_tier() {
        assert_eq!(cache_efficiency(0, 1_000), None);
        assert_eq!(cache_efficiency(500, 0), None);
    }

    #[test]
    fn per_call_averages_are_zero_rather_than_nan() {
        let usage = ModelUsage {
            model: "m".into(),
            provider: "p".into(),
            calls: 0,
            input_tokens: 0,
            output_tokens: 0,
            cost_usd: 0.0,
            latency_total_ms: 0.0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        };
        assert_eq!(usage.avg_latency_ms(), 0.0);
        assert_eq!(usage.avg_cost_per_call(), 0.0);
        assert_eq!(usage.avg_tokens_per_call(), 0.0);
        assert_eq!(usage.output_ratio(), None);
        assert_eq!(usage.effective_cost_per_million(), None);
    }

    #[test]
    fn grouping_totals_per_model_and_sorts_by_cost() {
        let rows = from_spans(&[
            span("cheap", 0.1, 100, 100, 0),
            span("pricey", 3.0, 200, 200, 100),
            span("cheap", 0.2, 100, 100, 0),
        ]);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].model, "pricey");

        let cheap = &rows[1];
        assert_eq!(cheap.calls, 2);
        assert_eq!(cheap.input_tokens, 200);
        assert_eq!(cheap.avg_cost_per_call(), 0.15000000000000002);
        assert_eq!(cheap.avg_tokens_per_call(), 200.0);
        assert_eq!(cheap.output_ratio(), Some(0.5));
    }

    #[test]
    fn effective_cost_per_million_divides_by_tokens_not_calls() {
        let rows = from_spans(&[span("m", 1.0, 500_000, 500_000, 0)]);
        assert_eq!(rows[0].effective_cost_per_million(), Some(1.0));
    }

    #[test]
    fn a_model_with_cache_reads_reports_a_tier() {
        let rows = from_spans(&[span("m", 1.0, 1_000, 0, 600)]);
        let efficiency = rows[0].cache_efficiency().unwrap();
        assert_eq!(efficiency.tier, CacheTier::Excellent);
        assert_eq!(efficiency.tier.label(), "Excellent");
    }
}
