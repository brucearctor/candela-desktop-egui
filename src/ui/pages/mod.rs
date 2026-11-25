//! One module per sidebar destination, plus the controls pages share.

pub mod catalog;
pub mod dashboard;
pub mod diagnostics;
pub mod models;
pub mod onboarding;
pub mod search;
pub mod settings;
pub mod today;
pub mod traces;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::DropdownButton;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::h_flex;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::store::DashboardStore;

/// The model filter shared by Today and Dashboard.
///
/// Selecting a model narrows the summary without refetching, so the cards and
/// the rows below them can never disagree about what was fetched.
pub fn model_filter(store: &Entity<DashboardStore>, cx: &App) -> AnyElement {
    let models = store.read(cx).model_names();
    if models.is_empty() {
        return div().into_any_element();
    }

    let selected = store.read(cx).selected_model().map(str::to_owned);
    let label = selected.clone().unwrap_or_else(|| "All models".to_owned());

    let menu_store = store.clone();
    let menu_models = models.clone();
    let current = selected.clone();

    DropdownButton::new("model-filter")
        .button(
            Button::new("model-filter-trigger")
                .small()
                .outline()
                .label(label),
        )
        .dropdown_menu(
            move |menu: PopupMenu, _window, _cx: &mut Context<PopupMenu>| {
                let all_store = menu_store.clone();
                let menu = menu.item(PopupMenuItem::new("All models").on_click(move |_, _, cx| {
                    all_store.update(cx, |store, cx| store.set_model(None, cx));
                }));

                menu_models.iter().fold(menu, |menu, model| {
                    let model = model.clone();
                    let store = menu_store.clone();
                    let is_current = current.as_deref() == Some(model.as_str());

                    menu.item(
                        PopupMenuItem::new(model.clone())
                            .checked(is_current)
                            .on_click(move |_, _, cx| {
                                let model = model.clone();
                                store.update(cx, |store, cx| store.set_model(Some(model), cx));
                            }),
                    )
                })
            },
        )
        .into_any_element()
}

/// The four range buttons, in sidebar-independent order.
pub fn range_buttons(
    store: &Entity<DashboardStore>,
    selected: crate::domain::usage::TimeRange,
    id_prefix: &'static str,
) -> AnyElement {
    let mut row = h_flex().items_center().gap_2();

    for range in crate::domain::usage::TimeRange::ALL {
        let store = store.clone();
        let active = range == selected;

        row = row.child(
            Button::new((id_prefix, range as usize))
                .label(range.label())
                .small()
                .when(active, |button| button.primary())
                .when(!active, |button| button.ghost())
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.set_range(range, cx));
                }),
        );
    }

    row.into_any_element()
}
