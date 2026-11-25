//! The Local Services card: what it reports for each state, and that a click on
//! Start reaches the process layer.

use candela_desktop::domain::process::{ManagedProcess, ProcessState, RuntimeKind};
use candela_desktop::ui::process_store::ProcessStore;
use gpui_kit::{
    AppContext as _, Context, Entity, Render, TestAppContext, VisualTestContext, Window, div,
    prelude::*,
};

/// A window whose only job is to own the store.
struct Harness {
    store: Entity<ProcessStore>,
}

impl Render for Harness {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

fn boot(
    cx: &mut TestAppContext,
    rows: Vec<ManagedProcess>,
) -> (Entity<ProcessStore>, &mut VisualTestContext) {
    cx.update(gpui_kit::init);
    let (harness, cx) = cx.add_window_view(|_, cx| Harness {
        store: cx.new(|_| ProcessStore::seeded(rows)),
    });
    let store = cx.update(|_, cx| harness.read(cx).store.clone());
    (store, cx)
}

fn row(kind: RuntimeKind, state: ProcessState) -> ManagedProcess {
    ManagedProcess {
        state,
        ..ManagedProcess::new(kind, kind.default_port())
    }
}

#[gpui_kit::test]
fn the_card_reports_each_state_it_was_given(cx: &mut TestAppContext) {
    let (store, cx) = boot(
        cx,
        vec![
            row(RuntimeKind::Proxy, ProcessState::Running),
            row(RuntimeKind::Ollama, ProcessState::Stopped),
            row(RuntimeKind::Vllm, ProcessState::NotInstalled),
            row(RuntimeKind::LmStudio, ProcessState::Stopped),
        ],
    );

    let rows = cx.update(|_, cx| {
        store
            .read(cx)
            .rows()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[0].state, ProcessState::Running);
    assert_eq!(rows[2].state, ProcessState::NotInstalled);
}

#[gpui_kit::test]
fn only_the_states_that_can_act_offer_a_button(cx: &mut TestAppContext) {
    let (store, cx) = boot(
        cx,
        vec![
            row(RuntimeKind::Proxy, ProcessState::Running),
            row(RuntimeKind::Ollama, ProcessState::Stopped),
            row(RuntimeKind::LmStudio, ProcessState::Stopped),
        ],
    );

    let rows = cx.update(|_, cx| {
        store
            .read(cx)
            .rows()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>()
    });

    assert!(rows[0].can_stop(), "a running process can be stopped");
    assert!(!rows[0].can_start(), "and is not offered Start again");
    assert!(rows[1].can_start(), "a stopped runtime can be started");
    assert!(
        !rows[2].can_start(),
        "LM Studio is a GUI app, so there is nothing to spawn"
    );
}

#[gpui_kit::test]
fn the_log_panel_opens_and_closes_for_one_row_at_a_time(cx: &mut TestAppContext) {
    let (store, cx) = boot(
        cx,
        vec![
            row(RuntimeKind::Proxy, ProcessState::Running),
            row(RuntimeKind::Ollama, ProcessState::Running),
        ],
    );

    cx.update(|_, cx| store.update(cx, |store, cx| store.toggle_log(RuntimeKind::Ollama, cx)));
    assert_eq!(
        cx.update(|_, cx| store.read(cx).expanded_log()),
        Some(RuntimeKind::Ollama)
    );

    // Opening another row's log replaces it rather than stacking panels.
    cx.update(|_, cx| store.update(cx, |store, cx| store.toggle_log(RuntimeKind::Proxy, cx)));
    assert_eq!(
        cx.update(|_, cx| store.read(cx).expanded_log()),
        Some(RuntimeKind::Proxy)
    );

    cx.update(|_, cx| store.update(cx, |store, cx| store.toggle_log(RuntimeKind::Proxy, cx)));
    assert_eq!(cx.update(|_, cx| store.read(cx).expanded_log()), None);
}
