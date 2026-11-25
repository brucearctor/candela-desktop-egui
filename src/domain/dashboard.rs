//! The dashboard's fetch state machine.
//!
//! The polling rules used to live inside a Flutter notifier next to the widget
//! tree, where the only way to test them was to pump a widget. They are pure
//! here: given a clock, a TTL and a visible flag, the state decides whether a
//! request may be issued.

use std::sync::Arc;

use jiff::{SignedDuration, Timestamp};

use super::budget::Allowance;
use super::usage::{ModelBreakdown, SpanRecord, TimeRange, UsageSummary};

/// Whose data the dashboard shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UserScope {
    #[default]
    Personal,
    Global,
}

impl UserScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Personal => "Mine",
            Self::Global => "Team",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Personal => Self::Global,
            Self::Global => Self::Personal,
        }
    }
}

/// One successful fetch.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TelemetrySnapshot {
    pub summary: UsageSummary,
    pub models: Vec<ModelBreakdown>,
    pub spans: Vec<SpanRecord>,
    pub allowance: Allowance,
    pub team_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TelemetryError {
    /// The token is missing or expired: the fix is `candela auth login`.
    AuthExpired,
    /// Network, timeout or parse failure. The string is already sanitised for
    /// display: it may reach a screenshot.
    Unreachable(String),
}

impl std::fmt::Display for TelemetryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AuthExpired => write!(f, "Session expired. Run `candela auth login`."),
            Self::Unreachable(detail) => write!(f, "Cannot reach the candela proxy: {detail}"),
        }
    }
}

/// Data together with the moment it arrived, so the TTL travels with the value
/// instead of sitting in a parallel `Option<Timestamp>` that can disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub data: Arc<TelemetrySnapshot>,
    pub fetched_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Nothing has arrived for the current range and scope.
    Empty,
    Ready(Snapshot),
    /// A refresh failed, but earlier data is still worth showing.
    Stale {
        snapshot: Snapshot,
        error: TelemetryError,
    },
    Failed(TelemetryError),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dashboard {
    pub range: TimeRange,
    pub scope: UserScope,
    pub phase: Phase,
    in_flight: bool,
    visible: bool,
}

impl Default for Dashboard {
    fn default() -> Self {
        Self {
            range: TimeRange::default(),
            scope: UserScope::default(),
            phase: Phase::Empty,
            in_flight: false,
            visible: true,
        }
    }
}

impl Dashboard {
    /// Data currently on screen, including stale data behind an error.
    pub fn snapshot(&self) -> Option<&Snapshot> {
        match &self.phase {
            Phase::Ready(snapshot) | Phase::Stale { snapshot, .. } => Some(snapshot),
            Phase::Empty | Phase::Failed(_) => None,
        }
    }

    pub fn error(&self) -> Option<&TelemetryError> {
        match &self.phase {
            Phase::Stale { error, .. } | Phase::Failed(error) => Some(error),
            Phase::Empty | Phase::Ready(_) => None,
        }
    }

    /// True while a request is in flight. Distinct from "no data": a background
    /// refresh keeps the previous numbers on screen.
    pub fn is_fetching(&self) -> bool {
        self.in_flight
    }

    /// Whether the screen is showing a first-load spinner rather than content.
    pub fn is_initial_load(&self) -> bool {
        self.in_flight && self.snapshot().is_none()
    }

    /// Poll timer gate. Hidden windows never fetch: a backgrounded app has no
    /// reader, and the proxy round-trip is the expensive part.
    pub fn should_fetch(&self, now: Timestamp, ttl: SignedDuration) -> bool {
        if self.in_flight || !self.visible {
            return false;
        }

        match &self.phase {
            Phase::Empty | Phase::Failed(_) => true,
            Phase::Ready(snapshot) | Phase::Stale { snapshot, .. } => {
                now.duration_since(snapshot.fetched_at) >= ttl
            }
        }
    }

    /// Claims the in-flight slot. Returns `false` when a request is already
    /// running, so a timer tick and a user action cannot double-fetch.
    pub fn begin_fetch(&mut self) -> bool {
        if self.in_flight || !self.visible {
            return false;
        }
        self.in_flight = true;
        true
    }

    /// Abandons the in-flight slot without touching the phase. Used when a
    /// request is cancelled because the range changed underneath it.
    pub fn cancel_fetch(&mut self) {
        self.in_flight = false;
    }

    pub fn succeed(&mut self, data: TelemetrySnapshot, now: Timestamp) {
        self.in_flight = false;
        self.phase = Phase::Ready(Snapshot {
            data: Arc::new(data),
            fetched_at: now,
        });
    }

    pub fn fail(&mut self, error: TelemetryError) {
        self.in_flight = false;
        self.phase = match self.phase.take_snapshot() {
            Some(snapshot) => Phase::Stale { snapshot, error },
            None => Phase::Failed(error),
        };
    }

    /// Switching the window invalidates the numbers: they describe the old
    /// range, and relabelling them would be a lie.
    pub fn set_range(&mut self, range: TimeRange) -> bool {
        if self.range == range {
            return false;
        }
        self.range = range;
        self.reset();
        true
    }

    pub fn set_scope(&mut self, scope: UserScope) -> bool {
        if self.scope == scope {
            return false;
        }
        self.scope = scope;
        self.reset();
        true
    }

    pub fn toggle_scope(&mut self) -> bool {
        self.set_scope(self.scope.toggled())
    }

