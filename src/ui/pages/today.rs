//! Today: today's spend, the remaining allowance, and the split by model.
//!
//! The hero card leads with money rather than tokens, because the question this
//! page answers is "am I about to run out". Solo mode has no server-side budget,
//! so the hero shows the spend from spans and says where budgets come from.

use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;

use crate::domain::budget::{Budget, Grant};
use crate::domain::dashboard::{Dashboard, TelemetrySnapshot};
use crate::domain::format;
use crate::domain::usage::{ModelBreakdown, TimeRange, UsageSummary};
use crate::services::local_api::MAX_SPANS;
use crate::ui::store::DashboardStore;
use crate::ui::theme;
use crate::ui::widgets;

pub fn render(
    store: &Entity<DashboardStore>,
    processes: &Entity<crate::ui::process_store::ProcessStore>,
    cx: &App,
) -> AnyElement {
    let dashboard = store.read(cx).dashboard().clone();
    let team = store.read(cx).is_team_mode();

    v_flex()
        .size_full()
        .child(widgets::page_header(
            "Today",
            Some(format::long_date(Timestamp::now())),
            Some(mode_badge(team, cx)),
            controls(store, &dashboard, team, cx),
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .w_full()
                .gap_4()
                .p_6()
                .overflow_y_scrollbar()
                .child(body(store, processes, &dashboard, cx)),
        )
        .into_any_element()
}

fn mode_badge(team: bool, cx: &App) -> AnyElement {
    let (text, color) = if team {
        ("Team", cx.theme().info)
    } else {
        ("Solo", cx.theme().muted_foreground)
    };

    div()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .border_1()
        .border_color(color.opacity(0.3))
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}

fn controls(
    store: &Entity<DashboardStore>,
    dashboard: &Dashboard,
    team: bool,
    cx: &App,
) -> AnyElement {
    let mut row = h_flex().items_center().gap_2();

    if team {
        let store = store.clone();
        row = row.child(
            Button::new("today-scope")
                .label(dashboard.scope.label())
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.toggle_scope(cx));
                }),
        );
    }

    row = row
        .child(div().w(px(4.)))
        .child(
            div()
                .w(px(120.))
                .flex_shrink_0()
                .child(super::model_filter(store, cx)),
        )
        .child({
            let store = store.clone();
            let loading = dashboard.is_fetching();
            Button::new("today-refresh")
                .label(if loading { "Refreshing…" } else { "Refresh" })
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.refresh(cx));
                })
        });

    row.into_any_element()
}

fn body(
    store: &Entity<DashboardStore>,
    processes: &Entity<crate::ui::process_store::ProcessStore>,
    dashboard: &Dashboard,
    cx: &App,
) -> AnyElement {
    if dashboard.is_initial_load() {
        return v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(Spinner::new().large())
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Reading spans from the local proxy…"),
            )
            .into_any_element();
    }

    if let Some(error) = dashboard.error()
        && dashboard.snapshot().is_none()
    {
        return widgets::failure_state(error, cx);
    }

    let Some(snapshot) = dashboard.snapshot() else {
        return widgets::empty_state(
            "No calls yet.",
            "Point a tool at the proxy and the first span shows up here.",
            cx,
        );
    };

    let data = snapshot.data.clone();
    let store_ref = store.read(cx);
    // Today is about today, whatever range the Dashboard tab is set to.
    let summary = store_ref
        .summary_for(TimeRange::TodayUtc)
        .unwrap_or_else(|| data.summary.clone());
    let models = store_ref.models_for(TimeRange::TodayUtc);

    v_flex()
        .w_full()
        .gap_4()
        .when_some(dashboard.error(), |this, error| {
            this.child(widgets::error_banner(error.to_string(), cx))
        })
        .child(hero_card(&data, &summary, cx))
        .child(quick_stats(&summary, &data, cx))
        .child(budget_detail(&data, cx))
        .when(!models.is_empty(), |this| {
            this.child(widgets::model_table(&models, cx))
        })
        .when(!data.team_mode, |this| {
            // Solo mode is the mode where the app manages the runtimes, so the
            // card lives here and not on the team pages.
            this.child(widgets::local_services::local_services(processes, cx))
        })
        .child(local_window_note(&data, cx))
        .into_any_element()
}

