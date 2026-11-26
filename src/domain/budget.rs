//! Budget and grant value objects.
//!
//! Spend flows through a waterfall: the recurring budget first, then grants as
//! overflow once it is exhausted. The backend reports the two pools separately,
//! so the UI shows both bars rather than one merged total.

use jiff::{SignedDuration, Timestamp};

#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    pub limit_usd: f64,
    pub spent_usd: f64,
    pub tokens_used: u64,
    /// Absent when the server did not send a period anchor. The daily budget
    /// contract puts the reset at 00:00 UTC, so the UI says that instead of
    /// inventing a countdown from "now".
    pub period_end: Option<Timestamp>,
}

impl Budget {
    /// Remaining allowance, floored at zero. Overspend is real, but a negative
    /// "remaining" reads as a UI bug rather than as information.
    pub fn remaining_usd(&self) -> f64 {
        (self.limit_usd - self.spent_usd).max(0.0)
    }

    /// Consumed fraction in `0.0..=1.0`. A zero limit has no fraction, so it
    /// reports `0.0` instead of dividing by zero.
    pub fn used_fraction(&self) -> f64 {
        if self.limit_usd > 0.0 {
            (self.spent_usd / self.limit_usd).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn is_near_limit(&self) -> bool {
        self.used_fraction() >= 0.8
    }

    pub fn is_exhausted(&self) -> bool {
        self.spent_usd >= self.limit_usd
    }

    pub fn reset_label(&self, now: Timestamp) -> String {
        let Some(period_end) = self.period_end else {
            return "resets daily at 00:00 UTC".to_owned();
        };
        let remaining = period_end.duration_since(now);
        if remaining.is_negative() {
            return "resetting".to_owned();
        }
        let hours = remaining.as_hours();
        if hours >= 1 {
            format!("resets in {}h {}m", hours, remaining.as_mins() % 60)
        } else {
            format!("resets in {}m", remaining.as_mins())
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Grant {
    pub id: String,
    pub amount_usd: f64,
    pub spent_usd: f64,
    pub reason: String,
    pub granted_by: String,
    /// `None` means the grant never expires.
    pub expires_at: Option<Timestamp>,
}

impl Grant {
    pub fn remaining_usd(&self) -> f64 {
        (self.amount_usd - self.spent_usd).max(0.0)
    }

    pub fn used_fraction(&self) -> f64 {
        if self.amount_usd > 0.0 {
            (self.spent_usd / self.amount_usd).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn is_expiring_soon(&self, now: Timestamp) -> bool {
        self.expires_at
            .is_some_and(|expires| expires.duration_since(now) < SignedDuration::from_hours(24 * 7))
    }

    pub fn is_exhausted(&self) -> bool {
        self.spent_usd >= self.amount_usd
    }

    pub fn display_label(&self) -> &str {
        if self.reason.is_empty() {
            "Grant"
        } else {
            &self.reason
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Allowance {
    pub budget: Option<Budget>,
    pub grants: Vec<Grant>,
    /// The server's own combined remaining figure, when it sent one. It is
    /// authoritative: it counts active grants and does not floor the budget at
    /// zero, which the recomputation below has to do for display.
    pub server_total_remaining_usd: Option<f64>,
}

impl Allowance {
    pub fn total_remaining_usd(&self) -> f64 {
        if let Some(total) = self.server_total_remaining_usd {
            return total;
        }

        let grant_remaining: f64 = self.grants.iter().map(Grant::remaining_usd).sum();
        self.budget
            .as_ref()
            .map_or(grant_remaining, |b| b.remaining_usd() + grant_remaining)
    }

    pub fn active_grants(&self, now: Timestamp) -> impl Iterator<Item = &Grant> {
        self.grants.iter().filter(move |grant| {
            !grant.is_exhausted()
                && grant
                    .expires_at
                    .is_none_or(|expires| expires.duration_since(now).as_secs() > 0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn remaining_never_goes_negative() {
        assert_eq!(budget(12.0, 10.0).remaining_usd(), 0.0);
        assert_eq!(budget(4.0, 10.0).remaining_usd(), 6.0);
    }

    #[test]
    fn used_fraction_is_clamped_and_safe_at_zero_limit() {
        assert_eq!(budget(15.0, 10.0).used_fraction(), 1.0);
        assert_eq!(budget(0.0, 0.0).used_fraction(), 0.0);
    }

    #[test]
    fn near_limit_trips_at_eighty_percent() {
        assert!(!budget(7.99, 10.0).is_near_limit());
        assert!(budget(8.0, 10.0).is_near_limit());
        assert!(budget(10.0, 10.0).is_exhausted());
    }

    #[test]
    fn reset_label_counts_down_then_reports_resetting() {
        let now = at("2026-11-25T20:48:00Z");
        assert_eq!(budget(0.0, 10.0).reset_label(now), "resets in 3h 12m");
        assert_eq!(
            budget(0.0, 10.0).reset_label(at("2026-11-25T23:30:00Z")),
            "resets in 30m"
        );
        assert_eq!(
            budget(0.0, 10.0).reset_label(at("2026-11-26T00:00:01Z")),
            "resetting"
        );
    }

    #[test]
    fn expiring_soon_looks_forward_seven_days() {
        let now = at("2026-11-25T00:00:00Z");
        let grant = |expires: Option<&str>| Grant {
            id: "g".into(),
            amount_usd: 10.0,
            spent_usd: 0.0,
            reason: "Onboarding bonus".into(),
            granted_by: "admin@example.com".into(),
            expires_at: expires.map(at),
        };

        assert!(!grant(None).is_expiring_soon(now));
        assert!(!grant(Some("2026-12-05T00:00:00Z")).is_expiring_soon(now));
        assert!(grant(Some("2026-11-30T00:00:00Z")).is_expiring_soon(now));
        assert!(grant(Some("2026-11-01T00:00:00Z")).is_expiring_soon(now));
    }

    #[test]
    fn total_remaining_adds_grants_to_budget() {
        let allowance = Allowance {
            server_total_remaining_usd: None,
            budget: Some(budget(4.0, 10.0)),
            grants: vec![
                Grant {
                    id: "a".into(),
                    amount_usd: 5.0,
                    spent_usd: 2.0,
                    reason: String::new(),
                    granted_by: String::new(),
                    expires_at: None,
                },
                Grant {
                    id: "b".into(),
                    amount_usd: 5.0,
                    spent_usd: 5.0,
                    reason: String::new(),
                    granted_by: String::new(),
                    expires_at: None,
                },
            ],
        };
        assert_eq!(allowance.total_remaining_usd(), 9.0);
        assert_eq!(
            allowance.active_grants(at("2026-11-25T00:00:00Z")).count(),
            1
        );
    }

    #[test]
    fn grant_label_falls_back_when_reason_blank() {
        let mut grant = Grant {
            id: "g".into(),
            amount_usd: 1.0,
            spent_usd: 0.0,
            reason: String::new(),
            granted_by: String::new(),
            expires_at: None,
        };
        assert_eq!(grant.display_label(), "Grant");
        grant.reason = "Onboarding bonus".into();
        assert_eq!(grant.display_label(), "Onboarding bonus");
    }
}
