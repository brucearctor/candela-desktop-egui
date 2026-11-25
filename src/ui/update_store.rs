//! The release check, at application scope.
//!
//! The check used to live inside the Settings page, which meant only an open
//! window could know an update existed. The tray has to offer the update too, so
//! the state lives here, survives the window, and both readers observe it.

use gpui_kit::*;

use crate::domain::update::UpdateStatus;
use crate::services::update::{self, Check};

/// Overrides the release feed. A local file server here is how the update path is
/// exercised without publishing a release.
pub const FEED_ENV: &str = "CANDELA_UPDATE_FEED";

pub struct UpdateStore {
    feed: String,
    check: Option<Check>,
    running: bool,
}

impl UpdateStore {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self::with_feed(std::env::var(FEED_ENV).unwrap_or_else(|_| update::RELEASE_FEED.to_owned()))
    }

    /// A store pointed at another feed, for tests and probes.
    pub fn with_feed(feed: impl Into<String>) -> Self {
        Self {
            feed: feed.into(),
            check: None,
            running: false,
        }
    }

    pub fn feed(&self) -> &str {
        &self.feed
    }

    /// Asks the feed, off the UI thread. Concurrent calls are ignored: one check
    /// in flight is enough, and two would race to write the same result.
    pub fn check(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }

        self.running = true;
        self.check = Some(Check {
            status: UpdateStatus::Checking,
            latest: None,
            error: None,
        });
        cx.notify();

        let feed = self.feed.clone();
        let current = update::current_version().to_owned();

        cx.spawn(async move |this, cx| {
            let check = cx
                .background_executor()
                .spawn(async move { update::check(&feed, &current) })
                .await;

            this.update(cx, |this, cx| {
                this.running = false;
                this.check = Some(check);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Records a finished check. The check task and the tests both land here.
    pub fn apply(&mut self, check: Check) {
        self.running = false;
        self.check = Some(check);
    }

    pub fn result(&self) -> Option<&Check> {
        self.check.as_ref()
    }

    pub fn status(&self) -> UpdateStatus {
        self.check.as_ref().map_or(UpdateStatus::Idle, |c| c.status)
    }

    pub fn checking(&self) -> bool {
        self.running
    }

    pub fn error(&self) -> Option<&str> {
        self.check.as_ref()?.error.as_deref()
    }

    /// The advertised version, when it is newer than this build.
    ///
    /// The tray's Update entry and the Settings banner both read this, so they
    /// cannot disagree about whether there is an update.
    pub fn available(&self) -> Option<&str> {
        let check = self.check.as_ref()?;
        (check.status == UpdateStatus::Available)
            .then_some(check.latest.as_deref())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use super::UpdateStore;
    use crate::domain::update::UpdateStatus;
    use crate::services::update::Check;

    fn available(version: &str) -> Check {
        Check {
            status: UpdateStatus::Available,
            latest: Some(version.to_owned()),
            error: None,
        }
    }

    #[test]
    fn a_fresh_store_offers_nothing() {
        let store = UpdateStore::with_feed("http://example.invalid/latest");

        assert_eq!(store.status(), UpdateStatus::Idle);
        assert_eq!(store.available(), None);
        assert!(!store.checking());
        assert_eq!(store.feed(), "http://example.invalid/latest");
    }

    #[test]
    fn an_available_check_reports_the_version() {
        let mut store = UpdateStore::with_feed("feed");
        store.apply(available("9.9.9"));

        assert_eq!(store.status(), UpdateStatus::Available);
        assert_eq!(store.available(), Some("9.9.9"));
        assert!(!store.checking());
    }

    #[test]
    fn an_up_to_date_check_offers_nothing() {
        let mut store = UpdateStore::with_feed("feed");
        store.apply(Check {
            status: UpdateStatus::UpToDate,
            latest: Some("0.9.0".to_owned()),
            error: None,
        });

        assert_eq!(store.status(), UpdateStatus::UpToDate);
        assert_eq!(store.available(), None, "an equal version is not an update");
    }

    #[test]
    fn a_failed_check_keeps_its_reason_and_offers_nothing() {
        let mut store = UpdateStore::with_feed("feed");
        store.apply(Check {
            status: UpdateStatus::Error,
            latest: None,
            error: Some("the release feed answered 503".to_owned()),
        });

        assert_eq!(store.status(), UpdateStatus::Error);
        assert_eq!(store.error(), Some("the release feed answered 503"));
        assert_eq!(store.available(), None);
    }

    #[test]
    fn an_available_result_without_a_version_is_not_an_offer() {
        let mut store = UpdateStore::with_feed("feed");
        store.apply(Check {
            status: UpdateStatus::Available,
            latest: None,
            error: None,
        });

        assert_eq!(store.available(), None);
    }
}
