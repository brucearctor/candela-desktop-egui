//! The dashboard's owner: config, the fetch, and the poll timer.
//!
//! This is the only place that talks to the local proxy on behalf of the
//! screens. Pages read [`DashboardStore::dashboard`] and call its intent
//! methods; they never build a request.

use std::time::Duration;

use gpui_kit::*;
use jiff::Timestamp;

use crate::domain::dashboard::Dashboard;
use crate::domain::usage::TimeRange;
use crate::services::config::{ConfigStore, LoadedConfig};
use crate::services::local_api::{LocalApi, MAX_SPANS, snapshot_from_spans};
use crate::services::paths::Paths;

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

    /// Builds a store against an explicit endpoint. Tests use it to point at a
    /// fixture server, or at a closed port to pin the error state.
    pub fn with_api(api: LocalApi, config: LoadedConfig) -> Self {
        Self {
            api,
            config,
            dashboard: Dashboard::default(),
            fetch_id: 0,
        }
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

    pub fn proxy_url(&self) -> String {
        self.config.config.local_base_url()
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
                    Ok(snapshot) => this.dashboard.succeed(snapshot, Timestamp::now()),
                    Err(error) => this.dashboard.fail(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();

        cx.notify();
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