    /// Window visibility drives polling. Becoming visible after the TTL lapsed
    /// returns `true` so the caller fetches immediately instead of waiting for
    /// the next tick.
    pub fn set_visible(&mut self, visible: bool, now: Timestamp, ttl: SignedDuration) -> bool {
        if self.visible == visible {
            return false;
        }
        self.visible = visible;
        visible && self.should_fetch(now, ttl)
    }

    fn reset(&mut self) {
        self.phase = Phase::Empty;
        self.in_flight = false;
    }
}

impl Phase {
    fn take_snapshot(&self) -> Option<Snapshot> {
        match self {
            Self::Ready(snapshot) | Self::Stale { snapshot, .. } => Some(snapshot.clone()),
            Self::Empty | Self::Failed(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn ttl() -> SignedDuration {
        SignedDuration::from_secs(50)
    }

    fn poll() -> SignedDuration {
        SignedDuration::from_secs(60)
    }

    fn snapshot_data() -> TelemetrySnapshot {
        TelemetrySnapshot {
            summary: UsageSummary {
                total_calls: 3,
                ..UsageSummary::default()
            },
            ..TelemetrySnapshot::default()
        }
    }

    fn ready_at(now: Timestamp) -> Dashboard {
        let mut dashboard = Dashboard::default();
        assert!(dashboard.begin_fetch());
        dashboard.succeed(snapshot_data(), now);
        dashboard
    }

    #[test]
    fn first_load_claims_the_slot_once() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = Dashboard::default();

        assert!(dashboard.should_fetch(now, ttl()));
        assert!(dashboard.begin_fetch());
        assert!(dashboard.is_initial_load());
        // A second tick while the request is running must not double-fetch.
        assert!(!dashboard.begin_fetch());
        assert!(!dashboard.should_fetch(now, ttl()));
    }

    #[test]
    fn fresh_data_blocks_the_next_tick_until_the_ttl_lapses() {
        let now = at("2026-11-25T12:00:00Z");
        let dashboard = ready_at(now);

        assert!(!dashboard.should_fetch(now + SignedDuration::from_secs(10), ttl()));
        assert!(dashboard.should_fetch(now + poll(), ttl()));
    }

    #[test]
    fn ready_snapshot_is_visible_during_a_refresh() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);
        assert!(dashboard.begin_fetch());

        assert!(dashboard.is_fetching());
        assert!(
            !dashboard.is_initial_load(),
            "there is data to keep showing"
        );
        assert_eq!(dashboard.snapshot().unwrap().data.summary.total_calls, 3);
    }

    #[test]
    fn a_failed_refresh_keeps_the_last_numbers_and_attaches_the_error() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        dashboard.fail(TelemetryError::Unreachable("connection refused".into()));

        assert_eq!(dashboard.snapshot().unwrap().data.summary.total_calls, 3);
        assert!(matches!(
            dashboard.error(),
            Some(TelemetryError::Unreachable(_))
        ));
        assert!(!dashboard.is_fetching());
    }

    #[test]
    fn a_failure_with_no_prior_data_reports_failed() {
        let mut dashboard = Dashboard::default();
        dashboard.begin_fetch();
        dashboard.fail(TelemetryError::AuthExpired);

        assert!(dashboard.snapshot().is_none());
        assert_eq!(dashboard.phase, Phase::Failed(TelemetryError::AuthExpired));
        // A failure is retryable on the next tick, unlike a healthy snapshot.
        assert!(dashboard.should_fetch(at("2026-11-25T12:00:00Z"), ttl()));
    }

    #[test]
    fn hidden_windows_never_fetch_and_returning_fetches_when_stale() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        assert!(!dashboard.set_visible(false, now, ttl()));
        assert!(!dashboard.should_fetch(now + poll(), ttl()));
        assert!(!dashboard.begin_fetch());

        let later = now + SignedDuration::from_secs(600);
        assert!(dashboard.set_visible(true, later, ttl()));
        assert!(dashboard.should_fetch(later, ttl()));
    }

    #[test]
    fn returning_to_a_fresh_window_does_not_fetch_immediately() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        dashboard.set_visible(false, now, ttl());
        let soon = now + SignedDuration::from_secs(5);
        assert!(!dashboard.set_visible(true, soon, ttl()));
        assert!(!dashboard.should_fetch(soon, ttl()));
    }

    #[test]
    fn changing_the_range_discards_data_for_the_old_window() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        assert!(dashboard.set_range(TimeRange::Last30d));
        assert_eq!(dashboard.phase, Phase::Empty);
        assert!(dashboard.snapshot().is_none());
        assert!(dashboard.should_fetch(now, ttl()));
    }

    #[test]
    fn setting_the_same_range_keeps_the_data() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        assert!(!dashboard.set_range(TimeRange::default()));
        assert!(dashboard.snapshot().is_some());
    }

    #[test]
    fn scope_toggle_resets_like_a_range_change() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);

        assert!(dashboard.toggle_scope());
        assert_eq!(dashboard.scope, UserScope::Global);
        assert!(dashboard.snapshot().is_none());
        assert!(dashboard.toggle_scope());
        assert_eq!(dashboard.scope, UserScope::Personal);
    }

    #[test]
    fn a_cancelled_fetch_frees_the_slot_without_dropping_data() {
        let now = at("2026-11-25T12:00:00Z");
        let mut dashboard = ready_at(now);
        dashboard.begin_fetch();
        dashboard.cancel_fetch();

        assert!(!dashboard.is_fetching());
        assert!(dashboard.snapshot().is_some());
    }

    #[test]
    fn auth_expiry_says_what_to_run() {
        assert_eq!(
            TelemetryError::AuthExpired.to_string(),
            "Session expired. Run `candela auth login`."
        );
    }
}
