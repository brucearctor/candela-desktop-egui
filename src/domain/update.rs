//! How the app was installed, and what that means for updating it.

use std::path::Path;

/// Where this copy came from. Detected once and cached by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallChannel {
    /// A Homebrew cask or formula. The only channel this app can upgrade itself.
    Homebrew,
    /// A Nix profile install.
    Nix,
    /// Downloaded from the releases page.
    Direct,
    Unknown,
}

impl InstallChannel {
    /// What to do about an available update, in the words the user needs.
    pub fn instructions(self) -> &'static str {
        match self {
            Self::Homebrew => "Run `brew upgrade --cask candelahq/tap/candela-desktop`.",
            Self::Nix => "Run `nix profile upgrade candela-desktop`.",
            Self::Direct => "Download the new version from the releases page.",
            Self::Unknown => "Reinstall from the releases page to update.",
        }
    }

    /// Whether this app can perform the upgrade itself.
    pub fn can_self_upgrade(self) -> bool {
        matches!(self, Self::Homebrew)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Homebrew => "Homebrew",
            Self::Nix => "Nix",
            Self::Direct => "Direct download",
            Self::Unknown => "Unknown",
        }
    }
}

pub const RELEASES_URL: &str = "https://github.com/candelahq/candela-desktop/releases";

/// The cask this app ships as.
pub const CASK: &str = "candelahq/tap/candela-desktop";

/// Detects the channel from the executable's path plus the presence of a
/// Homebrew cask receipt.
///
/// The receipt check exists because a cask install copies the app to
/// `/Applications` (or `/usr/bin`), so the path alone cannot tell.
pub fn detect_channel(executable: &Path, has_cask_receipt: bool) -> InstallChannel {
    let path = executable.to_string_lossy();

    if path.contains("/Caskroom/")
        || path.contains("/homebrew/")
        || path.contains("/linuxbrew/")
        || path.contains("/Cellar/")
    {
        return InstallChannel::Homebrew;
    }
    if path.contains("/nix/store/") {
        return InstallChannel::Nix;
    }
    if has_cask_receipt {
        return InstallChannel::Homebrew;
    }

    InstallChannel::Direct
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Available,
    UpToDate,
    Error,
}

impl UpdateStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "not checked",
            Self::Checking => "checking…",
            Self::Available => "update available",
            Self::UpToDate => "up to date",
            Self::Error => "check failed",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_caskroom_path_is_homebrew() {
        assert_eq!(
            detect_channel(
                &PathBuf::from("/opt/homebrew/Caskroom/candela-desktop/0.8.2/Candela.app"),
                false
            ),
            InstallChannel::Homebrew
        );
    }

    #[test]
    fn a_linux_homebrew_path_is_homebrew() {
        assert_eq!(
            detect_channel(
                &PathBuf::from("/home/linuxbrew/.linuxbrew/bin/candela-desktop"),
                false
            ),
            InstallChannel::Homebrew
        );
    }

    #[test]
    fn a_nix_store_path_is_nix() {
        assert_eq!(
            detect_channel(
                &PathBuf::from("/nix/store/abc123-candela-desktop/bin/candela"),
                false
            ),
            InstallChannel::Nix
        );
    }

    #[test]
    fn a_copied_app_is_homebrew_only_with_a_receipt() {
        let applications = PathBuf::from("/Applications/Candela.app/Contents/MacOS/Candela");

        assert_eq!(
            detect_channel(&applications, true),
            InstallChannel::Homebrew,
            "the receipt is the only evidence left after a cask copies the app"
        );
        assert_eq!(detect_channel(&applications, false), InstallChannel::Direct);
    }

    #[test]
    fn only_homebrew_offers_to_upgrade_itself() {
        assert!(InstallChannel::Homebrew.can_self_upgrade());
        assert!(!InstallChannel::Nix.can_self_upgrade());
        assert!(!InstallChannel::Direct.can_self_upgrade());
        assert!(!InstallChannel::Unknown.can_self_upgrade());
    }

    #[test]
    fn every_channel_says_what_to_do_in_its_own_terms() {
        for channel in [
            InstallChannel::Homebrew,
            InstallChannel::Nix,
            InstallChannel::Direct,
            InstallChannel::Unknown,
        ] {
            let instructions = channel.instructions();
            assert!(!instructions.is_empty(), "{channel:?} says nothing");
            assert!(!channel.label().is_empty());
        }

        assert!(
            InstallChannel::Homebrew
                .instructions()
                .contains("brew upgrade")
        );
        assert!(InstallChannel::Nix.instructions().contains("nix profile"));
        assert!(
            InstallChannel::Direct
                .instructions()
                .contains("releases page")
        );
    }
}
