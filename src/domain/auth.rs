//! Who the app is authenticated as, and how long that lasts.

use std::path::PathBuf;

use jiff::{SignedDuration, Timestamp};

/// The credential kinds that matter to this app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AdcKind {
    /// A person's credentials: refreshable directly against Google's token
    /// endpoint with the client id and secret stored in the file.
    AuthorizedUser,
    ServiceAccount,
    ExternalAccount,
    #[default]
    Unknown,
}

impl AdcKind {
    pub fn parse(raw: &str) -> Self {
        match raw {
            "authorized_user" => Self::AuthorizedUser,
            "service_account" => Self::ServiceAccount,
            "external_account" => Self::ExternalAccount,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AuthorizedUser => "Application Default Credentials",
            Self::ServiceAccount => "Service Account",
            Self::ExternalAccount => "External Account",
            Self::Unknown => "Unknown credential",
        }
    }
}

/// The Application Default Credentials file, as read from disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AdcCredentials {
    pub path: PathBuf,
    pub kind: AdcKind,
    pub client_email: Option<String>,
    pub quota_project: Option<String>,
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    pub refresh_token: Option<String>,
}

impl AdcCredentials {
    /// Only a user credential carries the three fields a direct refresh needs.
    /// A service account signs its own JWT, which is a different flow.
    pub fn can_direct_refresh(&self) -> bool {
        self.kind == AdcKind::AuthorizedUser
            && self.client_id.is_some()
            && self.client_secret.is_some()
            && self.refresh_token.is_some()
    }

    /// The account this file speaks for, when it records one.
    pub fn account(&self) -> Option<&str> {
        self.client_email
            .as_deref()
            .or(self.quota_project.as_deref())
    }
}

/// An access token and the moment it stops working.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenInfo {
    pub access_token: String,
    pub expires_at: Timestamp,
    pub email: Option<String>,
}

impl TokenInfo {
    /// A token is treated as expired a minute early: using one that dies
    /// mid-request turns an auth problem into a mystery 401.
    pub fn is_valid(&self, now: Timestamp) -> bool {
        self.expires_at.duration_since(now) > SignedDuration::from_secs(60)
    }

    pub fn seconds_left(&self, now: Timestamp) -> i64 {
        self.expires_at.duration_since(now).as_secs().max(0)
    }
}

/// A `GOOGLE_APPLICATION_CREDENTIALS` pointing somewhere other than the default
/// file. Worth surfacing: the CLI may be reading a different identity than the
/// app is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialOverride {
    pub path: PathBuf,
}

/// Everything the Diagnostics and Settings pages need to describe identity.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identity {
    pub adc: Option<AdcCredentials>,
    pub token: Option<TokenInfo>,
    pub override_path: Option<CredentialOverride>,
}

impl Identity {
    pub fn is_authenticated(&self, now: Timestamp) -> bool {
        self.token.as_ref().is_some_and(|token| token.is_valid(now))
    }

    /// What to show above the fold: the account when known, else the file kind.
    pub fn account_label(&self) -> String {
        if let Some(token) = &self.token
            && let Some(email) = &token.email
        {
            return email.clone();
        }

        match &self.adc {
            Some(adc) => adc
                .account()
                .map(str::to_owned)
                .unwrap_or_else(|| adc.kind.label().to_owned()),
            None => "not signed in".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn user_adc() -> AdcCredentials {
        AdcCredentials {
            path: "/home/dev/.config/gcloud/application_default_credentials.json".into(),
            kind: AdcKind::AuthorizedUser,
            client_id: Some("id".into()),
            client_secret: Some("secret".into()),
            refresh_token: Some("refresh".into()),
            ..AdcCredentials::default()
        }
    }

    #[test]
    fn only_user_credentials_can_refresh_directly() {
        assert!(user_adc().can_direct_refresh());

        let service_account = AdcCredentials {
            kind: AdcKind::ServiceAccount,
            client_email: Some("sa@proj.iam.gserviceaccount.com".into()),
            ..user_adc()
        };
        assert!(
            !service_account.can_direct_refresh(),
            "a service account signs a JWT instead"
        );

        let incomplete = AdcCredentials {
            refresh_token: None,
            ..user_adc()
        };
        assert!(!incomplete.can_direct_refresh());
    }

    #[test]
    fn a_token_expires_a_minute_early() {
        let token = TokenInfo {
            access_token: "ya29.x".into(),
            expires_at: at("2026-11-25T12:00:00Z"),
            email: None,
        };

        assert!(token.is_valid(at("2026-11-25T11:50:00Z")));
        assert!(
            !token.is_valid(at("2026-11-25T11:59:30Z")),
            "within the skew window counts as expired"
        );
        assert!(!token.is_valid(at("2026-11-25T12:00:00Z")));
        assert_eq!(token.seconds_left(at("2026-11-25T11:00:00Z")), 3_600);
        assert_eq!(token.seconds_left(at("2026-11-25T13:00:00Z")), 0);
    }

    #[test]
    fn the_label_prefers_the_signed_in_email() {
        let identity = Identity {
            adc: Some(AdcCredentials {
                kind: AdcKind::ServiceAccount,
                client_email: Some("sa@proj.iam.gserviceaccount.com".into()),
                ..AdcCredentials::default()
            }),
            token: Some(TokenInfo {
                access_token: "t".into(),
                expires_at: at("2026-11-25T12:00:00Z"),
                email: Some("dev@example.com".into()),
            }),
            override_path: None,
        };

        assert_eq!(identity.account_label(), "dev@example.com");
        assert!(identity.is_authenticated(at("2026-11-25T11:00:00Z")));
        assert!(!identity.is_authenticated(at("2026-11-25T13:00:00Z")));
    }

    #[test]
    fn a_missing_credential_file_says_so_instead_of_showing_a_blank() {
        let identity = Identity::default();
        assert_eq!(identity.account_label(), "not signed in");
        assert!(!identity.is_authenticated(at("2026-11-25T12:00:00Z")));
    }

    #[test]
    fn credential_kinds_parse_from_the_file_spellings() {
        assert_eq!(AdcKind::parse("authorized_user"), AdcKind::AuthorizedUser);
        assert_eq!(AdcKind::parse("service_account"), AdcKind::ServiceAccount);
        assert_eq!(AdcKind::parse("external_account"), AdcKind::ExternalAccount);
        assert_eq!(AdcKind::parse("nonsense"), AdcKind::Unknown);
    }
}
