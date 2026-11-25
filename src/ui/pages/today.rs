//! Today: spend, tokens, latency and the per-model split for the current range.
//!
//! Solo mode reads spans from the local proxy and has no server-side budget, so
//! the allowance card says so instead of drawing a $0 budget bar that would read
//! as "you have no money left".

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;

use crate::domain::dashboard::{Dashboard, TelemetryError, TelemetrySnapshot};
use crate::domain::format;
use crate::domain::usage::{ModelBreakdown, TimeRange};
use crate::services::local_api::MAX_SPANS;
use crate::ui::store::DashboardStore;

pub fn render(store: &Entity<DashboardStore>, cx: &App) -> AnyElement {
    let dashboard = store.read(cx).dashboard();
    let config = store.read(cx).config();

    v_flex()
        .size_full()
        .gap_4()
        .p_6()
        .overflow_y_scrollbar()
        .child(toolbar(store, dashboard, cx))
        .child(body(dashboard, cx))
        .when(!config.warnings.is_empty(), |this| {
            this.child(
                v_flex()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(cx.theme().muted)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cx.theme().warning)
                            .child("Config notes"),
                    )
                    .children(config.warnings.iter().map(|warning| {
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(warning.clone())
                    })),
            )
        })
        .into_any_element()
}

fn toolbar(store: &Entity<DashboardStore>, dashboard: &Dashboard, cx: &App) -> impl IntoElement {
    let mut row = h_flex().w_full().items_center().gap_2();

    for range in TimeRange::ALL {
        let selected = dashboard.range == range;
        let store = store.clone();

        row = row.child(
            Button::new(("range", range as usize))
                .label(range.label())
                .small()
                .when(selected, |button| button.primary())
                .when(!selected, |button| button.ghost())
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.set_range(range, cx));
                }),
        );
    }

    let last_fetch = dashboard.snapshot().map(|snapshot| snapshot.fetched_at);

    row.child(div().flex_1())
        .when_some(last_fetch, |this, fetched_at| {
            this.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "fetched {}",
                        format::ago(fetched_at, Timestamp::now())
                    )),
            )
        })
        .child({
            let store = store.clone();
            Button::new("refresh")
                .label("Refresh")
                .small()
                .ghost()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.refresh(cx));
                })
        })
}

fn body(dashboard: &Dashboard, cx: &App) -> AnyElement {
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
        return failure_card(error, cx);
    }

    let Some(snapshot) = dashboard.snapshot() else {
        return empty_card(cx);
    };

    let data = snapshot.data.clone();

    v_flex()
        .gap_4()
        .when_some(dashboard.error(), |this, error| {
            this.child(
                div()
                    .text_xs()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(cx.theme().muted)
                    .text_color(cx.theme().warning)
                    .child(format!("Showing the last good data. {error}")),
            )
        })
        .child(stat_row(&data, cx))
        .child(allowance_card(&data, cx))
        .child(model_table(&data.models, cx))
        .child(local_window_note(&data, dashboard.range, cx))
        .into_any_element()
}

fn stat_row(data: &TelemetrySnapshot, cx: &App) -> impl IntoElement {
    let summary = &data.summary;

    h_flex()
        .w_full()
        .gap_3()
        .child(stat_card("Spend", format::usd(summary.total_cost_usd), cx))
        .child(stat_card(
            "Tokens",
            format::tokens(summary.total_tokens()),
            cx,
        ))
        .child(stat_card("Calls", summary.total_calls.to_string(), cx))
        .child(stat_card(
            "Avg latency",
            format::latency(summary.avg_latency_ms),
            cx,
        ))
}

fn stat_card(label: &str, value: String, cx: &App) -> impl IntoElement {
    v_flex()
        .flex_1()
        .gap_1()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(value),
        )
}

/// Budget and grants, or an honest explanation that there are none.
fn allowance_card(data: &TelemetrySnapshot, cx: &App) -> impl IntoElement {
    let budget = data.allowance.budget.clone();
    let now = Timestamp::now();

    v_flex()
        .w_full()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("Budget"),
        )
        .when_some(budget, |this, budget| {
            let fraction = budget.used_fraction();
            this.child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .gap_2()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format::usd(budget.spent_usd)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "of {} · {}",
                                format::usd(budget.limit_usd),
                                budget.reset_label(now)
                            )),
                    ),
            )
            .child(
                Progress::new("budget-progress")
                    .value(fraction as f32 * 100.0)
                    .w_full(),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if budget.is_near_limit() {
                        cx.theme().warning
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(format!(
                        "{} used · {} remaining",
                        format::percent(fraction),
                        format::usd(budget.remaining_usd())
                    )),
            )
        })
        .when(allowance_is_hidden(data), |this| {
            this.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "No budget in solo mode. Budgets and grants are served by a team backend.",
                    ),
            )
        })
        .when(!data.allowance.grants.is_empty(), |this| {
            this.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "{} grant(s) · {} left",
                        data.allowance.grants.len(),
                        format::usd(data.allowance.total_remaining_usd())
                    )),
            )
        })
}

