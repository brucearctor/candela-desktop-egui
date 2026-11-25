//! Period-over-period change, shown on the stat cards.
//!
//! The comparison splits the window's series in half: the earlier half is the
//! baseline, the later half is "now". It is not a true previous-period query,
//! which is why the label reads "vs earlier 7d" rather than "vs last week". Any
//! change to that meaning has to change the label with it.

use super::usage::{TimeRange, TimeSeriesPoint, UsageSummary};

#[derive(Clone, Debug, PartialEq)]
pub struct PeriodComparison {
    pub cost_change_percent: f64,
    pub calls_change_percent: f64,
    /// `None` when the baseline is zero: growth from nothing is undefined, and
    /// printing "+100%" would be a lie.
    pub tokens_change_percent: Option<f64>,
}

impl PeriodComparison {
    pub fn from_summary(summary: &UsageSummary) -> Self {
        Self {
            cost_change_percent: change(&summary.cost_over_time).unwrap_or(0.0) * 100.0,
            calls_change_percent: change(&summary.calls_over_time).unwrap_or(0.0) * 100.0,
            tokens_change_percent: change(&summary.tokens_over_time).map(|value| value * 100.0),
        }
    }

    pub fn label_for_range(range: TimeRange) -> &'static str {
        match range {
            TimeRange::TodayUtc => "vs earlier today",
            TimeRange::Last24h => "vs earlier 24h",
            TimeRange::Last7d => "vs earlier 7d",
            TimeRange::Last30d => "vs earlier 30d",
        }
    }
}

/// Fractional change between two equal halves, or `None` without a baseline.
fn change(series: &[TimeSeriesPoint]) -> Option<f64> {
    if series.len() < 2 {
        return None;
    }

    // Equal-length halves. An odd length drops the middle point rather than
    // letting one half outweigh the other.
    let half = series.len() / 2;
    let current_start = series.len() - half;

    let previous: f64 = series[..half].iter().map(|point| point.value).sum();
    let current: f64 = series[current_start..]
        .iter()
        .map(|point| point.value)
        .sum();

    if previous == 0.0 {
        return None;
    }
    Some((current - previous) / previous)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(values: &[f64]) -> Vec<TimeSeriesPoint> {
        values
            .iter()
            .map(|value| TimeSeriesPoint {
                label: String::new(),
                value: *value,
            })
            .collect()
    }

    #[test]
    fn equal_halves_compare_their_sums() {
        assert_eq!(change(&series(&[1.0, 1.0, 2.0, 2.0])), Some(1.0));
        assert_eq!(change(&series(&[2.0, 2.0, 1.0, 1.0])), Some(-0.5));
    }

    #[test]
    fn an_odd_length_drops_the_middle_point() {
        // Middle 100 is ignored: halves are [1,1] and [3,3].
        assert_eq!(change(&series(&[1.0, 1.0, 100.0, 3.0, 3.0])), Some(2.0));
    }

    #[test]
    fn a_zero_baseline_has_no_defined_change() {
        assert_eq!(change(&series(&[0.0, 0.0, 5.0, 5.0])), None);
    }

    #[test]
    fn a_series_shorter_than_two_points_has_no_change() {
        assert_eq!(change(&[]), None);
        assert_eq!(change(&series(&[7.0])), None);
    }

    #[test]
    fn summary_comparison_reports_all_three_metrics() {
        let summary = UsageSummary {
            cost_over_time: series(&[1.0, 1.0, 2.0, 2.0]),
            calls_over_time: series(&[1.0, 1.0, 1.0, 1.0]),
            tokens_over_time: series(&[0.0, 0.0, 1.0, 1.0]),
            ..UsageSummary::default()
        };

        let comparison = PeriodComparison::from_summary(&summary);
        assert_eq!(comparison.cost_change_percent, 100.0);
        assert_eq!(comparison.calls_change_percent, 0.0);
        assert_eq!(comparison.tokens_change_percent, None);
    }

    #[test]
    fn labels_name_the_half_split_rather_than_a_previous_window() {
        assert_eq!(
            PeriodComparison::label_for_range(TimeRange::Last7d),
            "vs earlier 7d"
        );
        assert!(!PeriodComparison::label_for_range(TimeRange::TodayUtc).contains("last"));
    }
}
