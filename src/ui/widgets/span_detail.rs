//! The span detail block, shared by the trace table and the search results.

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::format;
use crate::domain::usage::{SpanRecord, SpanStatus};

pub fn status_label(status: SpanStatus) -> String {
    match status {
        SpanStatus::Ok => "ok".to_owned(),
        SpanStatus::Error => "error".to_owned(),
        SpanStatus::Unset => "unset".to_owned(),
    }
}

pub fn status_badge(status: SpanStatus, cx: &App) -> AnyElement {
    let (text, color) = match status {
        SpanStatus::Ok => ("ok", cx.theme().success),
        SpanStatus::Error => ("error", cx.theme().danger),
        SpanStatus::Unset => ("unset", cx.theme().muted_foreground),
    };

    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .text_xs()
        .text_color(color)
        .child(text)
        .into_any_element()
}

/// Green under a second, amber under five, red beyond. Same thresholds as the
/// Flutter latency bars.
pub fn latency_color(ms: f64, cx: &App) -> Hsla {
    if ms < 1_000.0 {
        cx.theme().success
    } else if ms < 5_000.0 {
        cx.theme().warning
    } else {
        cx.theme().danger
    }
}

/// Four columns of facts plus a latency bar, matching the Flutter detail row.
pub fn span_detail(span: &SpanRecord, cx: &App) -> AnyElement {
    let column = |title: &'static str, rows: Vec<(&'static str, String)>, cx: &App| {
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(title),
            )
            .children(rows.into_iter().map(|(label, value)| {
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(62.))
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_family("monospace")
                            .text_ellipsis()
                            .child(value),
                    )
                    .into_any_element()
            }))
            .into_any_element()
    };

    let fraction = (span.duration_ms / 10_000.0).clamp(0.0, 1.0) as f32;

    v_flex()
        .w_full()
        .gap_3()
        .px_12()
        .py_3()
        .bg(cx.theme().muted)
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap_4()
                .child(column(
                    "Identifiers",
                    vec![
                        ("Span ID", span.span_id.clone()),
                        ("Trace ID", span.trace_id.clone()),
                        ("Name", span.name.clone()),
                    ],
                    cx,
                ))
                .child(column(
                    "Tokens",
                    vec![
                        ("Input", span.input_tokens.to_string()),
                        ("Output", span.output_tokens.to_string()),
                        ("Total", span.total_tokens.to_string()),
                    ],
                    cx,
                ))
                .child(column(
                    "Performance",
                    vec![
                        ("Latency", format::latency(span.duration_ms)),
                        ("Cost", format!("${:.6}", span.cost_usd)),
                        ("Status", status_label(span.status)),
                    ],
                    cx,
                ))
                .child(column(
                    "Timing",
                    vec![
                        ("At", format::date_time(span.timestamp)),
                        ("Provider", span.provider.clone()),
                        ("Model", span.model.clone()),
                    ],
                    cx,
                )),
        )
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Duration"),
                )
                .child(
                    div()
                        .w(px(200.))
                        .h(px(4.))
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .h(px(4.))
                                .rounded_full()
                                .w(relative(fraction))
                                .bg(latency_color(span.duration_ms, cx)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .text_color(latency_color(span.duration_ms, cx))
                        .child(format!("{:.0}ms", span.duration_ms)),
                ),
        )
        .when(
            span.input_content.is_some() || span.output_content.is_some(),
            |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_4()
                        .when_some(span.input_content.clone(), |this, content| {
                            this.child(content_block("Prompt", content, cx))
                        })
                        .when_some(span.output_content.clone(), |this, content| {
                            this.child(content_block("Completion", content, cx))
                        }),
                )
            },
        )
        .into_any_element()
}

/// Prompt or completion text. Bounded height with its own scroll, because a
/// prompt can be thousands of tokens and would otherwise push the row's facts
/// off the screen.
fn content_block(title: &'static str, content: String, cx: &App) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(title),
        )
        .child(
            div()
                .max_h(px(120.))
                .overflow_y_scrollbar()
                .rounded_sm()
                .bg(cx.theme().background)
                .p_2()
                .text_xs()
                .font_family("monospace")
                .child(content),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use super::status_label;
    use crate::domain::usage::SpanStatus;

    #[test]
    fn status_labels_match_the_wire_wording() {
        assert_eq!(status_label(SpanStatus::Ok), "ok");
        assert_eq!(status_label(SpanStatus::Error), "error");
        assert_eq!(status_label(SpanStatus::Unset), "unset");
    }
}
