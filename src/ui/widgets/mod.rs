//! Shared page furniture: cards, stat tiles, charts and the state screens.
//!
//! Today and Dashboard both draw a stat row, a model table and the same error
//! and empty states. Keeping one copy means a fix to "sub-dollar spend shows
//! four decimals" lands on both pages at once.

pub mod local_services;
pub mod span_detail;

use gpui_kit::component::chart::AreaChart;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::budget::Grant;
use crate::domain::dashboard::TelemetryError;
use crate::domain::format;
use crate::domain::series;
use crate::domain::usage::{ModelBreakdown, TimeRange, TimeSeriesPoint};
use crate::ui::theme;

/// The band at the top of a page: title, subtitle, and whatever controls the
/// page puts on the right.
///
/// Pages own this band rather than the shell: Today shows a date where Dashboard
/// shows a mode badge.
pub fn page_header(
    title: &'static str,
    subtitle: Option<String>,
    badge: Option<AnyElement>,
    controls: AnyElement,
    cx: &App,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .px_6()
        .py_4()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(theme::surface(cx))
        .child(
            v_flex()
                .flex_shrink_0()
                .gap_1()
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child(title))
                        .when_some(badge, |this, badge| this.child(badge)),
                )
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    )
                }),
        )
        .child(div().flex_1())
        .child(controls)
        .into_any_element()
}

pub fn panel(cx: &App) -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
}

pub fn label(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// No baseline means no claim: the caller passes `None` and draws nothing.
fn change_badge(percent: f64, cx: &App) -> Div {
    let (prefix, color) = if percent >= 0.0 {
        ("+", cx.theme().success)
    } else {
        ("", cx.theme().danger)
    };

    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .text_xs()
        .text_color(color)
        .child(format!("{prefix}{percent:.1}%"))
}

pub fn stat_card(
    title: &str,
    value: String,
    subtitle: String,
    accent: Hsla,
    change_percent: Option<f64>,
    sparkline: Option<&[TimeSeriesPoint]>,
    cx: &App,
) -> AnyElement {
    v_flex()
        .flex_1()
        // Without `min_w_0` a flex child refuses to shrink below its text, so
        // four cards overflow a narrow window instead of sharing it.
        .min_w_0()
        .overflow_hidden()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().popover)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(div().w(px(3.)).h(px(12.)).rounded_full().bg(accent))
                .child(label(title.to_owned(), cx))
                .child(div().flex_1())
                .when_some(change_percent, |this, percent| {
                    this.child(change_badge(percent, cx))
                }),
        )
        .child(
            div()
                .text_2xl()
                .font_weight(FontWeight::SEMIBOLD)
                .text_ellipsis()
                .child(value),
        )
        .child(
            div()
                .text_xs()
                .text_ellipsis()
                .text_color(cx.theme().muted_foreground)
                .child(subtitle),
        )
        .when_some(sparkline, |this, points| {
            // The plot fills whatever box it is given; it has no height of its
            // own, so the box carries the size.
            this.child(
                div()
                    .h(px(34.))
                    .w_full()
                    .child(sparkline_chart(points, accent)),
            )
        })
        .into_any_element()
}

fn sparkline_chart(points: &[TimeSeriesPoint], color: Hsla) -> impl IntoElement {
    let data: Vec<TimeSeriesPoint> = points.to_vec();

    AreaChart::new(data)
        .x(|point: &TimeSeriesPoint| point.label.clone())
        .y(|point: &TimeSeriesPoint| point.value)
        .stroke(color)
        .fill(color.opacity(0.18))
        .linear()
        .x_axis(false)
        .y_axis(false)
        .grid(false)
        .interactive(false)
        .appear(false)
}

pub struct ChartSpec<'a> {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: Option<String>,
    pub range: TimeRange,
    pub points: &'a [TimeSeriesPoint],
    pub color: Hsla,
    pub empty_message: &'static str,
    /// Full-width cards can afford more axis labels than half-width ones.
    pub wide: bool,
}

pub fn chart_card(spec: ChartSpec<'_>, cx: &App) -> AnyElement {
    let ChartSpec {
        id,
        title,
        subtitle,
        range,
        points,
        color,
        empty_message,
        wide,
    } = spec;
    let has_data = points.iter().any(|point| point.value > 0.0);

    panel(cx)
        .flex_1()
        .p_4()
        .gap_3()
        .flex()
        .flex_col()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(div().flex_1())
                .when_some(subtitle, |this, subtitle| {
                    this.child(
                        div()
                            .text_xs()
                            .font_family("monospace")
                            .text_color(cx.theme().muted_foreground)
                            .child(subtitle),
                    )
                }),
        )
        .child(if has_data {
            div()
                .h(px(180.))
                .w_full()
                .child(area_chart(id, points, range, color, wide))
                .into_any_element()
        } else {
            div()
                .h(px(180.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(empty_message)
                .into_any_element()
        })
        .into_any_element()
}

fn area_chart(
    id: &'static str,
    points: &[TimeSeriesPoint],
    range: TimeRange,
    color: Hsla,
    wide: bool,
) -> impl IntoElement {
    let data: Vec<TimeSeriesPoint> = points.to_vec();
    // Labels are wide ("Nov 24"), and a half-width chart cannot fit one per
    // bucket. Full-width charts get more ticks because they can.
    let ticks = if wide {
        (series::bucket_count(range) / 4).max(2)
    } else {
        (series::bucket_count(range) / 7).max(2)
    };

    AreaChart::new(data)
        .id(id)
        .x(|point: &TimeSeriesPoint| point.label.clone())
        .y(|point: &TimeSeriesPoint| point.value)
        .stroke(color)
        .fill(color.opacity(0.16))
        .linear()
        .appear(false)
        .x_tick_count(ticks)
        .y_tick_format(format_axis)
}

fn format_axis(value: f64) -> String {
    if value >= 1_000_000.0 {
        format!("{:.1}M", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.1}k", value / 1_000.0)
    } else if value >= 10.0 || value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.2}")
    }
}

