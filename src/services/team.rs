//! The team backend's budget and grants.
//!
//! Team mode is the only mode with a server-side budget, so this is the only
//! place an allowance comes from. The RPC is `GetDashboardData` with
//! `include_budget`, called directly against the configured remote with the
//! caller's access token; the local proxy does not serve this service.

use jiff::Timestamp;

use crate::domain::budget::{Allowance, Budget, Grant};
use crate::protos::candela::types::BudgetPeriod;
use crate::protos::candela::v1::{GetDashboardDataRequest, GetDashboardDataResponse};
use crate::services::rpc::{ConnectClient, RpcError};

pub const SERVICE: &str = "candela.v1.DashboardService";

/// Fetches the allowance for this user.
///
/// `environment` is `"global"` for a team-wide view and empty for the caller's
/// own budget, matching what the server expects.
pub fn fetch_allowance(
    client: &ConnectClient,
    project_id: &str,
    environment: &str,
    now: Timestamp,
) -> Result<Option<Allowance>, RpcError> {
    let response: GetDashboardDataResponse = client.unary(
        SERVICE,
        "GetDashboardData",
        &GetDashboardDataRequest {
            project_id: project_id.to_owned(),
            environment: environment.to_owned(),
            include_budget: true,
            ..Default::default()
        },
    )?;

    Ok(allowance_from(&response, now))
}

/// Maps a response into domain budget values. `None` when the server did not
/// include a budget context: that is "no budget", not "zero budget".
pub fn allowance_from(response: &GetDashboardDataResponse, now: Timestamp) -> Option<Allowance> {
    let context = response.budget_context.as_option()?;

    let budget = context.budget.as_option().map(|raw| Budget {
        limit_usd: raw.limit_usd,
        spent_usd: raw.spent_usd,
        tokens_used: u64::try_from(raw.tokens_used).unwrap_or(0),
        period_end: period_end(&raw.period_key, raw.period_type.as_known(), now),
    });

    let grants = context
        .active_grants
        .iter()
        .map(|raw| Grant {
            id: raw.id.clone(),
            amount_usd: raw.amount_usd,
            spent_usd: raw.spent_usd,
            reason: raw.reason.clone(),
            granted_by: raw.granted_by.clone(),
            // The wire type carries no expiry, so a grant is treated as
            // unexpiring rather than given an invented deadline.
            expires_at: None,
        })
        .collect();

    Some(Allowance { budget, grants })
}

