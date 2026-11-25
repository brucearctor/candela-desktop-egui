//! Desktop notifications.
//!
//! On Linux these go out over D-Bus (`org.freedesktop.Notifications`), which needs
//! no GTK, no main-thread affinity and no app loop. That matters here because GPUI
//! owns the main thread and a GTK integration would fight it. On macOS
//! `notify-rust` uses the native notification centre instead, so this module has no
//! platform branch of its own.
//!
//! The trait exists so the alert path can be tested without a notification daemon
//! and so a platform without D-Bus degrades to a log line instead of a panic.

use crate::domain::alerts::Threshold;
use crate::domain::budget::Budget;

/// Where an alert goes. Implementations must not block for long: this is called
/// from the UI's background executor after a fetch.
pub trait Notifier: Send + Sync {
    fn notify(&self, title: &str, body: &str) -> Result<(), String>;
}

/// Sends through the session's notification daemon.
pub struct SystemNotifier;

impl Notifier for SystemNotifier {
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .appname("Candela")
            .timeout(notify_rust::Timeout::Milliseconds(6_000))
            .show()
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

/// Keeps what it was asked to send, for tests and for a headless run.
#[derive(Default)]
pub struct RecordingNotifier {
    sent: std::sync::Mutex<Vec<(String, String)>>,
}

impl RecordingNotifier {
    pub fn sent(&self) -> Vec<(String, String)> {
        self.sent
            .lock()
            .map(|sent| sent.clone())
            .unwrap_or_default()
    }
}

impl Notifier for RecordingNotifier {
    fn notify(&self, title: &str, body: &str) -> Result<(), String> {
        self.sent
            .lock()
            .map_err(|_| "notifier lock poisoned".to_owned())?
            .push((title.to_owned(), body.to_owned()));
        Ok(())
    }
}

/// Announces each due threshold, returning how many actually went out.
///
/// A failed notification is reported, not retried and not fatal: the budget is
/// still exhausted whether or not a desktop chose to show a banner.
pub fn announce(notifier: &dyn Notifier, budget: &Budget, due: &[Threshold]) -> usize {
    let mut sent = 0;

    for threshold in due {
        match notifier.notify(threshold.title(), &threshold.body(budget)) {
            Ok(()) => sent += 1,
            Err(error) => {
                eprintln!("candela: notification failed: {error}");
            }
        }
    }

    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    fn budget() -> Budget {
        Budget {
            limit_usd: 10.0,
            spent_usd: 8.5,
            tokens_used: 0,
            period_end: "2026-11-26T00:00:00Z".parse::<Timestamp>().unwrap(),
        }
    }

    #[test]
    fn one_banner_per_due_threshold() {
        let notifier = RecordingNotifier::default();
        let sent = announce(&notifier, &budget(), &[Threshold::NearLimit]);

        assert_eq!(sent, 1);
        let sent = notifier.sent();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].0.contains("80%"), "{}", sent[0].0);
        assert!(sent[0].1.contains("$8.50"), "{}", sent[0].1);
    }

    #[test]
    fn nothing_due_sends_nothing() {
        let notifier = RecordingNotifier::default();
        assert_eq!(announce(&notifier, &budget(), &[]), 0);
        assert!(notifier.sent().is_empty());
    }

    #[test]
    fn both_thresholds_send_two_banners_in_order() {
        let notifier = RecordingNotifier::default();
        let sent = announce(
            &notifier,
            &budget(),
            &[Threshold::NearLimit, Threshold::Exhausted],
        );

        assert_eq!(sent, 2);
        let bodies = notifier.sent();
        assert!(bodies[0].0.contains("80%"), "{}", bodies[0].0);
        assert!(bodies[1].0.contains("exhausted"), "{}", bodies[1].0);
    }

    /// Without a notification daemon the system notifier must report, not panic.
    /// On this machine that is the normal case inside a headless test.
    #[test]
    fn a_missing_daemon_is_an_error_value_not_a_crash() {
        let outcome = SystemNotifier.notify("probe", "no daemon needed");
        if let Err(error) = outcome {
            assert!(!error.is_empty(), "the reason should say something");
        }
    }
}
