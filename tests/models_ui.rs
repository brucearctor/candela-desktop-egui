//! The Models page's two tabs over seeded state.

use candela_desktop::domain::catalog::{Catalog, CatalogEntry};
use candela_desktop::domain::dashboard::TelemetrySnapshot;
use candela_desktop::domain::usage::{SpanRecord, SpanStatus};
use candela_desktop::ui::catalog_store::CatalogStore;
use candela_desktop::ui::pages::models::{ModelsPage, ModelsTab};
use candela_desktop::ui::store::DashboardStore;
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};

fn span(model: &str, cost: f64, input: u64, cache_read: u64) -> SpanRecord {
    SpanRecord {
        span_id: format!("{model}-1"),
        trace_id: format!("trace-{model}"),
        model: model.to_owned(),
        provider: "anthropic".to_owned(),
        input_tokens: input,
        output_tokens: input / 2,
        total_tokens: input + input / 2,
        cost_usd: cost,
        duration_ms: 1_200.0,
        cache_read_tokens: cache_read,
        cache_creation_tokens: 0,
        status: SpanStatus::Ok,
        timestamp: "2026-11-25T10:00:00Z".parse().unwrap(),
        name: "chat".to_owned(),
        input_content: None,
        output_content: None,
    }
}

fn dashboard() -> TelemetrySnapshot {
    TelemetrySnapshot {
        spans: vec![
            span("claude-opus-4", 1.5, 1_000, 600),
            span("gemini-2.5-pro", 0.5, 1_000, 0),
        ],
        ..TelemetrySnapshot::default()
    }
}

fn catalog() -> Catalog {
    Catalog {
        entries: vec![
            CatalogEntry {
                model_id: "gemini-2.5-pro".to_owned(),
                provider: "google".to_owned(),
                display_name: "Gemini 2.5 Pro".to_owned(),
                input_per_million: 1.25,
                output_per_million: 10.0,
                enabled: true,
                ..Default::default()
            },
            CatalogEntry {
                model_id: "claude-opus-4".to_owned(),
                provider: "anthropic".to_owned(),
                display_name: "Claude Opus 4".to_owned(),
                input_per_million: 15.0,
                output_per_million: 75.0,
                enabled: true,
                ..Default::default()
            },
        ],
        source: "team".to_owned(),
        admin_editable: true,
        ..Catalog::default()
    }
}

fn boot(cx: &mut TestAppContext) -> (Entity<ModelsPage>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);

    cx.add_window_view(|window, cx| {
        let dashboard_store = cx.new(|_| DashboardStore::seeded(dashboard()));
        let catalog_store = cx.new(|_| CatalogStore::seeded(8181, catalog()));
        ModelsPage::new(catalog_store, dashboard_store, window, cx)
    })
}

#[gpui_kit::test]
fn the_catalog_tab_sorts_by_name_by_default(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);

    let rows = cx.update(|_, cx| page.read(cx).catalog_rows(cx));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].title(), "Claude Opus 4");
    assert_eq!(rows[1].title(), "Gemini 2.5 Pro");
}

#[gpui_kit::test]
fn the_usage_tab_computes_per_model_stats_from_spans(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);
    cx.update(|_, cx| page.update(cx, |page, cx| page.set_tab(ModelsTab::Usage, cx)));

    let rows = cx.update(|_, cx| page.read(cx).usage_rows(cx));
    assert_eq!(rows.len(), 2);
    // Most expensive first.
    assert_eq!(rows[0].model, "claude-opus-4");
    assert_eq!(rows[0].calls, 1);
    assert_eq!(rows[0].cost_usd, 1.5);

    let efficiency = rows[0].cache_efficiency().unwrap();
    assert_eq!(efficiency.tier.label(), "Excellent");
    assert!(
        rows[1].cache_efficiency().is_none(),
        "no cache reads means no tier"
    );
}

#[gpui_kit::test]
fn searching_narrows_the_catalog(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);
    cx.update(|_, cx| page.update(cx, |page, cx| page.set_query("gemini".to_owned(), cx)));

    let rows = cx.update(|_, cx| page.read(cx).catalog_rows(cx));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].provider, "google");
}

#[gpui_kit::test]
fn clicking_a_sort_header_flips_between_ascending_and_descending(cx: &mut TestAppContext) {
    let (page, cx) = boot(cx);

    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.set_sort(
                candela_desktop::ui::pages::models::CatalogSort::InputPrice,
                cx,
            )
        })
    });
    let rows = cx.update(|_, cx| page.read(cx).catalog_rows(cx));
    assert_eq!(rows[0].title(), "Gemini 2.5 Pro");

    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.set_sort(
                candela_desktop::ui::pages::models::CatalogSort::InputPrice,
                cx,
            )
        })
    });
    let rows = cx.update(|_, cx| page.read(cx).catalog_rows(cx));
    assert_eq!(rows[0].title(), "Claude Opus 4");
}