/// Turns `period_key` into the moment the period resets.
///
/// A daily budget keyed `2026-11-25` resets at the next UTC midnight. An
/// unexpected key falls back to a day from now, which keeps the countdown honest
/// rather than displaying a reset in the past.
fn period_end(period_key: &str, period: Option<BudgetPeriod>, now: Timestamp) -> Timestamp {
    if period == Some(BudgetPeriod::Daily)
        && let Ok(date) = period_key.parse::<jiff::civil::Date>()
    {
        if let Ok(tomorrow) = date.tomorrow()
            && let Ok(midnight) = tomorrow
                .at(0, 0, 0, 0)
                .to_zoned_datetime(jiff::tz::TimeZone::UTC)
        {
            return midnight.timestamp();
        }

        return now + jiff::SignedDuration::from_hours(24);
    }

    now + jiff::SignedDuration::from_hours(24)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protos::candela::types::{BudgetGrant, UserBudget};
    use crate::protos::candela::v1::get_dashboard_data_response::BudgetContext;
    use buffa::Message as _;
    use buffa::MessageField;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn response(context: Option<BudgetContext>) -> GetDashboardDataResponse {
        GetDashboardDataResponse {
            budget_context: context.map(MessageField::some).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn context() -> BudgetContext {
        BudgetContext {
            budget: MessageField::some(UserBudget {
                user_id: "u1".into(),
                limit_usd: 20.0,
                spent_usd: 7.5,
                tokens_used: 120_000,
                period_type: BudgetPeriod::Daily.into(),
                period_key: "2026-11-25".into(),
                ..Default::default()
            }),
            total_remaining_usd: 17.0,
            active_grants: vec![BudgetGrant {
                id: "g1".into(),
                user_id: "u1".into(),
                amount_usd: 5.0,
                spent_usd: 0.5,
                reason: "Onboarding bonus".into(),
                granted_by: "admin@example.com".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_budget_and_its_grants_map_to_domain_values() {
        let allowance = allowance_from(&response(Some(context())), at("2026-11-25T12:00:00Z"))
            .expect("budget context present");

        let budget = allowance.budget.unwrap();
        assert_eq!(budget.limit_usd, 20.0);
        assert_eq!(budget.spent_usd, 7.5);
        assert_eq!(budget.tokens_used, 120_000);
        assert_eq!(
            budget.period_end,
            at("2026-11-26T00:00:00Z"),
            "a daily budget keyed 2026-11-25 resets at the next UTC midnight"
        );

        assert_eq!(allowance.grants.len(), 1);
        let grant = &allowance.grants[0];
        assert_eq!(grant.display_label(), "Onboarding bonus");
        assert_eq!(grant.remaining_usd(), 4.5);
        assert_eq!(grant.expires_at, None, "the wire type carries no expiry");
    }

    #[test]
    fn a_missing_context_means_no_budget_not_zero_budget() {
        assert_eq!(
            allowance_from(&response(None), at("2026-11-25T12:00:00Z")),
            None
        );
    }

    #[test]
    fn a_context_without_a_budget_still_carries_its_grants() {
        let mut context = context();
        context.budget = MessageField::none();

        let allowance =
            allowance_from(&response(Some(context)), at("2026-11-25T12:00:00Z")).unwrap();
        assert!(allowance.budget.is_none());
        assert_eq!(allowance.grants.len(), 1);
        assert_eq!(allowance.total_remaining_usd(), 4.5);
    }

    #[test]
    fn an_unexpected_period_key_falls_back_to_a_day_from_now() {
        let mut context = context();
        context.budget = MessageField::some(UserBudget {
            period_key: "sometime".into(),
            period_type: BudgetPeriod::Daily.into(),
            ..Default::default()
        });

        let now = at("2026-11-25T12:00:00Z");
        let allowance = allowance_from(&response(Some(context)), now).unwrap();
        assert_eq!(
            allowance.budget.unwrap().period_end,
            at("2026-11-26T12:00:00Z")
        );
    }

    /// The full path over real HTTP with real protobuf: the client sends
    /// `GetDashboardData` with `include_budget`, and decodes the budget back.
    #[test]
    fn the_rpc_round_trips_over_http() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let body = response(Some(context())).encode_to_vec();

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while stream.read(&mut byte).unwrap_or(0) == 1 {
                    head.push(byte[0]);
                    if head.ends_with(b"\r\n\r\n") {
                        break;
                    }
                }
                let head_text = String::from_utf8_lossy(&head).to_string();
                let length = head_text
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut request = vec![0u8; length];
                if length > 0 {
                    let _ = stream.read_exact(&mut request);
                }
                let _ = tx.send((head_text, request));

                let mut reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/proto\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"))
            .with_bearer("ya29.test");
        let allowance = fetch_allowance(&client, "proj", "", at("2026-11-25T12:00:00Z"))
            .unwrap()
            .expect("budget present");

        assert_eq!(allowance.budget.unwrap().spent_usd, 7.5);
        assert_eq!(allowance.grants.len(), 1);

        let (head, body) = rx.recv().unwrap();
        assert!(
            head.starts_with("POST /candela.v1.DashboardService/GetDashboardData"),
            "{head}"
        );
        assert!(
            head.to_lowercase()
                .contains("authorization: bearer ya29.test"),
            "team mode must carry the access token: {head}"
        );
        assert!(!body.is_empty(), "the request must encode include_budget");
    }

    #[test]
    fn a_refused_call_is_an_auth_error_not_an_empty_budget() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let body = br#"{"code":"unauthenticated","message":"token expired"}"#;
                let mut reply = format!(
                    "HTTP/1.1 401 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(body);
                let _ = stream.write_all(&reply);
            }
        });

        let client = ConnectClient::with_base_url(format!("http://127.0.0.1:{port}"));
        let error = fetch_allowance(&client, "proj", "", at("2026-11-25T12:00:00Z")).unwrap_err();
        assert_eq!(error, RpcError::AuthExpired);
    }
}
