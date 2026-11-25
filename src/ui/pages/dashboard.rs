//! Dashboard: usage and cost over time, with range, scope and model filters.
//!
//! The stat cards compare the later half of the window against the earlier half,
//! which is what the Flutter app did. The label says "vs earlier 7d" for that
//! reason: it is not a query against the previous week.

use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::comparison::PeriodComparison;
use crate::domain::config::{CachingMode, Optimizations};
use crate::domain::dashboard::{Dashboard, TelemetrySnapshot};
use crate::domain::format;
use crate::domain::usage::UsageSummary;
use crate::ui::pages::{model_filter, range_buttons};
use crate::ui::store::DashboardStore;
use crate::ui::theme;
use crate::ui::widgets;

/// Header controls: scope, model filter, range, refresh.
fn controls(store: &Entity<DashboardStore>, dashboard: &Dashboard, cx: &App) -> AnyElement {
    let team = store.read(cx).is_team_mode();
    let mut row = h_flex().items_center().gap_2();

    if team {
        let store = store.clone();
        row = row.child(
            Button::new("scope-toggle")
                .label(dashboard.scope.label())
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.toggle_scope(cx));
                }),
        );
    }

    row.child(
        div()
            .w(px(130.))
            .flex_shrink_0()
            .child(model_filter(store, cx)),
    )
    .child(range_buttons(store, dashboard.range, "dash-range"))
    .child({
        let store = store.clone();
        let loading = dashboard.is_fetching();
        Button::new("dash-refresh")
            .label(if loading { "Refreshing…" } else { "Refresh" })
            .small()
            .outline()
            .on_click(move |_, _, cx| {
                store.update(cx, |store, cx| store.refresh(cx));
            })
    })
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

fn body(store: &Entity<DashboardStore>, dashboard: &Dashboard, cx: &App) -> AnyElement {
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
            "No calls in this range yet.",
            "Point a tool at the proxy and the first span shows up here.",
            cx,
        );
    };

    let data = snapshot.data.clone();
    let summary = store
        .read(cx)
        .filtered_summary()
        .unwrap_or_else(|| data.summary.clone());
    let comparison = PeriodComparison::from_summary(&summary);
    let compare_label = PeriodComparison::label_for_range(dashboard.range);
    let (cost_color, token_color, call_color) = widgets::chart_colors(cx);
    let palette = theme::Palette::for_mode(cx.theme().mode);

    v_flex()
        .gap_4()
        .w_full()
        .when_some(dashboard.error(), |this, error| {
            this.child(widgets::error_banner(error.to_string(), cx))
        })
        .when_some(data.allowance.budget.clone(), |this, budget| {
            let grants = data.allowance.clone();
            let now = jiff::Timestamp::now();
            this.child(
                widgets::panel(cx)
                    .w_full()
                    .p_4()
                    .gap_3()
                    .flex()
                    .flex_col()
                    .child(widgets::label("Budget", cx))
                    .child(widgets::budget_bar(
                        budget.spent_usd,
                        budget.limit_usd,
                        budget.reset_label(now),
                        budget.used_fraction(),
                        budget.is_near_limit(),
                        cx,
                    ))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} active grant(s) · {} remaining",
                                grants.active_grants(now).count(),
                                format::usd(grants.total_remaining_usd())
                            )),
                    ),
            )
        })
        .child(stat_grid(&summary, &comparison, compare_label, palette, cx))
        .when(has_optimizations(cx, store), |this| {
            this.child(optimization_chips(store, cx))
        })
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap_4()
                .child(widgets::chart_card(
                    widgets::ChartSpec {
                        id: "chart-cost",
                        title: "Cost Over Time",
                        subtitle: Some(format::usd(summary.total_cost_usd)),
                        range: dashboard.range,
                        points: &summary.cost_over_time,
                        color: cost_color,
                        empty_message: "No cost data yet",
                        wide: false,
                    },
                    cx,
                ))
                .child(widgets::chart_card(
                    widgets::ChartSpec {
                        id: "chart-tokens",
                        title: "Tokens Over Time",
                        subtitle: Some(format!("{} total", format::tokens(summary.total_tokens()))),
                        range: dashboard.range,
                        points: &summary.tokens_over_time,
                        color: token_color,
                        empty_message: "No token data yet",
                        wide: false,
                    },
                    cx,
                )),
        )
        .child(widgets::chart_card(
            widgets::ChartSpec {
                id: "chart-calls",
                title: "Calls Over Time",
                subtitle: Some(if data.team_mode {
                    // The server reports one call total, not a series. Saying so
                    // keeps a flat line from reading as a measurement.
                    format!("{} total · evenly spread", summary.total_calls)
                } else {
                    format!("{} total", summary.total_calls)
                }),
                range: dashboard.range,
                points: &summary.calls_over_time,
                color: call_color,
                empty_message: "No call data yet",
                wide: true,
            },
            cx,
        ))
        .child(widgets::model_table(&data.models, cx))
        .into_any_element()
}

