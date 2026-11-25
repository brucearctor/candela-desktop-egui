//! Number and money formatting shared by every page.
//!
//! These live in `domain` because they are pure, and because two pages
//! disagreeing about how `$0.0042` reads is a bug a test can catch here once.

use jiff::Timestamp;

/// Tokens, compacted. `42` → `42`, `1500` → `1.5k`, `2_300_000` → `2.3M`.
pub fn tokens(value: u64) -> String {
    match value {
        1_000_000.. => format!("{:.1}M", value as f64 / 1_000_000.0),
        1_000.. => format!("{:.1}k", value as f64 / 1_000.0),
        _ => value.to_string(),
    }
}

/// Dollars.
///
/// Sub-dollar amounts get four decimals: LLM calls routinely cost fractions of
/// a cent, and rounding `$0.0042` to `$0.00` makes an active dashboard look
/// broken. Larger amounts get two, which is what a budget line needs.
pub fn usd(value: f64) -> String {
    let magnitude = value.abs();
    if magnitude == 0.0 {
        "$0.00".to_owned()
    } else if magnitude < 1.0 {
        format!("${value:.4}")
    } else if magnitude < 1_000.0 {
        format!("${value:.2}")
    } else {
        format!("${:.1}k", value / 1_000.0)
    }
}

/// A signed dollar delta, for period comparison badges.
pub fn usd_delta(value: f64) -> String {
    if value >= 0.0 {
        format!("+{}", usd(value))
    } else {
        format!("-{}", usd(value.abs()))
    }
}

/// Latency in milliseconds, switching to seconds where that reads better.
pub fn latency(ms: f64) -> String {
    if ms >= 1_000.0 {
        format!("{:.2}s", ms / 1_000.0)
    } else if ms >= 10.0 {
        format!("{ms:.0}ms")
    } else {
        format!("{ms:.1}ms")
    }
}

/// A 0.0–1.0 fraction as a whole percentage.
pub fn percent(fraction: f64) -> String {
    format!("{:.0}%", (fraction * 100.0).clamp(0.0, 100.0))
}

/// A clock time for today's spans, e.g. `14:32`.
pub fn clock_time(at: Timestamp) -> String {
    // jiff formats through a `Zoned`; the local zone is what a reader expects
    // for "when did this happen".
    at.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%H:%M")
        .to_string()
}

/// The page-level date, e.g. `Wednesday, November 25, 2026`.
///
/// Same shape as the Flutter app's `DateFormat.yMMMMEEEEd()`, which is what
/// `Today` shows under its title.
pub fn long_date(at: Timestamp) -> String {
    at.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%A, %B %-d, %Y")
        .to_string()
}

/// A short date for spans older than a day, e.g. `Nov 24 14:32`.
pub fn date_time(at: Timestamp) -> String {
    at.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%b %-d %H:%M")
        .to_string()
}

/// How long ago, for "fetched 12s ago" affordances.
pub fn ago(then: Timestamp, now: Timestamp) -> String {
    let seconds = now.duration_since(then).as_secs().max(0);
    match seconds {
        0..=1 => "just now".to_owned(),
        2..=59 => format!("{seconds}s ago"),
        60..=3_599 => format!("{}m ago", seconds / 60),
        3_600..=86_399 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn tokens_compact_at_thousand_and_million() {
        assert_eq!(tokens(0), "0");
        assert_eq!(tokens(42), "42");
        assert_eq!(tokens(999), "999");
        assert_eq!(tokens(1_000), "1.0k");
        assert_eq!(tokens(1_500), "1.5k");
        assert_eq!(tokens(2_300_000), "2.3M");
    }

    #[test]
    fn sub_dollar_spend_keeps_enough_precision_to_see_progress() {
        assert_eq!(usd(0.0), "$0.00");
        assert_eq!(usd(0.0042), "$0.0042");
        assert_eq!(usd(0.5), "$0.5000");
        assert_eq!(usd(12.345), "$12.35");
        assert_eq!(usd(1234.0), "$1.2k");
    }

    #[test]
    fn deltas_say_direction() {
        assert_eq!(usd_delta(0.5), "+$0.5000");
        assert_eq!(usd_delta(-0.5), "-$0.5000");
    }

    #[test]
    fn latency_switches_scale() {
        assert_eq!(latency(0.0), "0.0ms");
        assert_eq!(latency(8.4), "8.4ms");
        assert_eq!(latency(850.0), "850ms");
        assert_eq!(latency(1_250.0), "1.25s");
    }

    #[test]
    fn percent_clamps_to_a_sane_range_and_rounds() {
        assert_eq!(percent(0.0), "0%");
        assert_eq!(percent(0.804), "80%");
        assert_eq!(percent(1.0), "100%");
        assert_eq!(percent(1.5), "100%");
    }

    #[test]
    fn ago_counts_up_in_readable_units() {
        let then = at("2026-11-25T12:00:00Z");
        assert_eq!(ago(then, then), "just now");
        assert_eq!(ago(then, at("2026-11-25T12:00:12Z")), "12s ago");
        assert_eq!(ago(then, at("2026-11-25T12:03:00Z")), "3m ago");
        assert_eq!(ago(then, at("2026-11-25T15:00:00Z")), "3h ago");
        assert_eq!(ago(then, at("2026-11-27T12:00:00Z")), "2d ago");
    }

    #[test]
    fn a_future_timestamp_does_not_read_as_negative_age() {
        let then = at("2026-11-25T12:00:00Z");
        assert_eq!(ago(then, at("2026-11-25T11:00:00Z")), "just now");
    }

    #[test]
    fn long_date_reads_like_a_sentence() {
        let rendered = long_date(at("2026-11-25T12:00:00Z"));
        assert!(rendered.contains("2026"), "got {rendered}");
        assert!(rendered.contains(','), "got {rendered}");
        assert!(rendered.split(' ').count() >= 3, "got {rendered}");
    }

    #[test]
    fn clock_time_is_stable_for_a_known_instant() {
        // The exact hour depends on the machine's zone, so assert the shape.
        let rendered = clock_time(at("2026-11-25T12:34:00Z"));
        assert_eq!(rendered.len(), 5, "got {rendered}");
        assert!(rendered.contains(':'), "got {rendered}");
    }
}
