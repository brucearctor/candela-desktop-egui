//! The Local Services card: one row per configured runtime, with the buttons
//! that start and stop it.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use jiff::Timestamp;

use crate::domain::process::{ManagedProcess, ProcessState};
use crate::ui::process_store::ProcessStore;

pub fn local_services(store: &Entity<ProcessStore>, cx: &App) -> AnyElement {
    if store.read(cx).rows().is_empty() {
        return div().into_any_element();
    }

    let rows: Vec<ManagedProcess> = store.read(cx).rows().into_iter().cloned().collect();
    let expanded = store.read(cx).expanded_log();

    super::panel(cx)
        .w_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Local Services"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Runtimes this app can start for you"),
                ),
        )
        .children(
            rows.iter()
                .map(|process| row(store, process, expanded == Some(process.kind), cx)),
        )
        .into_any_element()
}

fn row(
    store: &Entity<ProcessStore>,
    process: &ManagedProcess,
    log_open: bool,
    cx: &App,
) -> AnyElement {
    let kind = process.kind;
    let now = Timestamp::now();

    let owned = store.read(cx).owns(kind);

    let hint = match process.state {
        ProcessState::Running => {
            let mut parts = vec![format!("port {}", process.port)];
            if let Some(pid) = process.pid {
                parts.push(format!("pid {pid}"));
            }
            let uptime = process.uptime_label(now);
            if !uptime.is_empty() {
                parts.push(uptime);
            }
            if !owned {
                parts.push("started outside this app".to_owned());
            }
            parts.join(" · ")
        }
        ProcessState::Starting => "starting…".to_owned(),
        ProcessState::Stopping => "stopping…".to_owned(),
        ProcessState::Detecting => "checking…".to_owned(),
        ProcessState::NotInstalled => {
            if kind.binary().is_none() {
                "started from its own application".to_owned()
            } else if kind == crate::domain::process::RuntimeKind::Proxy {
                "not installed — install it from Settings".to_owned()
            } else {
                "not installed or not found in PATH".to_owned()
            }
        }
        ProcessState::Error => process
            .error
            .clone()
            .unwrap_or_else(|| "failed to start".to_owned()),
        ProcessState::Stopped => {
            if kind.binary().is_none() {
                "started from its own application".to_owned()
            } else {
                format!("not running · port {}", process.port)
            }
        }
    };

    let mut controls = h_flex().items_center().gap_2();

    if process.can_start() && !process.state.is_transitioning() {
        let store = store.clone();
        controls = controls.child(
            Button::new(ElementId::Name(format!("start-{}", kind.id()).into()))
                .label("Start")
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.start(kind, cx));
                }),
        );
    }

    if process.can_stop() && owned {
        let store = store.clone();
        controls = controls.child(
            Button::new(ElementId::Name(format!("stop-{}", kind.id()).into()))
                .label("Stop")
                .small()
                .ghost()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.stop(kind, cx));
                }),
        );
    }

    if !process.log.is_empty() || process.state == ProcessState::Error {
        let store = store.clone();
        controls = controls.child(
            Button::new(ElementId::Name(format!("logs-{}", kind.id()).into()))
                .label(if log_open { "Hide log" } else { "Log" })
                .small()
                .ghost()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.toggle_log(kind, cx));
                }),
        );
    }

    v_flex()
        .w_full()
        .gap_2()
        .child(
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .w(px(32.))
                        .h(px(32.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().background)
                        .child(div().text_sm().child(kind.glyph())),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(kind.display_name()),
                                )
                                .child(status_badge(process.state, cx)),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_ellipsis()
                                .text_color(if process.state == ProcessState::Error {
                                    cx.theme().danger
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(hint),
                        ),
                )
                .child(controls),
        )
        .when(log_open, |this| this.child(log_panel(process, cx)))
        .into_any_element()
}

fn status_badge(state: ProcessState, cx: &App) -> AnyElement {
    let color = match state {
        ProcessState::Running => cx.theme().success,
        ProcessState::Starting | ProcessState::Stopping => cx.theme().warning,
        ProcessState::Error => cx.theme().danger,
        ProcessState::Stopped | ProcessState::Detecting | ProcessState::NotInstalled => {
            cx.theme().muted_foreground
        }
    };

    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .border_1()
        .border_color(color.opacity(0.3))
        .text_xs()
        .text_color(color)
        .child(state.label())
        .into_any_element()
}

fn log_panel(process: &ManagedProcess, cx: &App) -> AnyElement {
    let lines: Vec<String> = process.log.iter().cloned().collect();

    v_flex()
        .w_full()
        .max_h(px(160.))
        .overflow_y_scrollbar()
        .rounded_md()
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border)
        .p_3()
        .gap_1()
        .when(process.is_truncated(), |this| {
            this.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "last {} lines",
                        crate::domain::process::MAX_LOG_LINES
                    )),
            )
        })
        .children(lines.into_iter().map(|line| {
            div()
                .text_xs()
                .font_family("monospace")
                .text_color(cx.theme().muted_foreground)
                .child(line)
        }))
        .into_any_element()
}