/// Solo mode reports no budget at all; a zeroed bar would read as "spent it all".
fn allowance_is_hidden(data: &TelemetrySnapshot) -> bool {
    data.allowance.budget.is_none()
}

fn model_table(models: &[ModelBreakdown], cx: &App) -> impl IntoElement {
    v_flex()
        .w_full()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .child(
            h_flex()
                .w_full()
                .px_4()
                .py_2()
                .border_b_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Model breakdown"),
                ),
        )
        .when(models.is_empty(), |this| {
            this.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No calls in this range yet."),
            )
        })
        .children(models.iter().map(|row| model_row(row, cx)))
}

fn model_row(row: &ModelBreakdown, cx: &App) -> impl IntoElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_4()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().table_row_border)
        .child(
            v_flex()
                .flex_1()
                .gap_1()
                .child(div().text_sm().child(row.model.clone()))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{} · {} calls", row.provider, row.call_count)),
                ),
        )
        .child(
            v_flex()
                .items_end()
                .gap_1()
                .child(div().text_sm().child(format::usd(row.cost_usd)))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("{} tokens", format::tokens(row.total_tokens()))),
                ),
        )
        .when_some(row.cache_hit_rate(), |this, rate| {
            this.child(
                div()
                    .w(px(76.))
                    .text_xs()
                    .text_color(if rate > 0.0 {
                        cx.theme().success
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(format!("{} cached", format::percent(rate))),
            )
        })
}

/// The local endpoint only ever returns the newest 200 spans of the last seven
/// days. Saying so beats a 30-day view that silently under-reports.
fn local_window_note(data: &TelemetrySnapshot, range: TimeRange, cx: &App) -> impl IntoElement {
    let truncated = data.spans.len() >= MAX_SPANS as usize;
    let wide_range = matches!(range, TimeRange::Last30d | TimeRange::Last7d);

    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .when(truncated && wide_range, |this| {
            this.child(format!(
                "Local mode returns the newest {MAX_SPANS} spans from the last seven days. Wider ranges are a sample, not a total."
            ))
        })
}

fn empty_card(cx: &App) -> AnyElement {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("No calls in this range yet."),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child("Point a tool at the proxy and the first span shows up here."),
        )
        .into_any_element()
}

fn failure_card(error: &TelemetryError, cx: &App) -> AnyElement {
    let hint = match error {
        TelemetryError::AuthExpired => "Run `candela auth login` and refresh.",
        TelemetryError::Unreachable(_) => {
            "Start it with `candela start`, or check the port in Settings."
        }
    };

    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(error.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(hint),
        )
        .into_any_element()
}

/// Kept so a future light-mode screenshot test can assert the theme actually
/// reached the page.
pub fn is_dark(cx: &App) -> bool {
    cx.theme().mode == ThemeMode::Dark
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, and `use super::*`
    // would re-import GPUI's `test` macro over the builtin attribute.
    use super::allowance_is_hidden;
    use crate::domain::budget::{Allowance, Budget, Grant};
    use crate::domain::dashboard::TelemetrySnapshot;

    fn snapshot(allowance: Allowance) -> TelemetrySnapshot {
        TelemetrySnapshot {
            allowance,
            ..TelemetrySnapshot::default()
        }
    }

    #[test]
    fn solo_mode_without_a_budget_hides_the_bar() {
        assert!(allowance_is_hidden(&snapshot(Allowance::default())));
    }

    #[test]
    fn a_budget_hides_the_solo_mode_explanation() {
        let data = snapshot(Allowance {
            budget: Some(Budget {
                limit_usd: 10.0,
                spent_usd: 2.0,
                tokens_used: 0,
                period_end: "2026-11-26T00:00:00Z".parse().unwrap(),
            }),
            grants: vec![Grant {
                id: "g".into(),
                amount_usd: 5.0,
                spent_usd: 0.0,
                reason: String::new(),
                granted_by: String::new(),
                expires_at: None,
            }],
        });

        assert!(!allowance_is_hidden(&data));
    }
}
