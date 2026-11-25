//! Traces: the span table, its filters, and the detail row.
//!
//! The local endpoint carries no prompt or completion text, so the detail row
//! shows what the payload actually has: identifiers, tokens, timing and a
//! latency bar. Nothing here invents content the proxy never sent.

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::format;
use crate::domain::traces::{self, Filter, SortColumn};
use crate::domain::usage::{SpanRecord, SpanStatus};
use crate::ui::store::DashboardStore;
use crate::ui::widgets;

pub struct TracesPage {
    store: Entity<DashboardStore>,
    search: Entity<InputState>,
    filter: Filter,
    sort: SortColumn,
    descending: bool,
    expanded: Option<String>,
    focus: FocusHandle,
}

impl TracesPage {
    pub fn new(store: Entity<DashboardStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search by model, provider, trace ID…")
        });

        cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = this.search.read(cx).value().to_string();
                    this.set_query(query, cx);
                }
            },
        )
        .detach();

        Self {
            store,
            search,
            filter: Filter::default(),
            sort: SortColumn::Time,
            descending: true,
            expanded: None,
            focus: cx.focus_handle(),
        }
    }

    /// Replaces the free-text query. The input box calls this on every change.
    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.filter.query = query;
        cx.notify();
    }

    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    pub fn expanded(&self) -> Option<&str> {
        self.expanded.as_deref()
    }

    pub fn sort(&self) -> (SortColumn, bool) {
        (self.sort, self.descending)
    }

    /// Rows the table currently shows.
    pub fn visible_rows(&self, cx: &App) -> Vec<SpanRecord> {
        let spans = self
            .store
            .read(cx)
            .dashboard()
            .snapshot()
            .map(|snapshot| snapshot.data.spans.clone())
            .unwrap_or_default();
        traces::apply(&spans, &self.filter, self.sort, self.descending)
    }

    /// Opens or closes a row. Public so a test can drive the same transition the
    /// click handler drives.
    pub fn toggle_row(&mut self, span_id: &str, cx: &mut Context<Self>) {
        self.expanded = if self.expanded.as_deref() == Some(span_id) {
            None
        } else {
            Some(span_id.to_owned())
        };
        cx.notify();
    }

    pub fn set_sort(&mut self, column: SortColumn, cx: &mut Context<Self>) {
        if self.sort == column {
            self.descending = !self.descending;
        } else {
            self.sort = column;
            // Text sorts read best A→Z; numbers read best biggest-first.
            self.descending = !matches!(column, SortColumn::Model);
        }
        cx.notify();
    }
}

impl Render for TracesPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self.visible_rows(cx);
        let all_spans = self
            .store
            .read(cx)
            .dashboard()
            .snapshot()
            .map(|snapshot| snapshot.data.spans.clone())
            .unwrap_or_default();
        let dashboard = self.store.read(cx).dashboard().clone();

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Traces",
                Some(format!("{} of {} spans", rows.len(), all_spans.len())),
                None,
                self.controls(&all_spans, cx),
                cx,
            ))
            .child(if dashboard.is_initial_load() {
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new().large())
                    .into_any_element()
            } else if let Some(error) = dashboard.error()
                && all_spans.is_empty()
            {
                widgets::failure_state(error, cx)
            } else if rows.is_empty() {
                widgets::empty_state(
                    if self.filter.is_narrowed() {
                        "No spans match your filters"
                    } else {
                        "No traces yet"
                    },
                    "Traces appear once LLM calls flow through the proxy.",
                    cx,
                )
            } else {
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .child(self.header_row(cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(rows.iter().map(|span| self.row(span, cx))),
                    )
                    .into_any_element()
            })
    }
}

