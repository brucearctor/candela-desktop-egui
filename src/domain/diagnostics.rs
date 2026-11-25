//! Diagnostic checks and their results.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Running,
    Pass,
    Warn,
    Fail,
    Info,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Pass => "pass",
            Self::Warn => "warn",
            Self::Fail => "fail",
            Self::Info => "info",
        }
    }

    /// True for the statuses that mean "fix this".
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Fail)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiagnosticEntry {
    pub label: String,
    pub status: CheckStatus,
    pub detail: Option<String>,
}

impl DiagnosticEntry {
    pub fn new(label: impl Into<String>, status: CheckStatus, detail: Option<String>) -> Self {
        Self {
            label: label.into(),
            status,
            detail,
        }
    }

    pub fn pass(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(label, CheckStatus::Pass, Some(detail.into()))
    }

    pub fn warn(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(label, CheckStatus::Warn, Some(detail.into()))
    }

    pub fn fail(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(label, CheckStatus::Fail, Some(detail.into()))
    }

    pub fn info(label: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(label, CheckStatus::Info, Some(detail.into()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub passed: usize,
    pub warned: usize,
    pub failed: usize,
}

impl Summary {
    pub fn of(entries: &[DiagnosticEntry]) -> Self {
        let mut summary = Self::default();
        for entry in entries {
            match entry.status {
                CheckStatus::Pass => summary.passed += 1,
                CheckStatus::Warn => summary.warned += 1,
                CheckStatus::Fail => summary.failed += 1,
                CheckStatus::Running | CheckStatus::Info => {}
            }
        }
        summary
    }

    /// One line for the header, phrased so a reader knows whether to act.
    pub fn headline(&self) -> String {
        if self.failed > 0 {
            format!("{} failed", self.failed)
        } else if self.warned > 0 {
            format!("{} warning(s)", self.warned)
        } else if self.passed == 0 {
            "not run".to_owned()
        } else {
            "all checks passed".to_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_counts_only_decisions() {
        let entries = [
            DiagnosticEntry::pass("a", "ok"),
            DiagnosticEntry::warn("b", "meh"),
            DiagnosticEntry::fail("c", "no"),
            DiagnosticEntry::new("d", CheckStatus::Running, None),
            DiagnosticEntry::info("e", "fyi"),
        ];

        let summary = Summary::of(&entries);
        assert_eq!(summary.passed, 1);
        assert_eq!(summary.warned, 1);
        assert_eq!(summary.failed, 1);
        assert_eq!(summary.headline(), "1 failed");
    }

    #[test]
    fn a_warning_without_failures_is_the_headline() {
        let summary = Summary::of(&[DiagnosticEntry::warn("a", "meh")]);
        assert_eq!(summary.headline(), "1 warning(s)");
    }

    #[test]
    fn a_clean_run_says_so_and_an_empty_run_does_not() {
        assert_eq!(
            Summary::of(&[DiagnosticEntry::pass("a", "ok")]).headline(),
            "all checks passed"
        );
        assert_eq!(Summary::default().headline(), "not run");
    }

    #[test]
    fn only_fail_is_a_failure() {
        assert!(CheckStatus::Fail.is_failure());
        assert!(!CheckStatus::Warn.is_failure());
        assert!(!CheckStatus::Info.is_failure());
    }
}
