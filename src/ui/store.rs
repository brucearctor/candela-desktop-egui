//! The dashboard's owner: config, the fetch, and the poll timer.
//!
//! This is the only place that talks to the local proxy on behalf of the
//! screens. Pages read [`DashboardStore::dashboard`] and call its intent
//! methods; they never build a request.

use std::time::Duration;

use gpui_kit::*;
use jiff::Timestamp;

use crate::domain::dashboard::Dashboard;
use crate::domain::usage::{self, ModelBreakdown, TimeRange, UsageSummary};
use crate::services::config::{ConfigStore, LoadedConfig};
use crate::services::local_api::{LocalApi, MAX_SPANS, snapshot_from_spans};
use crate::services::notify::{self, Notifier, SystemNotifier};
use crate::services::paths::Paths;
use crate::services::rpc::ConnectClient;
use crate::services::team;

/// Refresh at most this often, and skip the round-trip inside this window.
///
/// The tick is longer than the TTL on purpose: a tick that lands a few seconds
/// early is a wasted wakeup, not a stale screen.
const POLL_INTERVAL: Duration = Duration::from_secs(60);
const CACHE_TTL: Duration = Duration::from_secs(50);

pub struct DashboardStore {
    api: LocalApi,
    config: LoadedConfig,
    dashboard: Dashboard,
    /// Incremented per fetch so a response for a range the user already left
    /// cannot overwrite the current one.
    fetch_id: u64,
    /// Model filter for the dashboard's cards and charts.
    selected_model: Option<String>,
    /// Set while a team-mode allowance fetch is in flight.
    allowance_in_flight: bool,
    /// Which budget thresholds have already been announced this period.
    alerts: crate::domain::alerts::AlertState,
    /// Where alerts go. Swappable so the alert path is testable.
    notifier: std::sync::Arc<dyn Notifier>,
}

impl DashboardStore {
    /// Reads the real config and points at the proxy it names.
    pub fn new(_cx: &mut Context<Self>) -> Self {
        let (config, warnings) = match ConfigStore::new(Paths::from_env()).load() {
            Ok(loaded) => (loaded, Vec::new()),
            // A config that cannot be read is a state the app survives: the
            // defaults keep it usable and the warning reaches the UI.
            Err(error) => (unreachable_config(), vec![error.to_string()]),
        };

        let mut config = config;
        config.warnings.extend(warnings);

        Self::with_api(LocalApi::new(config.config.port), config)
    }

    /// A store holding one fabricated snapshot, for UI tests.
    ///
    /// No config, no network, no timer: the window renders real rows from data
    /// the test controls.
    pub fn seeded(data: crate::domain::dashboard::TelemetrySnapshot) -> Self {
        Self::seeded_with(data, LoadedConfig::missing("/nonexistent/config.yaml"))
    }

    /// A seeded store whose config reports a file, so a shell built on it shows
    /// the app rather than the first-run wizard.
    pub fn seeded_with(
        data: crate::domain::dashboard::TelemetrySnapshot,
        config: LoadedConfig,
    ) -> Self {
        let mut store = Self::with_api(LocalApi::with_base_url("http://127.0.0.1:1"), config);
        store.dashboard.succeed(data, Timestamp::now());
        store
    }

    /// Builds a store against an explicit endpoint. Tests use it to point at a
    /// fixture server, or at a closed port to pin the error state.
    pub fn with_api(api: LocalApi, config: LoadedConfig) -> Self {
        Self {
            api,
            config,
            dashboard: Dashboard::default(),
            fetch_id: 0,
            selected_model: None,
            allowance_in_flight: false,
            alerts: Default::default(),
            notifier: std::sync::Arc::new(SystemNotifier),
        }
    }

