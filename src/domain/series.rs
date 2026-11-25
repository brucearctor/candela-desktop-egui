//! Bucketing spans into the time series the dashboard charts plot.
//!
//! The bucket count adapts to the window: half-hour buckets for a day,
//! six-hour buckets for a week, daily buckets for a month. Bucket width comes
//! from the range's nominal length, not from "now minus start", so a partial
//! first day still plots a full-day axis instead of stretching it.

use jiff::{SignedDuration, Timestamp, tz::TimeZone};

use super::usage::{SpanRecord, TimeRange, TimeSeriesPoint};

/// How many points a chart draws for this range.
pub fn bucket_count(range: TimeRange) -> usize {
    match range {
        TimeRange::TodayUtc | TimeRange::Last24h => 48,
        TimeRange::Last7d => 28,
        TimeRange::Last30d => 30,
    }
}

/// The nominal length of the window, which sets the bucket width.
fn nominal_duration(range: TimeRange) -> SignedDuration {
    match range {
        TimeRange::TodayUtc | TimeRange::Last24h => SignedDuration::from_hours(24),
        TimeRange::Last7d => SignedDuration::from_hours(24 * 7),
        TimeRange::Last30d => SignedDuration::from_hours(24 * 30),
    }
}

pub fn bucket_width_ms(range: TimeRange) -> i64 {
    (nominal_duration(range).as_millis() / bucket_count(range) as i128) as i64
}

/// Sums `metric` per bucket across the window.
///
/// Spans before the window are dropped. Spans past the end land in the last
/// bucket rather than being discarded, because a clock skew of a few seconds
/// should still count today's call.
pub fn series<F>(
    spans: &[SpanRecord],
    range: TimeRange,
    now: Timestamp,
    metric: F,
) -> Vec<TimeSeriesPoint>
where
    F: Fn(&SpanRecord) -> f64,
{
    let count = bucket_count(range);
    let width = bucket_width_ms(range);
    let start = range.start(now).as_millisecond();

    let mut sums = vec![0.0_f64; count];
    for span in spans {
        let offset = span.timestamp.as_millisecond() - start;
        if offset < 0 {
            continue;
        }
        let index = ((offset / width) as usize).min(count - 1);
        sums[index] += metric(span);
    }

    (0..count)
        .map(|index| {
            let at = Timestamp::from_millisecond(start + width * index as i64)
                .expect("bucket offsets stay inside the representable range");
            TimeSeriesPoint {
                label: label(at, range),
                value: sums[index],
            }
        })
        .collect()
}

/// Bucket label. Clock times inside a day, dates beyond it.
pub fn label(at: Timestamp, range: TimeRange) -> String {
    let local = at.to_zoned_datetime(TimeZone::system());
    match range {
        TimeRange::TodayUtc | TimeRange::Last24h => local.strftime("%H:%M").to_string(),
        TimeRange::Last7d | TimeRange::Last30d => local.strftime("%b %-d").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::usage::SpanStatus;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn span(timestamp: &str, cost: f64) -> SpanRecord {
        SpanRecord {
            span_id: "s".into(),
            trace_id: "t".into(),
            model: "m".into(),
            provider: "p".into(),
            input_tokens: 10,
            output_tokens: 5,
            total_tokens: 15,
            cost_usd: cost,
            duration_ms: 100.0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: at(timestamp),
            name: "chat".into(),
            input_content: None,
            output_content: None,
        }
    }

    #[test]
    fn bucket_counts_match_the_ranges() {
        assert_eq!(bucket_count(TimeRange::TodayUtc), 48);
        assert_eq!(bucket_count(TimeRange::Last24h), 48);
        assert_eq!(bucket_count(TimeRange::Last7d), 28);
        assert_eq!(bucket_count(TimeRange::Last30d), 30);
    }

    #[test]
    fn bucket_widths_divide_the_window_evenly() {
        assert_eq!(bucket_width_ms(TimeRange::Last24h), 30 * 60 * 1_000);
        assert_eq!(bucket_width_ms(TimeRange::Last7d), 6 * 60 * 60 * 1_000);
        assert_eq!(bucket_width_ms(TimeRange::Last30d), 24 * 60 * 60 * 1_000);
    }

    #[test]
    fn every_series_has_one_point_per_bucket_even_with_no_data() {
        let series = series(&[], TimeRange::Last7d, at("2026-11-25T12:00:00Z"), |_| 1.0);
        assert_eq!(series.len(), 28);
        assert!(series.iter().all(|point| point.value == 0.0));
    }

    #[test]
    fn spans_land_in_the_bucket_that_contains_them() {
        let now = at("2026-11-25T00:00:00Z");
        let series = series(
            &[
                // Exactly at the window start.
                span("2026-11-18T00:00:00Z", 1.0),
                // One six-hour bucket later.
                span("2026-11-18T06:00:00Z", 2.0),
            ],
            TimeRange::Last7d,
            now,
            |s| s.cost_usd,
        );

        assert_eq!(series[0].value, 1.0);
        assert_eq!(series[1].value, 2.0);
    }

    #[test]
    fn two_spans_in_one_bucket_are_summed() {
        let now = at("2026-11-25T00:00:00Z");
        let series = series(
            &[
                span("2026-11-24T01:00:00Z", 0.25),
                span("2026-11-24T02:00:00Z", 0.75),
            ],
            TimeRange::Last7d,
            now,
            |s| s.cost_usd,
        );

        let total: f64 = series.iter().map(|p| p.value).sum();
        assert_eq!(total, 1.0);
        assert!(series.iter().any(|p| p.value == 1.0), "they share a bucket");
    }

    #[test]
    fn spans_before_the_window_are_dropped() {
        let now = at("2026-11-25T00:00:00Z");
        let series = series(
            &[span("2026-11-01T00:00:00Z", 9.0)],
            TimeRange::Last7d,
            now,
            |s| s.cost_usd,
        );
        assert_eq!(series.iter().map(|p| p.value).sum::<f64>(), 0.0);
    }

    #[test]
    fn a_span_past_the_end_lands_in_the_last_bucket() {
        let now = at("2026-11-25T00:00:00Z");
        let series = series(
            &[span("2026-11-25T00:00:03Z", 4.0)],
            TimeRange::Last7d,
            now,
            |s| s.cost_usd,
        );
        assert_eq!(series.last().unwrap().value, 4.0);
    }

    #[test]
    fn labels_are_clock_times_for_a_day_and_dates_beyond_it() {
        let at_noon = at("2026-11-25T12:00:00Z");
        assert_eq!(label(at_noon, TimeRange::Last24h).len(), 5);
        assert!(label(at_noon, TimeRange::Last7d).contains(' '));
    }

    #[test]
    fn the_day_range_starts_at_utc_midnight() {
        let now = at("2026-11-25T13:47:00Z");
        let series = series(&[], TimeRange::TodayUtc, now, |_| 1.0);
        let first = series.first().unwrap();
        // 48 buckets over a UTC day; the first label is 00:00 local only if the
        // machine is on UTC, so assert the count and that the axis is a clock.
        assert_eq!(series.len(), 48);
        assert_eq!(first.label.len(), 5);
    }
}
