use candela_desktop::domain::config::CandelaConfig;
use candela_desktop::services::config::{ConfigSource, LoadedConfig};
use candela_desktop::services::local_api::LocalApi;
use candela_desktop::ui::shell::{self, Page, Shell};
use candela_desktop::ui::store::DashboardStore;
// Explicit imports: `gpui_kit::*` also pulls GPUI's own `test` macro, which
// shadows the builtin attribute and makes `#[gpui_kit::test]` recurse.
use gpui_kit::{AppContext as _, Entity, TestAppContext, VisualTestContext};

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
        // A closed port and no `start`: no polling, no network, no timers. The
        // page renders its error state, which is what an unconfigured install
        // shows anyway.
        let store = cx.new(|_| DashboardStore::seeded_with(Default::default(), existing_config()));
        Shell::with_store(window, store, cx)
    })
}

fn current_page(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Page {
    cx.update(|_, cx| shell.read(cx).page())
}

#[gpui_kit::test]
fn the_app_opens_on_today(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);
    assert_eq!(current_page(&shell, cx), Page::Today);
}

#[gpui_kit::test]
fn page_shortcuts_follow_sidebar_order(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);

    for (shortcut, expected) in [
        ("ctrl-2", Page::Diagnostics),
        ("ctrl-3", Page::Dashboard),
        ("ctrl-4", Page::Traces),
        ("ctrl-5", Page::Search),
        ("ctrl-6", Page::Models),
        ("ctrl-7", Page::Catalog),
        ("ctrl-8", Page::Settings),
        ("ctrl-1", Page::Today),
    ] {
        cx.simulate_keystrokes(shortcut);
        assert_eq!(current_page(&shell, cx), expected, "after {shortcut}");
    }
}

#[gpui_kit::test]
fn a_shortcut_returns_to_a_page_already_visited(cx: &mut TestAppContext) {
    let (shell, cx) = boot(cx);

    cx.simulate_keystrokes("ctrl-4");
    assert_eq!(current_page(&shell, cx), Page::Traces);

    cx.simulate_keystrokes("ctrl-1");
    assert_eq!(current_page(&shell, cx), Page::Today);

    cx.simulate_keystrokes("ctrl-4");
    assert_eq!(current_page(&shell, cx), Page::Traces);
}

#[gpui_kit::test]
fn hiding_and_showing_toggles_dashboard_fetch_eligibility(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        shell::init(cx);
    });
    let store = cx.update(|cx| {
        cx.new(|_| {
            DashboardStore::with_api(
                LocalApi::with_base_url("http://127.0.0.1:1"),
                existing_config(),
            )
        })
    });

    cx.update(|cx| {
        store.update(cx, |store, cx| {
            store.set_visible(false, cx);
            assert!(
                !store
                    .dashboard()
                    .should_fetch(jiff::Timestamp::now(), jiff::SignedDuration::ZERO),
                "hidden store must suppress background polls"
            );
            assert!(!store.dashboard().is_fetching());

            store.set_visible(true, cx);
            assert!(
                store.dashboard().is_fetching(),
                "becoming visible after TTL must trigger a refresh"
            );
        });
    });
}