/// Today's spend as the headline, with the remaining allowance beside it.
fn hero_card(data: &TelemetrySnapshot, summary: &UsageSummary, cx: &App) -> AnyElement {
    let budget = data.allowance.budget.clone();
    // The server's own spend figure beats an estimate derived from spans, which
    // only sees what reached this machine.
    let spend = budget
        .as_ref()
        .map_or(summary.total_cost_usd, |budget| budget.spent_usd);

    let mut left = v_flex()
        .flex_1()
        .gap_2()
        .child(widgets::label("TODAY'S SPEND", cx))
        .child(
            div()
                .text_3xl()
                .font_family("monospace")
                .font_weight(FontWeight::BOLD)
                .child(format::usd(spend)),
        );

    if let Some(budget) = &budget {
        let fraction = budget.used_fraction();
        let color = if fraction >= 0.9 {
            cx.theme().danger
        } else if fraction >= 0.7 {
            cx.theme().warning
        } else {
            cx.theme().success
        };

        left = left
            .child(
                div()
                    .h(px(6.))
                    .w_full()
                    .rounded_full()
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .h(px(6.))
                            .rounded_full()
                            .w(relative(fraction as f32))
                            .bg(color),
                    ),
            )
            .child(div().text_xs().text_color(color).child(format!(
                "{} of {} daily budget used",
                format::percent(fraction),
                format::usd(budget.limit_usd)
            )));
    }

    // Flutter only drew the remaining box when the backend reported an
    // allowance. A $0.00 "remaining" reads as "you are out of money".
    let has_allowance = data.allowance.budget.is_some() || !data.allowance.grants.is_empty();

    widgets::panel(cx)
        .w_full()
        .p_6()
        .flex()
        .items_center()
        .gap_6()
        .child(left)
        .when(has_allowance, |this| {
            this.child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .px_5()
                    .py_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(widgets::label("REMAINING", cx))
                    .child(
                        div()
                            .text_2xl()
                            .font_family("monospace")
                            .font_weight(FontWeight::BOLD)
                            .text_color(if data.allowance.budget.is_some() {
                                cx.theme().success
                            } else {
                                cx.theme().muted_foreground
                            })
                            .child(format::usd(data.allowance.total_remaining_usd())),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("budget + grants"),
                    ),
            )
        })
        .into_any_element()
}

/// Four small counters under the hero.
fn quick_stats(summary: &UsageSummary, data: &TelemetrySnapshot, cx: &App) -> AnyElement {
    let palette = theme::Palette::for_mode(cx.theme().mode);

    h_flex()
        .w_full()
        .gap_3()
        .children(
            [
                ("LLM CALLS", summary.total_calls.to_string(), palette.accent),
                (
                    "INPUT TOKENS",
                    format::tokens(summary.total_input_tokens),
                    palette.chart_tokens,
                ),
                (
                    "OUTPUT TOKENS",
                    format::tokens(summary.total_output_tokens),
                    palette.chart_calls,
                ),
                (
                    "AVG LATENCY",
                    format::latency(summary.avg_latency_ms),
                    palette.chart_cost,
                ),
            ]
            .into_iter()
            .map(|(label, value, color)| {
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(3.))
                                    .h(px(10.))
                                    .rounded_full()
                                    .bg(theme::color(color)),
                            )
                            .child(widgets::label(label, cx)),
                    )
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_ellipsis()
                            .child(value),
                    )
                    .into_any_element()
            }),
        )
        .when(data.allowance.budget.is_none(), |this| this)
        .into_any_element()
}

