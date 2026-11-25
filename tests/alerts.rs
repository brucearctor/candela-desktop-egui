//! The budget alert path, end to end through the store.

use std::sync::Arc;

use candela_desktop::domain::budget::{Allowance, Budget};
use candela_desktop::domain::dashboard::TelemetrySnapshot;
use candela_desktop::services::config::LoadedConfig;
use candela_desktop::services::notify::RecordingNotifier;
use candela_desktop::ui::store::DashboardStore;

fn budget(spent: f64, limit: f64, period_end: &str) -> Budget {
    Budget {
        limit_usd: limit,
        spent_usd: spent,
        tokens_used: 0,
        period_end: period_end.parse().unwrap(),
    }
}

fn snapshot(budget: Option<Budget>) -> TelemetrySnapshot {
    TelemetrySnapshot {
        allowance: Allowance {
            budget,
            grants: Vec::new(),
        },
        ..TelemetrySnapshot::default()
    }
}

/// A store holding one snapshot, recording instead of notifying.
fn store_with(
    spent: f64,
    limit: f64,
    period_end: &str,
) -> (DashboardStore, Arc<RecordingNotifier>) {
    let recorder = Arc::new(RecordingNotifier::default());
    let store = DashboardStore::seeded_with(
        snapshot(Some(budget(spent, limit, period_end))),
        LoadedConfig::missing("/nonexistent/config.yaml"),
    )
    .with_notifier(recorder.clone());

    (store, recorder)
}

#[test]
fn crossing_eighty_percent_notifies_exactly_once() {
    let (mut store, recorder) = store_with(8.5, 10.0, "2026-11-26T00:00:00Z");

    assert_eq!(store.check_alerts(), 1);
    assert_eq!(store.check_alerts(), 0, "a later poll must not repeat it");

    let sent = recorder.sent();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].0.contains("80%"), "{}", sent[0].0);
    assert!(sent[0].1.contains("$8.50"), "{}", sent[0].1);
}

#[test]
fn a_snapshot_with_no_budget_notifies_nothing() {
    let recorder = Arc::new(RecordingNotifier::default());
    let mut store = DashboardStore::seeded_with(
        snapshot(None),
        LoadedConfig::missing("/nonexistent/config.yaml"),
    )
    .with_notifier(recorder.clone());

    assert_eq!(store.check_alerts(), 0);
    assert!(recorder.sent().is_empty());
}

#[test]
fn an_exhausted_budget_notifies_both_thresholds() {
    let (mut store, recorder) = store_with(12.0, 10.0, "2026-11-26T00:00:00Z");

    assert_eq!(store.check_alerts(), 2);
    let sent = recorder.sent();
    assert_eq!(sent.len(), 2);
    assert!(sent[1].0.contains("exhausted"), "{}", sent[1].0);
}

#[test]
fn a_new_period_re_arms_the_alerts() {
    let (mut store, recorder) = store_with(10.0, 10.0, "2026-11-26T00:00:00Z");
    assert_eq!(store.check_alerts(), 2);

    // The next day's snapshot replaces the allowance on the store.
    let mut next = DashboardStore::seeded_with(
        snapshot(Some(budget(9.0, 10.0, "2026-11-27T00:00:00Z"))),
        LoadedConfig::missing("/nonexistent/config.yaml"),
    )
    .with_notifier(recorder.clone());
    assert_eq!(next.check_alerts(), 1, "a fresh day warns again");
}