impl TracesPage {
    fn controls(&self, spans: &[SpanRecord], cx: &mut Context<Self>) -> AnyElement {
        let models = traces::models(spans);
        let statuses = traces::statuses(spans);
        let selected_model = self.filter.model.clone();
        let selected_status = self.filter.status;

        let entity = cx.entity();

        let model_menu = {
            let entity = entity.clone();
            let models = models.clone();
            let current = selected_model.clone();
            move |menu: PopupMenu, _window: &mut Window, _cx: &mut Context<PopupMenu>| {
                let all = entity.clone();
                let menu = menu.item(PopupMenuItem::new("All models").on_click(
                    move |_, _, cx: &mut App| {
                        all.update(cx, |this, cx| {
                            this.filter.model = None;
                            cx.notify();
                        });
                    },
                ));

                models.iter().fold(menu, |menu, model| {
                    let model = model.clone();
                    let entity = entity.clone();
                    let is_current = current.as_deref() == Some(model.as_str());

                    menu.item(
                        PopupMenuItem::new(model.clone())
                            .checked(is_current)
                            .on_click(move |_, _, cx: &mut App| {
                                let model = model.clone();
                                entity.update(cx, |this, cx| {
                                    this.filter.model = Some(model);
                                    cx.notify();
                                });
                            }),
                    )
                })
            }
        };

        let status_menu = {
            let entity = entity.clone();
            let statuses = statuses.clone();
            move |menu: PopupMenu, _window: &mut Window, _cx: &mut Context<PopupMenu>| {
                let all = entity.clone();
                let menu = menu.item(PopupMenuItem::new("Any status").on_click(
                    move |_, _, cx: &mut App| {
                        all.update(cx, |this, cx| {
                            this.filter.status = None;
                            cx.notify();
                        });
                    },
                ));

                statuses.iter().fold(menu, |menu, status| {
                    let status = *status;
                    let entity = entity.clone();
                    let is_current = selected_status == Some(status);

                    menu.item(
                        PopupMenuItem::new(status_label(status))
                            .checked(is_current)
                            .on_click(move |_, _, cx: &mut App| {
                                entity.update(cx, |this, cx| {
                                    this.filter.status = Some(status);
                                    cx.notify();
                                });
                            }),
                    )
                })
            }
        };

        let mut row = h_flex().items_center().gap_2();

        row = row.child(
            div()
                .w(px(280.))
                .flex_shrink_0()
                .child(Input::new(&self.search).small().cleanable(true)),
        );

        row = row
            .child(
                gpui_kit::component::button::DropdownButton::new("trace-model-filter")
                    .button(
                        Button::new("trace-model-trigger")
                            .small()
                            .outline()
                            .label(selected_model.unwrap_or_else(|| "All models".to_owned())),
                    )
                    .dropdown_menu(model_menu),
            )
            .child(
                gpui_kit::component::button::DropdownButton::new("trace-status-filter")
                    .button(
                        Button::new("trace-status-trigger").small().outline().label(
                            selected_status
                                .map(status_label)
                                .unwrap_or_else(|| "Any status".to_owned()),
                        ),
                    )
                    .dropdown_menu(status_menu),
            )
            .child({
                let store = self.store.clone();
                let loading = self.store.read(cx).dashboard().is_fetching();
                Button::new("trace-refresh")
                    .label(if loading { "Refreshing…" } else { "Refresh" })
                    .small()
                    .outline()
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| store.refresh(cx));
                    })
            });

        row.into_any_element()
    }

    fn header_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = |label: &'static str, flex: f32, column: Option<SortColumn>| {
            let mut cell = h_flex()
                .flex_grow(flex)
                .flex_basis(px(0.))
                .items_center()
                .gap_1();

            if let Some(column) = column {
                let active = self.sort == column;
                let arrow = if !active {
                    ""
                } else if self.descending {
                    " ↓"
                } else {
                    " ↑"
                };

                cell = cell.child(
                    div()
                        .id(("sort", column as usize))
                        .text_xs()
                        .text_color(if active {
                            cx.theme().foreground
                        } else {
                            cx.theme().muted_foreground
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.set_sort(column, cx)))
                        .child(format!("{label}{arrow}")),
                );
            } else {
                cell = cell.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                );
            }

            cell.into_any_element()
        };

        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(theme_band(cx))
            .child(header("Time", 2.0, Some(SortColumn::Time)))
            .child(header("Model", 3.0, Some(SortColumn::Model)))
            .child(header("Provider", 2.0, None))
            .child(header("Status", 1.0, None))
            .child(header("Tokens", 2.0, Some(SortColumn::Tokens)))
            .child(header("Cost", 1.0, Some(SortColumn::Cost)))
            .child(header("Latency", 1.0, Some(SortColumn::Latency)))
            .child(div().w(px(16.)).flex_shrink_0())
    }

    fn row(&self, span: &SpanRecord, cx: &mut Context<Self>) -> AnyElement {
        let span = span.clone();
        let expanded = self.expanded.as_deref() == Some(span.span_id.as_str());
        let id = span.span_id.clone();
        let row_cx = cx.entity();

        let summary_row = h_flex()
            .id(ElementId::Name(format!("span-{}", span.span_id).into()))
            .w_full()
            .items_center()
            .gap_3()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(expanded, |this| this.bg(cx.theme().list_active))
            .hover(|this| this.bg(cx.theme().table_hover))
            .cursor_pointer()
            .on_click({
                let entity = row_cx.clone();
                let id = id.clone();
                move |_, _, cx| {
                    entity.update(cx, |this, cx| this.toggle_row(&id, cx));
                }
            })
            .child(
                div()
                    .flex_grow(2.0)
                    .flex_basis(px(0.))
                    .text_xs()
                    .font_family("monospace")
                    .child(format::clock_time(span.timestamp)),
            )
            .child(
                div()
                    .flex_grow(3.0)
                    .flex_basis(px(0.))
                    .text_sm()
                    .text_ellipsis()
                    .child(span.model.clone()),
            )
            .child(
                div()
                    .flex_grow(2.0)
                    .flex_basis(px(0.))
                    .text_xs()
                    .text_ellipsis()
                    .text_color(cx.theme().muted_foreground)
                    .child(span.provider.clone()),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .flex_basis(px(0.))
                    .child(status_badge(span.status, cx)),
            )
            .child(
                div()
                    .flex_grow(2.0)
                    .flex_basis(px(0.))
                    .text_xs()
                    .font_family("monospace")
                    .child(format::tokens(span.total_tokens)),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .flex_basis(px(0.))
                    .text_xs()
                    .font_family("monospace")
                    .child(format::usd(span.cost_usd)),
            )
            .child(
                div()
                    .flex_grow(1.0)
                    .flex_basis(px(0.))
                    .text_xs()
                    .font_family("monospace")
                    .text_color(latency_color(span.duration_ms, cx))
                    .child(format::latency(span.duration_ms)),
            )
            .child(
                div()
                    .w(px(16.))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(if expanded { "▾" } else { "▸" }),
            );

        if !expanded {
            return summary_row.into_any_element();
        }

        v_flex()
            .w_full()
            .child(summary_row)
            .child(detail(&span, cx))
            .into_any_element()
    }
}

fn theme_band(cx: &App) -> Hsla {
    crate::ui::theme::surface(cx)
}

fn status_label(status: SpanStatus) -> String {
    match status {
        SpanStatus::Ok => "ok".to_owned(),
        SpanStatus::Error => "error".to_owned(),
        SpanStatus::Unset => "unset".to_owned(),
    }
}

fn status_badge(status: SpanStatus, cx: &App) -> AnyElement {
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

fn latency_color(ms: f64, cx: &App) -> Hsla {
    if ms < 1_000.0 {
        cx.theme().success
    } else if ms < 5_000.0 {
        cx.theme().warning
    } else {
        cx.theme().danger
    }
}

/// Four columns of facts plus a latency bar, matching the Flutter detail row.
fn detail(span: &SpanRecord, cx: &App) -> AnyElement {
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
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*`
    // would shadow the builtin `#[test]` attribute.
    use super::status_label;
    use crate::domain::usage::SpanStatus;

    #[test]
    fn status_labels_match_the_wire_wording() {
        assert_eq!(status_label(SpanStatus::Ok), "ok");
        assert_eq!(status_label(SpanStatus::Error), "error");
        assert_eq!(status_label(SpanStatus::Unset), "unset");
    }
}