/// Budget and grants in one card, grants listed individually because each has
/// its own expiry and issuer.
fn budget_detail(data: &TelemetrySnapshot, cx: &App) -> AnyElement {
    let now = Timestamp::now();
    let budget: Option<&Budget> = data.allowance.budget.as_ref();
    let grants: Vec<&Grant> = data.allowance.active_grants(now).collect();

    widgets::panel(cx)
        .w_full()
        .p_4()
        .gap_3()
        .flex()
        .flex_col()
        .child(widgets::label("Budget and grants", cx))
        .when_some(budget, |this, budget| {
            this.child(widgets::budget_bar(
                budget.spent_usd,
                budget.limit_usd,
                budget.reset_label(now),
                budget.used_fraction(),
                budget.is_near_limit(),
                cx,
            ))
        })
        .when(budget.is_none(), |this| {
            // Team mode reaching here means the backend configured no budget for
            // this user. Saying "solo mode" would be wrong, and saying nothing
            // looks like a bug.
            this.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(if data.team_mode {
                        "No budget is configured for this account on the team backend."
                    } else {
                        "No budget in solo mode. Budgets and grants are served by a team backend."
                    }),
            )
        })
        .when(!grants.is_empty(), |this| {
            this.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .children(grants.iter().map(|grant| {
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .py_2()
                            .rounded_md()
                            .bg(cx.theme().background)
                            .child(
                                div()
                                    .flex_1()
                                    .text_sm()
                                    .child(grant.display_label().to_owned()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if grant.is_expiring_soon(now) {
                                        cx.theme().warning
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(match grant.expires_at {
                                        Some(expires) => {
                                            format!("expires {}", format::long_date(expires))
                                        }
                                        None => "no expiry".to_owned(),
                                    }),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().success)
                                    .child(format::usd(grant.remaining_usd())),
                            )
                            .into_any_element()
                    })),
            )
        })
        .into_any_element()
}

/// The local endpoint returns the newest 200 spans of the last seven days.
fn local_window_note(data: &TelemetrySnapshot, cx: &App) -> AnyElement {
    let truncated = data.spans.len() >= MAX_SPANS as usize;

    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .when(truncated, |this| {
            this.child(format!(
                "Local mode returns the newest {MAX_SPANS} spans from the last seven days. Wider ranges are a sample, not a total."
            ))
        })
        .into_any_element()
}

/// Only the empty-state predicate is pure enough to test without a window.
pub fn is_empty(summary: &UsageSummary, data: &TelemetrySnapshot) -> bool {
    summary.total_calls == 0 && data.allowance.budget.is_none()
}

/// Model rows, kept for a future filter on this page.
pub fn models_of(data: &TelemetrySnapshot) -> &[ModelBreakdown] {
    &data.models
}

#[cfg(test)]
mod tests {
    // Explicit imports only: this module globs `gpui_kit::*`, and `use super::*`
    // would re-import GPUI's `test` macro over the builtin attribute.
    use super::is_empty;
    use crate::domain::budget::{Allowance, Budget};
    use crate::domain::dashboard::TelemetrySnapshot;
    use crate::domain::usage::UsageSummary;

    fn snapshot(allowance: Allowance) -> TelemetrySnapshot {
        TelemetrySnapshot {
            allowance,
            ..TelemetrySnapshot::default()
        }
    }

    #[test]
    fn an_install_with_no_calls_and_no_budget_is_empty() {
        assert!(is_empty(
            &UsageSummary::default(),
            &snapshot(Allowance::default())
        ));
    }

    #[test]
    fn calls_make_the_page_non_empty() {
        let summary = UsageSummary {
            total_calls: 1,
            ..UsageSummary::default()
        };
        assert!(!is_empty(&summary, &snapshot(Allowance::default())));
    }

    #[test]
    fn a_budget_makes_the_page_non_empty_even_without_calls() {
        let allowance = Allowance {
            budget: Some(Budget {
                limit_usd: 10.0,
                spent_usd: 0.0,
                tokens_used: 0,
                period_end: "2026-11-26T00:00:00Z".parse().unwrap(),
            }),
            grants: Vec::new(),
        };
        assert!(!is_empty(&UsageSummary::default(), &snapshot(allowance)));
    }
}
