//! Budget threshold alerts.
//!
//! The app raises a notification once when spend crosses 80% and once when it
//! crosses 100%. Two properties matter more than the percentages: it must not
//! repeat every poll for the same crossing, and it must re-arm when the budget
//! period resets. Both live here, so they are testable without a desktop.

use super::budget::Budget;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Threshold {
    NearLimit,
    Exhausted,
}

impl Threshold {
    pub fn fraction(self) -> f64 {
        match self {
            Self::NearLimit => 0.8,
            Self::Exhausted => 1.0,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::NearLimit => "Candela: 80% of today's budget used",
            Self::Exhausted => "Candela: budget exhausted",
        }
    }

    pub fn body(self, budget: &Budget) -> String {
        match self {
            Self::NearLimit => format!(
                "${:.2} of ${:.2} spent. ${:.2} left before the reset.",
                budget.spent_usd,
                budget.limit_usd,
                budget.remaining_usd()
            ),
            Self::Exhausted => format!(
                "${:.2} of ${:.2} spent. Calls may be refused until the reset.",
                budget.spent_usd, budget.limit_usd
            ),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlertState {
    /// The period these announcements belong to, as a reset instant.
    period_end: Option<jiff::Timestamp>,
    fired: Vec<Threshold>,
}

impl AlertState {
    /// A new period clears the slate first: a fresh day owes the reader a fresh
    /// warning, and carrying yesterday's "already told them" would silence it.
    pub fn evaluate(&mut self, budget: &Budget) -> Vec<Threshold> {
        if self.period_end != budget.period_end {
            self.period_end = budget.period_end;
            self.fired.clear();
        }

        let used = budget.used_fraction();
        // A threshold that is no longer met must re-arm. This is the de-dup key
        // when the server sends no period anchor, and it also catches a limit
        // raised mid-period.
        self.fired.retain(|threshold| used >= threshold.fraction());
        let mut due = Vec::new();

        for threshold in [Threshold::NearLimit, Threshold::Exhausted] {
            // `>=` on the fraction, not on the dollar amounts, so a limit that
            // changed mid-period still behaves.
            if used >= threshold.fraction() && !self.fired.contains(&threshold) {
                self.fired.push(threshold);
                due.push(threshold);
            }
        }

        due
    }

    pub fn fired(&self) -> &[Threshold] {
        &self.fired
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::Timestamp;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn budget(spent: f64, limit: f64) -> Budget {
        Budget {
            limit_usd: limit,
            spent_usd: spent,
            tokens_used: 0,
            period_end: Some(at("2026-11-26T00:00:00Z")),
        }
    }

    #[test]
    fn nothing_fires_below_eighty_percent() {
        let mut state = AlertState::default();
        assert!(state.evaluate(&budget(7.99, 10.0)).is_empty());
        assert!(state.fired().is_empty());
    }

    #[test]
    fn eighty_percent_fires_once_and_stays_quiet_afterwards() {
        let mut state = AlertState::default();

        assert_eq!(state.evaluate(&budget(8.0, 10.0)), [Threshold::NearLimit]);
        assert_eq!(
            state.evaluate(&budget(8.5, 10.0)),
            [],
            "a second poll in the same crossing must not re-alert"
        );
    }

    #[test]
    fn crossing_both_at_once_announces_both_in_order() {
        let mut state = AlertState::default();
        assert_eq!(
            state.evaluate(&budget(12.0, 10.0)),
            [Threshold::NearLimit, Threshold::Exhausted]
        );
        assert!(state.evaluate(&budget(12.0, 10.0)).is_empty());
    }

    #[test]
    fn exhaustion_fires_after_near_limit_when_they_are_crossed_separately() {
        let mut state = AlertState::default();

        assert_eq!(state.evaluate(&budget(9.0, 10.0)), [Threshold::NearLimit]);
        assert_eq!(state.evaluate(&budget(10.0, 10.0)), [Threshold::Exhausted]);
    }

    #[test]
    fn an_unanchored_period_de_dups_and_rearms_only_when_spend_drops() {
        let unanchored = |spent: f64| Budget {
            limit_usd: 10.0,
            spent_usd: spent,
            tokens_used: 0,
            period_end: None,
        };

        let mut state = AlertState::default();
        assert_eq!(state.evaluate(&unanchored(8.5)), [Threshold::NearLimit]);
        assert_eq!(
            state.evaluate(&unanchored(8.6)),
            [],
            "without a server anchor, the same crossing must still stay quiet"
        );

        assert!(state.evaluate(&unanchored(7.0)).is_empty());
        assert_eq!(
            state.evaluate(&unanchored(8.5)),
            [Threshold::NearLimit],
            "spend below the threshold re-arms it"
        );
    }

    #[test]
    fn a_new_period_re_arms_both_thresholds() {
        let mut state = AlertState::default();
        state.evaluate(&budget(10.0, 10.0));
        assert_eq!(state.fired().len(), 2);

        let next_day = Budget {
            period_end: Some(at("2026-11-27T00:00:00Z")),
            ..budget(9.0, 10.0)
        };
        assert_eq!(state.evaluate(&next_day), [Threshold::NearLimit]);
    }

    #[test]
    fn a_zero_limit_never_fires() {
        let mut state = AlertState::default();
        assert!(state.evaluate(&budget(0.0, 0.0)).is_empty());
    }

    #[test]
    fn the_messages_carry_the_numbers_a_reader_needs() {
        let near = Threshold::NearLimit.body(&budget(8.0, 10.0));
        assert!(near.contains("$8.00"), "{near}");
        assert!(near.contains("$2.00 left"), "{near}");

        let out = Threshold::Exhausted.body(&budget(10.0, 10.0));
        assert!(out.contains("refused"), "{out}");
    }
}
