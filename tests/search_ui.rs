//! In-app search, driven through the page entity.

use candela_desktop::domain::dashboard::TelemetrySnapshot;
use candela_desktop::domain::usage::{SpanRecord, SpanStatus};
use candela_desktop::ui::pages::search::SearchPage;
use candela_desktop::ui::store::DashboardStore;
use gpui_kit::{
    AppContext as _, Context, Entity, Render, TestAppContext, VisualTestContext, Window, div,
    prelude::*,
};

struct Harness {
    page: Entity<SearchPage>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn span(id: &str, model: &str, name: &str, at: &str, status: SpanStatus) -> SpanRecord {
    SpanRecord {
        span_id: id.to_owned(),
        trace_id: format!("trace-{id}"),
        model: model.to_owned(),
        provider: "anthropic".to_owned(),
        input_tokens: 10,
        output_tokens: 5,
        total_tokens: 15,
        cost_usd: 0.01,
        duration_ms: 900.0,
        cache_read_tokens: 0,
        cache_creation_tokens: 0,
        status,
        timestamp: at.parse().unwrap(),
        name: name.to_owned(),
        input_content: None,
        output_content: None,
    }
}

fn snapshot() -> TelemetrySnapshot {
    TelemetrySnapshot {
        spans: vec![
            span(
                "abc123",
                "claude-opus-4",
                "messages.create",
                "2026-11-25T10:00:00Z",
                SpanStatus::Ok,
            ),
            span(
                "def456",
                "gemini-2.5-pro",
                "generateContent",
                "2026-11-25T11:00:00Z",
                SpanStatus::Error,
            ),
        ],
        ..TelemetrySnapshot::default()
    }
}

fn boot(cx: &mut TestAppContext) -> (Entity<SearchPage>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (harness, cx) = cx.add_window_view(|window, cx| {
        let store = cx.new(|_| DashboardStore::seeded(snapshot()));
        Harness {
            page: cx.new(|cx| SearchPage::new(store, window, cx)),
        }
    });
    let page = cx.update(|_, cx| harness.read(cx).page.clone());
    (page, cx)
}

#[gpui_kit::test]
fn an_empty_query_lists_every_span_in_the_window(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);
    let results = cx.update(|_, cx| page.read(cx).results(cx));

    assert_eq!(results.hits.len(), 2);
    assert_eq!(results.scanned, 2);
    assert_eq!(results.hits[0].span.span_id, "def456", "newest first");
}

#[gpui_kit::test]
fn typing_narrows_to_the_matching_span(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);
    cx.update(|_, cx| page.update(cx, |page, cx| page.set_text("gemini".into(), cx)));

    let results = cx.update(|_, cx| page.read(cx).results(cx));
    assert_eq!(results.hits.len(), 1);
    assert_eq!(results.hits[0].span.span_id, "def456");
    assert_eq!(results.by_model, [("gemini-2.5-pro".to_owned(), 1)]);
}

#[gpui_kit::test]
fn the_status_filter_narrows_independently_of_the_text(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);
    cx.update(|_, cx| page.update(cx, |page, cx| page.set_status(Some(SpanStatus::Error), cx)));

    let results = cx.update(|_, cx| page.read(cx).results(cx));
    assert_eq!(results.hits.len(), 1);
    assert_eq!(results.hits[0].span.status, SpanStatus::Error);
}

#[gpui_kit::test]
fn a_row_opens_and_closes(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);

    cx.update(|_, cx| page.update(cx, |page, cx| page.toggle_row("abc123", cx)));
    assert_eq!(
        cx.update(|_, cx| page.read(cx).expanded().map(str::to_owned)),
        Some("abc123".to_owned())
    );

    cx.update(|_, cx| page.update(cx, |page, cx| page.toggle_row("abc123", cx)));
    assert_eq!(
        cx.update(|_, cx| page.read(cx).expanded().map(str::to_owned)),
        None
    );
}
