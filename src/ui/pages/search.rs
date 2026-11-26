//! Search: find a span by anything you remember about it, in-app.
//!
//! Same snapshot as the trace table, ranked so an id match comes first, with the
//! matched field named on each row.

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::format;
use crate::domain::search::{SearchQuery, search};
use crate::domain::usage::SpanStatus;
use crate::ui::store::DashboardStore;
use crate::ui::widgets;
use crate::ui::widgets::span_detail::{span_detail, status_badge};

struct ResultsCache {
    snapshot: usize,
    query: SearchQuery,
    results: std::sync::Arc<crate::domain::search::Results>,
}

pub struct SearchPage {
    store: Entity<DashboardStore>,
    input: Entity<InputState>,
    query: SearchQuery,
    expanded: Option<String>,
    /// One search per snapshot and query, reused across scroll frames.
    results_cache: Option<ResultsCache>,
    focus: FocusHandle,
}

impl SearchPage {
    pub fn new(store: Entity<DashboardStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Span id, trace id, model, provider, or call name")
        });

        cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = this.input.read(cx).value().to_string();
                    this.set_text(text, cx);
                }
            },
        )
        .detach();

        Self {
            store,
            input,
            query: SearchQuery::default(),
            expanded: None,
            results_cache: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn query(&self) -> &SearchQuery {
        &self.query
    }

    pub fn set_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.query.text = text;
        cx.notify();
    }

    pub fn set_status(&mut self, status: Option<SpanStatus>, cx: &mut Context<Self>) {
        self.query.status = status;
        cx.notify();
    }

    pub fn expanded(&self) -> Option<&str> {
        self.expanded.as_deref()
    }

    pub fn toggle_row(&mut self, span_id: &str, cx: &mut Context<Self>) {
        self.expanded = if self.expanded.as_deref() == Some(span_id) {
            None
        } else {
            Some(span_id.to_owned())
        };
        cx.notify();
    }

    fn cached_results(&mut self, cx: &App) -> std::sync::Arc<crate::domain::search::Results> {
        let Some(snapshot) = self.store.read(cx).dashboard().snapshot() else {
            return std::sync::Arc::new(crate::domain::search::Results::default());
        };
        let key = std::sync::Arc::as_ptr(&snapshot.data) as usize;

        if let Some(cache) = &self.results_cache
            && cache.snapshot == key
            && cache.query == self.query
        {
            return cache.results.clone();
        }

        let results = std::sync::Arc::new(search(&snapshot.data.spans, &self.query));
        self.results_cache = Some(ResultsCache {
            snapshot: key,
            query: self.query.clone(),
            results: results.clone(),
        });
        results
    }

    pub fn results(&self, cx: &App) -> crate::domain::search::Results {
        let spans = self
            .store
            .read(cx)
            .dashboard()
            .snapshot()
            .map(|snapshot| snapshot.data.spans.clone())
            .unwrap_or_default();

        search(&spans, &self.query)
    }
}

impl Render for SearchPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let results = self.cached_results(cx);
        let narrowable = self.query.is_narrowed();
        let expanded = self.expanded.clone();

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Search",
                Some(if narrowable {
                    format!(
                        "{} of {} spans match",
                        results.hits.len(),
                        results.scanned
                    )
                } else {
                    format!("{} spans in the current window", results.scanned)
                }),
                None,
                self.status_filter(cx),
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .p_6()
                    .gap_4()
                    .child(
                        div()
                            .w_full()
                            .child(Input::new(&self.input).cleanable(true)),
                    )
                    .child(self.facets(&results, cx))
                    .child(if results.is_empty() {
                        widgets::empty_state(
                            if narrowable {
                                "Nothing matches that"
                            } else {
                                "No spans to search yet"
                            },
                            "Search covers the spans in the current time window. Widen it on Today or Dashboard.",
                            cx,
                        )
                    } else if expanded.is_none() {
                        let hits = results.clone();
                        let count = hits.hits.len();
                        // A match label only means something when there was a
                        // query to match.
                        let show_match = !self.query.text.trim().is_empty();
                        v_flex()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .child(
                                div().flex_1().min_h_0().child(
                                    uniform_list(
                                        "search-rows",
                                        count,
                                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                                            range
                                                .map(|index| {
                                                    this.row(&hits.hits[index], false, show_match, cx)
                                                })
                                                .collect::<Vec<_>>()
                                        }),
                                    )
                                    .h_full(),
                                ),
                            )
                            .into_any_element()
                    } else {
                        v_flex()
                            .flex_1()
                            .w_full()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .children(results.hits.iter().map(|hit| {
                                self.row(
                                    hit,
                                    expanded.as_deref() == Some(hit.span.span_id.as_str()),
                                    !self.query.text.trim().is_empty(),
                                    cx,
                                )
                            }))
                            .into_any_element()
                    }),
            )
    }
}

