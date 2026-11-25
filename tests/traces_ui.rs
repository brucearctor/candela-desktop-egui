//! The trace table's interactions, driven through the real widgets.

use candela_desktop::domain::config::CandelaConfig;
use candela_desktop::domain::dashboard::TelemetrySnapshot;
use candela_desktop::domain::traces::SortColumn;
use candela_desktop::domain::usage::{
    SpanRecord, SpanStatus, UsageSummary, breakdown_by_model, summarize,
};
use candela_desktop::services::config::{ConfigSource, LoadedConfig};
use candela_desktop::ui::shell::{self, Page, Shell};
use candela_desktop::ui::store::DashboardStore;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};

fn span(id: &str, model: &str, at: &str) -> SpanRecord {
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
        status: SpanStatus::Ok,
        timestamp: at.parse().unwrap(),
        name: "chat".to_owned(),
        input_content: None,
        output_content: None,
    }
}

fn snapshot() -> TelemetrySnapshot {
    let spans = vec![
        span("a", "claude-opus-4", "2026-11-25T10:00:00Z"),
        span("b", "gemini-2.5-pro", "2026-11-25T11:00:00Z"),
    ];

    TelemetrySnapshot {
        models: breakdown_by_model(&spans),
        summary: UsageSummary {
            total_calls: spans.len() as u64,
            ..summarize(&spans)
        },
        spans,
        ..TelemetrySnapshot::default()
    }
}

/// A config that reports a file, so the shell shows the app instead of the
/// first-run wizard. The file is written but never read by these tests.
fn existing_config() -> LoadedConfig {
    let path = std::env::temp_dir().join("candela-ui-tests-config.yaml");
    let _ = std::fs::write(&path, "port: 8181\n");

    LoadedConfig {
        config: CandelaConfig::default(),
        path,
        source: ConfigSource::File,
        modified_at: None,
        warnings: Vec::new(),
    }
}

fn boot(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        shell::init(cx);
    });

    cx.add_window_view(|window, cx| {
        let store = cx.new(|_| DashboardStore::seeded_with(snapshot(), existing_config()));
        Shell::with_store(window, store, cx)
    })
}

#[gpui_kit::test]
fn the_traces_page_lists_spans_newest_first(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);
    cx.simulate_keystrokes("ctrl-4");

    assert_eq!(cx.update(|_, cx| shell.read(cx).page()), Page::Traces);

    let traces = cx.update(|_, cx| shell.read(cx).traces_entity().clone());
    let rows = cx.update(|_, cx| traces.read(cx).visible_rows(cx));

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].span_id, "b", "newest first");
}

#[gpui_kit::test]
fn a_row_opens_and_closes(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);
    cx.simulate_keystrokes("ctrl-4");

    let traces = cx.update(|_, cx| shell.read(cx).traces_entity().clone());
    assert_eq!(
        cx.update(|_, cx| traces.read(cx).expanded().map(str::to_owned)),
        None
    );

    cx.update(|_, cx| traces.update(cx, |page, cx| page.toggle_row("a", cx)));
    assert_eq!(
        cx.update(|_, cx| traces.read(cx).expanded().map(str::to_owned)),
        Some("a".to_owned())
    );

    // The same row again closes it, and a different row replaces it.
    cx.update(|_, cx| traces.update(cx, |page, cx| page.toggle_row("a", cx)));
    assert_eq!(
        cx.update(|_, cx| traces.read(cx).expanded().map(str::to_owned)),
        None
    );
    cx.update(|_, cx| traces.update(cx, |page, cx| page.toggle_row("b", cx)));
    assert_eq!(
        cx.update(|_, cx| traces.read(cx).expanded().map(str::to_owned)),
        Some("b".to_owned())
    );
}

#[gpui_kit::test]
fn sorting_by_model_reorders_the_rows(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);
    cx.simulate_keystrokes("ctrl-4");

    let traces = cx.update(|_, cx| shell.read(cx).traces_entity().clone());
    cx.update(|_, cx| {
        traces.update(cx, |page, cx| {
            page.set_sort(SortColumn::Model, cx);
        })
    });

    let rows = cx.update(|_, cx| traces.read(cx).visible_rows(cx));
    assert_eq!(rows[0].model, "claude-opus-4");
    assert_eq!(rows[1].model, "gemini-2.5-pro");

    // Toggling the same column flips the direction.
    cx.update(|_, cx| {
        traces.update(cx, |page, cx| {
            page.set_sort(SortColumn::Model, cx);
        })
    });
    let rows = cx.update(|_, cx| traces.read(cx).visible_rows(cx));
    assert_eq!(rows[0].model, "gemini-2.5-pro");
}

#[gpui_kit::test]
fn the_search_box_narrows_the_table(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);
    cx.simulate_keystrokes("ctrl-4");

    let traces = cx.update(|_, cx| shell.read(cx).traces_entity().clone());
    assert_eq!(cx.update(|_, cx| traces.read(cx).visible_rows(cx)).len(), 2);

    cx.update(|_, cx| {
        traces.update(cx, |page, cx| {
            page.set_query("gemini".to_owned(), cx);
        })
    });

    let rows = cx.update(|_, cx| traces.read(cx).visible_rows(cx));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].model, "gemini-2.5-pro");
}
