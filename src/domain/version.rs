//! Version comparison for the update check.
//!
//! Semver precedence, not string order: `0.10.0` is newer than `0.9.9`, which
//! lexicographic comparison gets backwards. Pre-release ordering is included
//! because a `-beta` tag must not outrank the release it precedes.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Pre-release identifiers, e.g. `beta.2`.
    pub pre: Vec<String>,
}

impl Version {
    /// Parses `1.2.3`, `v1.2.3`, `1.2.3-beta.2`. Build metadata after `+` is
    /// dropped: semver says it does not affect precedence, and brew and GitHub
    /// both use it for things like commit counts.
    pub fn parse(raw: &str) -> Option<Self> {
        let cleaned = clean(raw);
        let core = cleaned.split('+').next().unwrap_or_default();

        let (numbers, pre) = match core.split_once('-') {
            Some((numbers, pre)) => (numbers, pre),
            None => (core, ""),
        };

        let mut parts = numbers.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().unwrap_or("0").parse().ok()?;
        let patch = parts.next().unwrap_or("0").parse().ok()?;
        if parts.next().is_some() {
            return None;
        }

        Some(Self {
            major,
            minor,
            patch,
            pre: pre
                .split('.')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }

    /// Semver precedence: numbers first, then a release outranks its
    /// pre-releases, then identifiers compared numerically when both are numeric.
    pub fn is_newer_than(&self, other: &Self) -> bool {
        match (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)) {
            std::cmp::Ordering::Greater => return true,
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Equal => {}
        }

        match (self.pre.is_empty(), other.pre.is_empty()) {
            (true, true) => false,
            // A release outranks any pre-release of the same numbers.
            (true, false) => true,
            (false, true) => false,
            (false, false) => compare_pre(&self.pre, &other.pre) == std::cmp::Ordering::Greater,
        }
    }
}

fn compare_pre(left: &[String], right: &[String]) -> std::cmp::Ordering {
    use std::cmp::Ordering;

    for (a, b) in left.iter().zip(right.iter()) {
        let ordering = match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            // Numeric identifiers rank below alphanumeric ones.
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => a.cmp(b),
        };

        if ordering != Ordering::Equal {
            return ordering;
        }
    }

    left.len().cmp(&right.len())
}

/// Trims and strips a leading `v`, the spelling used by git tags.
pub fn clean(raw: &str) -> String {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);

    without_v.to_owned()
}

/// Whether `candidate` is newer than `current`.
///
/// An unparsable version is never newer: a bad tag must not prompt an upgrade
/// into something unknown.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Some(candidate), Some(current)) => candidate.is_newer_than(&current),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeric_components_compare_as_numbers_not_strings() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.9.9", "0.10.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("2.0.0", "1.999.999"));
    }

    #[test]
    fn a_leading_v_is_accepted_on_either_side() {
        assert!(is_newer("v0.9.0", "0.8.2"));
        assert!(is_newer("0.9.0", "v0.8.2"));
        assert!(!is_newer("v0.8.2", "0.8.2"));
    }

    #[test]
    fn build_metadata_is_ignored() {
        assert!(!is_newer("0.9.0+12", "0.9.0"));
        assert!(is_newer("0.9.0+99", "0.8.0+1"));
    }

    #[test]
    fn equal_versions_are_not_newer() {
        assert!(!is_newer("0.8.2", "0.8.2"));
        assert!(!is_newer(" 0.8.2 ", "v0.8.2"));
    }

    #[test]
    fn a_release_outranks_its_own_pre_releases() {
        assert!(is_newer("0.9.0", "0.9.0-beta.1"));
        assert!(!is_newer("0.9.0-beta.1", "0.9.0"));
    }

    #[test]
    fn pre_release_identifiers_order_by_semver_rules() {
        assert!(is_newer("0.9.0-beta.2", "0.9.0-beta.1"));
        assert!(
            is_newer("0.9.0-beta.10", "0.9.0-beta.9"),
            "numeric, not lexical"
        );
        assert!(is_newer("0.9.0-beta", "0.9.0-alpha"));
        assert!(
            is_newer("0.9.0-beta.1", "0.9.0-beta"),
            "more identifiers wins"
        );
        // Numeric identifiers rank below alphanumeric ones.
        assert!(is_newer("0.9.0-alpha.x", "0.9.0-alpha.1"));
    }

    #[test]
    fn partial_versions_are_accepted() {
        assert!(is_newer("1", "0.9.9"));
        assert!(is_newer("1.1", "1.0.9"));
        assert_eq!(Version::parse("1.2").unwrap().patch, 0);
    }

    #[test]
    fn nonsense_is_never_newer() {
        assert!(!is_newer("banana", "0.8.2"));
        assert!(!is_newer("0.9.0", "banana"));
        assert!(!is_newer("", "0.8.2"));
        assert!(!is_newer("1.2.3.4", "1.2.3"));
    }

    #[test]
    fn cleaning_handles_the_spellings_git_tags_use() {
        assert_eq!(clean("v0.8.2"), "0.8.2");
        assert_eq!(clean(" V1.0.0 "), "1.0.0");
        assert_eq!(clean("0.8.2"), "0.8.2");
    }
}
