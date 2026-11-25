//! Sends one budget alert through the app's notifier, so the desktop path can be
//! checked without waiting for a budget to actually cross a threshold.
//!
//! cargo run --example notify-probe

use candela_desktop::domain::alerts::AlertState;
use candela_desktop::domain::budget::Budget;
use candela_desktop::services::notify::{Notifier, SystemNotifier, announce};
use jiff::Timestamp;

fn main() {
    let budget = Budget {
        limit_usd: 10.0,
        spent_usd: 8.4,
        tokens_used: 0,
        period_end: Timestamp::now() + jiff::SignedDuration::from_hours(9),
    };

    let mut state = AlertState::default();
    let due = state.evaluate(&budget);
    println!("thresholds due: {due:?}");

    let sent = announce(&SystemNotifier, &budget, &due);
    println!("delivered: {sent} of {}", due.len());

    if sent == 0 {
        eprintln!(
            "the desktop did not accept the notification; a session bus and a \
             notification daemon (org.freedesktop.Notifications) are both required"
        );
        std::process::exit(1);
    }

    // The same budget again must stay silent, which is the property that keeps
    // a 60s poll from becoming a 60s banner.
    println!("second pass due: {:?}", state.evaluate(&budget));

    let probe = SystemNotifier.notify("Candela", "notification path works");
    println!("probe: {probe:?}");
}