impl SearchPage {
    fn status_filter(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().items_center().gap_2();

        for (label, value) in [
            ("Any status", None),
            ("ok", Some(SpanStatus::Ok)),
            ("error", Some(SpanStatus::Error)),
        ] {
            let active = self.query.status == value;
            let entity = cx.entity();

            row = row.child(
                Button::new(ElementId::Name(format!("search-status-{label}").into()))
                    .label(label)
                    .small()
                    .when(active, |button| button.primary())
                    .when(!active, |button| button.ghost())
                    .on_click(move |_, _, cx| {
                        entity.update(cx, |page, cx| page.set_status(value, cx));
                    }),
            );
        }

        row.into_any_element()
    }

    /// Per-model hit counts, so a broad query is narrowed in one click.
    fn facets(
        &self,
        results: &crate::domain::search::Results,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if results.by_model.is_empty() {
            return div().into_any_element();
        }

        let mut row = h_flex().w_full().items_center().gap_2().flex_wrap();

        for (model, count) in &results.by_model {
            let model_for_click = model.clone();
            let entity = cx.entity();
            let is_query = self.query.text.trim() == model.as_str();

            row = row.child(
                Button::new(ElementId::Name(format!("facet-{model}").into()))
                    .label(format!("{model} · {count}"))
                    .small()
                    .when(is_query, |button| button.primary())
                    .when(!is_query, |button| button.ghost())
                    .on_click(move |_, _, cx| {
                        let model = model_for_click.clone();
                        entity.update(cx, |page, cx| {
                            let next = if page.query.text.trim() == model {
                                String::new()
                            } else {
                                model
                            };
                            page.set_text(next, cx);
                        });
                    }),
            );
        }

        row.into_any_element()
    }

    fn row(
        &self,
        hit: &crate::domain::search::Hit,
        expanded: bool,
        show_match: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let span = &hit.span;
        let id = span.span_id.clone();
        let entity = cx.entity();

        let summary = h_flex()
            .id(ElementId::Name(format!("search-{}", span.span_id).into()))
            .w_full()
            .items_center()
            .gap_3()
            .px_3()
            .h(px(52.))
            .rounded_md()
            .when(expanded, |this| this.bg(cx.theme().list_active))
            .hover(|this| this.bg(cx.theme().table_hover))
            .cursor_pointer()
            .on_click(move |_, _, cx| {
                let id = id.clone();
                entity.update(cx, |page, cx| page.toggle_row(&id, cx));
            })
            .child(
                div()
                    .w(px(64.))
                    .flex_shrink_0()
                    .text_xs()
                    .font_family("monospace")
                    .text_color(cx.theme().muted_foreground)
                    .child(format::clock_time(span.timestamp)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().text_ellipsis().child(span.model.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .text_ellipsis()
                            .child(format!("{} · {}", span.name, span.span_id)),
                    ),
            )
            .child(status_badge(span.status, cx))
            .child(
                div()
                    .w(px(72.))
                    .flex_shrink_0()
                    .text_xs()
                    .font_family("monospace")
                    .child(format::usd(span.cost_usd)),
            )
            .when(show_match, |this| {
                this.child(
                    div()
                        .w(px(86.))
                        .flex_shrink_0()
                        .text_xs()
                        .text_color(cx.theme().accent)
                        .child(format!("{} match", hit.matched.label())),
                )
            });

        if !expanded {
            return summary.into_any_element();
        }

        v_flex()
            .w_full()
            .child(summary)
            .child(span_detail(span, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use crate::domain::search::{MatchField, SearchQuery, search};
    use crate::domain::usage::{SpanRecord, SpanStatus};

    fn span() -> SpanRecord {
        SpanRecord {
            span_id: "abc".into(),
            trace_id: "t1".into(),
            model: "claude-opus-4".into(),
            provider: "anthropic".into(),
            input_tokens: 1,
            output_tokens: 1,
            total_tokens: 2,
            cost_usd: 0.0,
            duration_ms: 1.0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            status: SpanStatus::Ok,
            timestamp: "2026-11-25T10:00:00Z".parse().unwrap(),
            name: "chat".into(),
            input_content: None,
            output_content: None,
        }
    }

    #[test]
    fn the_page_search_matches_the_domain_search() {
        let rows = vec![span()];
        let results = search(
            &rows,
            &SearchQuery {
                text: "claude".into(),
                status: None,
            },
        );

        assert_eq!(results.hits.len(), 1);
        assert_eq!(results.hits[0].matched, MatchField::Model);
    }
}
