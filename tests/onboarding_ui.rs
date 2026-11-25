//! The first-run wizard, driven through the page entity it exposes.

use std::cell::Cell;
use std::rc::Rc;

use candela_desktop::services::config::LoadedConfig;
use candela_desktop::services::local_api::LocalApi;
use candela_desktop::ui::pages::onboarding::{OnboardingPage, Step};
use candela_desktop::ui::store::DashboardStore;
use gpui_kit::{
    AppContext as _, Context, Entity, Render, TestAppContext, VisualTestContext, Window, div,
    prelude::*,
};

/// A window whose only job is to own the page entity.
struct Harness {
    page: Entity<OnboardingPage>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn config_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("candela-onboarding-ui");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn boot(
    cx: &mut TestAppContext,
    path: std::path::PathBuf,
) -> (
    Entity<OnboardingPage>,
    Rc<Cell<bool>>,
    &mut VisualTestContext,
) {
    cx.update(gpui_kit::init);

    let completed = Rc::new(Cell::new(false));
    let flag = completed.clone();

    let (harness, cx) = cx.add_window_view(move |window, cx| {
        // A store pointed at a path with no file: exactly the first run.
        let store = cx.new(|_| {
            DashboardStore::with_api(
                LocalApi::with_base_url("http://127.0.0.1:1"),
                LoadedConfig::missing(path),
            )
        });

        let page =
            cx.new(|cx| OnboardingPage::new(store, Rc::new(move |_cx| flag.set(true)), window, cx));

        Harness { page }
    });

    let page = cx.update(|_, cx| harness.read(cx).page.clone());
    (page, completed, cx)
}

#[gpui_kit::test]
fn the_wizard_opens_on_welcome(cx: &mut TestAppContext) {
    let (page, _completed, cx) = boot(cx, config_path("welcome.yaml"));
    assert_eq!(cx.update(|_, cx| page.read(cx).step()), Step::Welcome);
    assert!(cx.update(|_, cx| page.read(cx).chosen().is_empty()));
}

#[gpui_kit::test]
fn providers_toggle_on_and_off(cx: &mut TestAppContext) {
    let (page, _completed, cx) = boot(cx, config_path("toggle.yaml"));

    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.go_to(Step::Providers, cx);
            page.toggle_provider("ollama", cx);
            page.toggle_provider("anthropic", cx);
        })
    });
    assert_eq!(
        cx.update(|_, cx| page.read(cx).chosen().to_vec()),
        ["ollama", "anthropic"]
    );

    cx.update(|_, cx| page.update(cx, |page, cx| page.toggle_provider("ollama", cx)));
    assert_eq!(
        cx.update(|_, cx| page.read(cx).chosen().to_vec()),
        ["anthropic"]
    );
}

#[gpui_kit::test]
fn finishing_writes_a_config_the_app_can_read_back(cx: &mut TestAppContext) {
    let path = config_path("written.yaml");
    let (page, completed, cx) = boot(cx, path.clone());

    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.go_to(Step::Providers, cx);
            page.toggle_provider("vllm", cx);
            page.go_to(Step::Review, cx);
            page.finish(cx);
        })
    });

    assert!(completed.get(), "the wizard must hand control back");
    assert!(path.is_file(), "no config was written");

    let text = std::fs::read_to_string(&path).unwrap();
    let parsed = candela_desktop::services::config::parse_str(&text).unwrap();
    assert_eq!(parsed.config.port, 8181);
    assert_eq!(parsed.config.providers.len(), 1);
    assert_eq!(parsed.config.providers[0].name, "vllm");
    assert!(text.starts_with("# Candela configuration"));
}

#[gpui_kit::test]
fn a_failed_write_reports_why_and_does_not_claim_to_be_finished(cx: &mut TestAppContext) {
    // A path under a file, so the write cannot create the directory.
    let blocker = config_path("blocker");
    std::fs::write(&blocker, "not a directory").unwrap();
    let path = blocker.join("nested").join("config.yaml");

    let (page, completed, cx) = boot(cx, path);

    cx.update(|_, cx| {
        page.update(cx, |page, cx| {
            page.go_to(Step::Review, cx);
            page.finish(cx);
        })
    });

    assert!(!completed.get(), "a failed write must stay in the wizard");
    assert!(
        cx.update(|_, cx| page.read(cx).error().is_some()),
        "the wizard must say what went wrong"
    );
}