/// The per-model table. Sorted by cost upstream; this only draws it.
pub fn model_table(models: &[ModelBreakdown], cx: &App) -> AnyElement {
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
                .child(label("Model breakdown", cx)),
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
        .into_any_element()
}

fn model_row(row: &ModelBreakdown, cx: &App) -> AnyElement {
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
        .into_any_element()
}

/// A red banner that names a non-fatal problem above content that still shows.
pub fn error_banner(message: String, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .px_4()
        .py_3()
        .rounded_md()
        .bg(cx.theme().danger.opacity(0.12))
        .border_1()
        .border_color(cx.theme().danger.opacity(0.4))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().danger)
                .child("Error"),
        )
        .child(
            div()
                .flex_1()
                .text_xs()
                .text_color(cx.theme().danger)
                .child(message),
        )
        .into_any_element()
}

/// Nothing to show, and what would make something show.
pub fn empty_state(title: &'static str, hint: &'static str, cx: &App) -> AnyElement {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(title),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(hint),
        )
        .into_any_element()
}

/// A first-load failure: what went wrong, and what fixes it.
pub fn failure_state(error: &TelemetryError, cx: &App) -> AnyElement {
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

pub fn budget_bar(
    spent: f64,
    limit: f64,
    reset_label: String,
    fraction: f64,
    near_limit: bool,
    cx: &App,
) -> AnyElement {
    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format::usd(spent)),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("of {} · {reset_label}", format::usd(limit))),
                ),
        )
        .child(
            Progress::new("budget-bar")
                .value(fraction as f32 * 100.0)
                .when(near_limit, |bar| bar.color(cx.theme().warning))
                .w_full(),
        )
        .into_any_element()
}

pub struct GrantLine {
    pub title: String,
    pub amounts: String,
    pub subtitle: String,
    pub fraction: f32,
    pub expiring_soon: bool,
}

/// The data half of a grant row, so the visible strings are testable.
pub fn grant_line(grant: &Grant, now: jiff::Timestamp) -> GrantLine {
    let mut subtitle = match grant.expires_at {
        Some(expires) => format!("expires {}", format::long_date(expires)),
        None => "no expiry".to_owned(),
    };
    if !grant.granted_by.is_empty() {
        subtitle = format!("{subtitle} · by {}", grant.granted_by);
    }

    GrantLine {
        title: grant.display_label().to_owned(),
        amounts: format!(
            "{} / {} · {}",
            format::usd(grant.spent_usd),
            format::usd(grant.amount_usd),
            format::percent(grant.used_fraction())
        ),
        subtitle,
        fraction: grant.used_fraction() as f32,
        expiring_soon: grant.is_expiring_soon(now),
    }
}

/// One grant with its own waterfall bar and spend against its cap.
pub fn grant_row(grant: &Grant, now: jiff::Timestamp, cx: &App) -> AnyElement {
    let line = grant_line(grant, now);

    v_flex()
        .w_full()
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(cx.theme().background)
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_2()
                .child(div().flex_1().text_sm().child(line.title))
                .child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .text_color(cx.theme().muted_foreground)
                        .child(line.amounts),
                ),
        )
        .child(
            Progress::new(ElementId::Name(format!("grant-{}", grant.id).into()))
                .value(line.fraction * 100.0)
                .w_full(),
        )
        .child(
            div()
                .text_xs()
                .text_color(if line.expiring_soon {
                    cx.theme().warning
                } else {
                    cx.theme().muted_foreground
                })
                .child(line.subtitle),
        )
        .into_any_element()
}

pub fn chart_colors(cx: &App) -> (Hsla, Hsla, Hsla) {
    let palette = theme::Palette::for_mode(cx.theme().mode);
    (
        theme::color(palette.chart_cost),
        theme::color(palette.chart_tokens),
        theme::color(palette.chart_calls),
    )
}

#[cfg(test)]
mod tests {

    // Explicit import: this module globs `gpui_kit::*`, and `use super::*` would
    // re-import GPUI's `test` macro over the builtin attribute.
    use super::{format_axis, grant_line};

    #[test]
    fn axis_labels_switch_scale() {
        assert_eq!(format_axis(0.0), "0");
        assert_eq!(format_axis(12.0), "12");
        assert_eq!(format_axis(1_500.0), "1.5k");
        assert_eq!(format_axis(2_500_000.0), "2.5M");
        assert_eq!(format_axis(0.25), "0.25");
    }

    #[test]
    fn a_grant_row_states_its_spend_against_its_cap() {
        let grant = crate::domain::budget::Grant {
            id: "g1".to_owned(),
            amount_usd: 5.0,
            spent_usd: 0.5,
            reason: "Onboarding bonus".to_owned(),
            granted_by: "admin@example.com".to_owned(),
            expires_at: None,
        };

        let line = grant_line(&grant, jiff::Timestamp::now());
        assert_eq!(line.title, "Onboarding bonus");
        assert_eq!(line.amounts, "$0.5000 / $5.00 · 10%");
        assert_eq!(line.subtitle, "no expiry · by admin@example.com");
        assert!(!line.expiring_soon);
    }
}
