//! Diagnostics: the checks, their results, and one button to run them again.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::diagnostics::{CheckStatus, DiagnosticEntry, Summary};
use crate::services::diagnostics;
use crate::ui::widgets;

pub struct DiagnosticsPage {
    entries: Vec<DiagnosticEntry>,
    running: bool,
    focus: FocusHandle,
}

impl DiagnosticsPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            entries: Vec::new(),
            running: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn entries(&self) -> &[DiagnosticEntry] {
        &self.entries
    }

    pub fn summary(&self) -> Summary {
        Summary::of(&self.entries)
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Runs every check off the UI thread and replaces the table when done.
    pub fn run(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        self.running = true;
        cx.notify();

        let task = cx.background_executor().spawn(async { diagnostics::run() });

        cx.spawn(async move |this, cx| {
            let report = task.await;
            this.update(cx, |this, cx| {
                this.entries = report.entries;
                this.running = false;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Replaces the table, for tests and for screenshots.
    pub fn set_entries(&mut self, entries: Vec<DiagnosticEntry>, cx: &mut Context<Self>) {
        self.entries = entries;
        self.running = false;
        cx.notify();
    }
}

impl Render for DiagnosticsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = self.summary();

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Diagnostics",
                Some(summary.headline()),
                Some(summary_badge(summary, cx)),
                self.controls(cx),
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .p_6()
                    .gap_3()
                    .when(self.running, |this| {
                        this.child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(Spinner::new().small())
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child("Running checks…"),
                                ),
                        )
                    })
                    .when(!self.running && self.entries.is_empty(), |this| {
                        this.child(
                            div()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child("Run the checks to see whether this machine can talk to the proxy."),
                        )
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(self.entries.iter().map(|entry| row(entry, cx))),
                    ),
            )
    }
}

impl DiagnosticsPage {
    fn controls(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("diagnostics-run")
            .label(if self.running {
                "Running…"
            } else {
                "Run checks"
            })
            .small()
            .when(!self.running, |button| button.primary())
            .on_click(cx.listener(|this, _, _, cx| this.run(cx)))
            .into_any_element()
    }
}

fn summary_badge(summary: Summary, cx: &App) -> AnyElement {
    if summary.passed + summary.warned + summary.failed == 0 {
        return div().into_any_element();
    }

    let color = if summary.failed > 0 {
        cx.theme().danger
    } else if summary.warned > 0 {
        cx.theme().warning
    } else {
        cx.theme().success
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
        .child(format!(
            "{} pass · {} warn · {} fail",
            summary.passed, summary.warned, summary.failed
        ))
        .into_any_element()
}

fn row(entry: &DiagnosticEntry, cx: &App) -> AnyElement {
    let (color, label) = status_style(entry.status, cx);

    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .w(px(56.))
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(color.opacity(0.12))
                .text_xs()
                .text_color(color)
                .child(label),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_sm().child(entry.label.clone()))
                .when_some(entry.detail.clone(), |this, detail| {
                    this.child(
                        div()
                            .text_xs()
                            .font_family("monospace")
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    )
                }),
        )
        .into_any_element()
}

fn status_style(status: CheckStatus, cx: &App) -> (Hsla, &'static str) {
    match status {
        CheckStatus::Pass => (cx.theme().success, "pass"),
        CheckStatus::Warn => (cx.theme().warning, "warn"),
        CheckStatus::Fail => (cx.theme().danger, "fail"),
        CheckStatus::Info => (cx.theme().info, "info"),
        CheckStatus::Running => (cx.theme().muted_foreground, "…"),
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use crate::domain::diagnostics::{DiagnosticEntry, Summary};

    #[test]
    fn the_page_headline_matches_the_entries() {
        let entries = vec![
            DiagnosticEntry::pass("Config file", "/tmp/config.yaml"),
            DiagnosticEntry::fail("Local proxy", "nothing on port 8181"),
        ];
        assert_eq!(Summary::of(&entries).headline(), "1 failed");
    }
}