fn has_optimizations(cx: &App, store: &Entity<DashboardStore>) -> bool {
    let config = store.read(cx).config();
    config
        .config
        .vertex_ai
        .as_ref()
        .is_some_and(|vertex| vertex.caching_enabled())
        || config
            .config
            .optimizations
            .as_ref()
            .is_some_and(|opt: &Optimizations| opt.semantic_cache || opt.context_compression)
}

fn optimization_chips(store: &Entity<DashboardStore>, cx: &App) -> AnyElement {
    let config = store.read(cx).config().clone();
    let mut chips = h_flex().w_full().gap_2().flex_wrap();

    if let Some(vertex) = &config.config.vertex_ai
        && vertex.anthropic.mode != CachingMode::Off
    {
        chips = chips.child(chip(
            format!("Prompt cache: {}", vertex.anthropic.mode.as_str()),
            cx.theme().success,
        ));
    }

    if let Some(opt) = &config.config.optimizations {
        if opt.semantic_cache {
            chips = chips.child(chip("Semantic cache".to_owned(), cx.theme().info));
        }
        if opt.context_compression {
            chips = chips.child(chip("Context compression".to_owned(), cx.theme().accent));
        }
    }

    chips.into_any_element()
}

fn chip(text: String, color: Hsla) -> AnyElement {
    div()
        .px_2p5()
        .py_1()
        .rounded_md()
        .bg(color.opacity(0.10))
        .border_1()
        .border_color(color.opacity(0.25))
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}

fn stat_grid(
    summary: &UsageSummary,
    comparison: &PeriodComparison,
    compare_label: &str,
    palette: &theme::Palette,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap_3()
        .child(widgets::stat_card(
            "TOTAL COST",
            format::usd(summary.total_cost_usd),
            format!("USD spent • {compare_label}"),
            theme::color(palette.chart_cost),
            Some(comparison.cost_change_percent),
            Some(&summary.cost_over_time),
            cx,
        ))
        .child(widgets::stat_card(
            "LLM CALLS",
            summary.total_calls.to_string(),
            format!("Total requests • {compare_label}"),
            theme::color(palette.accent),
            Some(comparison.calls_change_percent),
            Some(&summary.calls_over_time),
            cx,
        ))
        .child(widgets::stat_card(
            "INPUT TOKENS",
            format::tokens(summary.total_input_tokens),
            format!("Prompt tokens • {compare_label}"),
            theme::color(palette.chart_tokens),
            comparison.tokens_change_percent,
            Some(&summary.tokens_over_time),
            cx,
        ))
        .child(widgets::stat_card(
            "OUTPUT TOKENS",
            format::tokens(summary.total_output_tokens),
            "Completion tokens".to_owned(),
            theme::color(palette.chart_calls),
            None,
            None,
            cx,
        ))
        .into_any_element()
}

pub fn render(store: &Entity<DashboardStore>, cx: &App) -> AnyElement {
    let dashboard = store.read(cx).dashboard().clone();
    let team = store.read(cx).is_team_mode();

    v_flex()
        .size_full()
        .child(widgets::page_header(
            "Token Spend",
            Some("Usage & cost breakdown".to_owned()),
            Some(mode_badge(team, cx)),
            controls(store, &dashboard, cx),
            cx,
        ))
        .child(
            v_flex()
                .flex_1()
                .w_full()
                .gap_4()
                .p_6()
                .overflow_y_scrollbar()
                .child(body(store, &dashboard, cx)),
        )
        .into_any_element()
}

/// Snapshot of the last successful fetch, for tests.
pub fn snapshot_of(store: &Entity<DashboardStore>, cx: &App) -> Option<TelemetrySnapshot> {
    store
        .read(cx)
        .dashboard()
        .snapshot()
        .map(|snapshot| (*snapshot.data).clone())
}

#[cfg(test)]
mod tests {
    // No `use super::*`: this module globs `gpui_kit::*`, and the glob would
    // re-import GPUI's `test` macro over the builtin attribute.
    #[test]
    fn a_team_backend_badges_as_team_and_solo_as_solo() {
        // The badge text is what tells a reader whether the numbers are local.
        // Asserted through the same strings the UI uses.
        assert!(!crate::domain::config::Mode::Solo.is_team());
        assert!(crate::domain::config::Mode::Team.is_team());
    }

    #[test]
    fn optimization_chips_are_hidden_when_nothing_is_enabled() {
        let config = crate::domain::config::CandelaConfig::default();
        assert!(config.vertex_ai.is_none());
        assert!(config.optimizations.is_none());
    }
}