    /// Sends alerts through `notifier` instead of the desktop.
    pub fn with_notifier(mut self, notifier: std::sync::Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    /// Starts the first fetch and the poll loop. Called once, after the store is
    /// constructed, because both need a `Context`.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx);

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(POLL_INTERVAL).await;

                let keep_going = this
                    .update(cx, |this, cx| {
                        if this.dashboard.should_fetch(Timestamp::now(), self::ttl()) {
                            this.refresh(cx);
                        }
                        true
                    })
                    .is_ok();

                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn dashboard(&self) -> &Dashboard {
        &self.dashboard
    }

    pub fn config(&self) -> &LoadedConfig {
        &self.config
    }

    /// Re-reads the config after a settings write and rebuilds the proxy client,
    /// so the window reflects the file rather than the state it had at launch.
    pub fn reload_config(&mut self, cx: &mut Context<Self>) {
        let (config, warnings) = match ConfigStore::new(Paths::from_env()).load() {
            Ok(loaded) => (loaded, Vec::new()),
            Err(error) => (unreachable_config(), vec![error.to_string()]),
        };

        self.config = config;
        self.config.warnings.extend(warnings);
        self.api = LocalApi::new(self.config.config.port);
        cx.notify();
    }

    /// The proxy port this store talks to.
    pub fn port(&self) -> u16 {
        self.config.config.port
    }

    pub fn proxy_url(&self) -> String {
        self.config.config.local_base_url()
    }

    pub fn is_team_mode(&self) -> bool {
        self.config.config.mode().is_team()
    }

    /// Unique model names in the current snapshot, most expensive first.
    pub fn model_names(&self) -> Vec<String> {
        self.dashboard
            .snapshot()
            .map(|snapshot| {
                snapshot
                    .data
                    .models
                    .iter()
                    .map(|row: &ModelBreakdown| row.model.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn selected_model(&self) -> Option<&str> {
        self.selected_model.as_deref()
    }

    pub fn set_model(&mut self, model: Option<String>, cx: &mut Context<Self>) {
        if self.selected_model == model {
            return;
        }
        self.selected_model = model;
        // Selecting a model filters what is already fetched. It deliberately
        // does not refetch: the numbers must stay consistent with the rows.
        cx.notify();
    }

    /// The summary for the selected model, or the whole window.
    pub fn filtered_summary(&self) -> Option<crate::domain::usage::UsageSummary> {
        self.summary_for(self.dashboard.range)
    }

    /// Totals and series for an explicit window.
    ///
    /// Today asks for `TodayUtc` regardless of the range the Dashboard is set to:
    /// the page is about today, and its numbers must not change when someone
    /// leaves a 30-day range on another tab.
    pub fn summary_for(&self, range: TimeRange) -> Option<UsageSummary> {
        let snapshot = self.dashboard.snapshot()?;
        let spans = usage::window(&snapshot.data.spans, range, snapshot.fetched_at);
        Some(usage::summarize_window_for(
            &spans,
            self.selected_model.as_deref(),
            range,
            snapshot.fetched_at,
        ))
    }

    /// Per-model rows for an explicit window, unfiltered by the model selector.
    ///
    /// The rows exist so a reader can see which model to filter to, so hiding
    /// the others would defeat them.
    pub fn models_for(&self, range: TimeRange) -> Vec<ModelBreakdown> {
        let Some(snapshot) = self.dashboard.snapshot() else {
            return Vec::new();
        };
        let spans = usage::window(&snapshot.data.spans, range, snapshot.fetched_at);
        usage::breakdown_by_model(&spans)
    }

    /// Requests a refresh unless one is already running.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.dashboard.begin_fetch() {
            return;
        }

        self.fetch_id += 1;
        let fetch_id = self.fetch_id;
        let api = self.api.clone();
        let range = self.dashboard.range;

        let task = cx.background_executor().spawn(async move {
            let now = Timestamp::now();
            api.fetch_spans(MAX_SPANS)
                .map(|spans| snapshot_from_spans(spans, range, now, false))
        });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                // A newer fetch owns the state now; this answer is for a window
                // the user has already left.
                if this.fetch_id != fetch_id {
                    return;
                }
                match outcome {
                    Ok(snapshot) => {
                        this.dashboard.succeed(snapshot, Timestamp::now());
                        this.check_alerts();
                    }
                    Err(error) => this.dashboard.fail(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        if let Some(base) = self.team_base() {
            self.fetch_team(base, cx);
        }

        cx.notify();
    }

    /// Raises 80% and 100% notifications for the allowance now on screen, and
    /// returns how many went out.
    ///
    /// Runs on the calling thread: the desktop call is one D-Bus message, and
    /// keeping it here means the alert state and the numbers cannot drift apart.
    pub fn check_alerts(&mut self) -> usize {
        let Some(budget) = self
            .dashboard
            .snapshot()
            .and_then(|snapshot| snapshot.data.allowance.budget.clone())
        else {
            return 0;
        };

        let due = self.alerts.evaluate(&budget);
        if due.is_empty() {
            return 0;
        }

        notify::announce(self.notifier.as_ref(), &budget, &due)
    }

    /// The alert state, so a test can assert what has been announced.
    pub fn alerts(&self) -> &crate::domain::alerts::AlertState {
        &self.alerts
    }

    /// Replaces the notifier for a test or a headless run.
    pub fn alerts_mut(&mut self) -> &mut crate::domain::alerts::AlertState {
        &mut self.alerts
    }

    /// The base team-mode RPCs go to: the *local proxy*, not the remote.
    ///
    /// The CLI's catch-all forwards unmatched paths to the configured remote and
    /// injects both headers itself: an IAP ID token in `Authorization` and the
    /// user's access token in `X-Candela-Auth`. Talking to the remote directly
    /// would need a signed ID token this app does not mint, and would fail at
    /// IAP with a 401 that looks like a credential problem.
    fn team_base(&self) -> Option<String> {
        team_proxy_base(&self.config.config)
    }

    /// Fetches the team backend's own usage, models and allowance.
    ///
    /// Runs off the UI thread: it refreshes the ADC token first, which is a
    /// network call on a cold start. The response replaces the snapshot rather
    /// than merging with it, because team numbers and this machine's numbers are
    /// different populations and adding them would be nonsense.
    fn fetch_team(&mut self, base: String, cx: &mut Context<Self>) {
        if self.allowance_in_flight {
            return;
        }
        self.allowance_in_flight = true;

        let environment = match self.dashboard.scope {
            crate::domain::dashboard::UserScope::Global => "global".to_owned(),
            crate::domain::dashboard::UserScope::Personal => String::new(),
        };
        let range = self.dashboard.range;

        let task = cx.background_executor().spawn(async move {
            // No token here on purpose: the proxy adds IAP and user credentials.
            let client = ConnectClient::with_base_url(base);
            let dashboard = team::fetch(&client, "", &environment, range, Timestamp::now())?;

            // Spans are a second RPC, and a failure there must not blank the
            // budget the first one returned: a partial answer beats none.
            let spans = team::fetch_spans(&client, "", Timestamp::now()).unwrap_or_default();

            Ok::<_, crate::services::rpc::RpcError>((dashboard, spans))
        });

        cx.spawn(async move |this, cx| {
            let outcome = task.await;
            this.update(cx, |this, cx| {
                this.allowance_in_flight = false;

                match outcome {
                    Ok((dashboard, spans)) => {
                        this.dashboard.succeed(
                            crate::domain::dashboard::TelemetrySnapshot {
                                summary: dashboard.summary,
                                models: dashboard.models,
                                spans,
                                allowance: dashboard.allowance.unwrap_or_default(),
                                team_mode: true,
                            },
                            Timestamp::now(),
                        );
                        this.check_alerts();
                    }
                    Err(error) => {
                        this.dashboard
                            .fail(crate::domain::dashboard::TelemetryError::Unreachable(
                                error.to_string(),
                            ));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn set_range(&mut self, range: TimeRange, cx: &mut Context<Self>) {
        if self.dashboard.set_range(range) {
            self.refresh(cx);
            cx.notify();
        }
    }

    pub fn toggle_scope(&mut self, cx: &mut Context<Self>) {
        if self.dashboard.toggle_scope() {
            self.refresh(cx);
            cx.notify();
        }
    }
}

fn ttl() -> jiff::SignedDuration {
    jiff::SignedDuration::from_secs(CACHE_TTL.as_secs() as i64)
}

/// A config that could not even be named, used so the store always exists.
fn unreachable_config() -> LoadedConfig {
    let mut config = LoadedConfig::missing(std::path::PathBuf::new());
    config
        .warnings
        .push("could not resolve a config path".to_owned());
    config
}

/// The proxy base for team mode, or `None` when this is a solo config.
///
/// Separate from the store so the rule is testable without a window: team mode
/// talks to the local proxy, and the remote address is the proxy's business.
pub fn team_proxy_base(config: &crate::domain::config::CandelaConfig) -> Option<String> {
    let remote = config.remote.as_deref()?.trim();
    if remote.is_empty() {
        return None;
    }

    Some(config.local_base_url())
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use super::team_proxy_base;
    use crate::domain::config::CandelaConfig;

    #[test]
    fn team_mode_talks_to_the_local_proxy_not_the_remote() {
        let config = CandelaConfig {
            remote: Some("https://team.example".to_owned()),
            port: 9191,
            ..CandelaConfig::default()
        };

        assert_eq!(
            team_proxy_base(&config).as_deref(),
            Some("http://127.0.0.1:9191"),
            "the proxy injects IAP; the remote address is not the app's business"
        );
    }

    #[test]
    fn a_solo_config_has_no_team_base() {
        assert_eq!(team_proxy_base(&CandelaConfig::default()), None);

        let empty_remote = CandelaConfig {
            remote: Some("   ".to_owned()),
            ..CandelaConfig::default()
        };
        assert_eq!(team_proxy_base(&empty_remote), None);
    }
}
