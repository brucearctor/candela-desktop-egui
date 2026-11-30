//! Catalog: browse the model catalog, and change it when the backend allows.
//!
//! The catalog is served by the team backend. In solo mode the RPC answers
//! Unimplemented, and the page says the catalog needs a team backend rather than
//! drawing an empty table that reads as "there are no models".

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::catalog::CatalogEntry;
use crate::domain::format;
use crate::ui::catalog_store::{CatalogPhase, CatalogStore};
use crate::ui::virtual_rows::RowsList;
use crate::ui::widgets;

pub struct CatalogPage {
    store: Entity<CatalogStore>,
    search: Entity<InputState>,
    query: String,
    provider: Option<String>,
    rows_list: RowsList,
    focus: FocusHandle,
}

impl CatalogPage {
    pub fn new(store: Entity<CatalogStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models…"));

        cx.subscribe_in(
            &search,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = this.search.read(cx).value().to_string();
                    cx.notify();
                }
            },
        )
        .detach();

        Self {
            store,
            search,
            query: String::new(),
            provider: None,
            rows_list: RowsList::new(px(60.)),
            focus: cx.focus_handle(),
        }
    }

    pub fn visible_rows(&self, cx: &App) -> Vec<CatalogEntry> {
        self.store
            .read(cx)
            .catalog()
            .map(|catalog| {
                catalog
                    .filtered(&self.query, self.provider.as_deref())
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        cx.notify();
    }

    pub fn set_provider(&mut self, provider: Option<String>, cx: &mut Context<Self>) {
        self.provider = provider;
        cx.notify();
    }
}

impl Render for CatalogPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.store.read(cx).phase().clone();
        let rows = self.visible_rows(cx);

        let (subtitle, source, admin) = match &phase {
            CatalogPhase::Ready(catalog) => (
                format!(
                    "{} models · {} enabled",
                    catalog.entries.len(),
                    catalog.enabled_count()
                ),
                catalog.source.clone(),
                catalog.admin_editable,
            ),
            _ => ("Model catalog".to_owned(), String::new(), false),
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Catalog",
                Some(subtitle),
                Some(source_badge(&source, admin, cx)),
                self.controls(&phase, admin, cx),
                cx,
            ))
            .child(match &phase {
                CatalogPhase::Empty | CatalogPhase::Loading => v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(Spinner::new().large())
                    .into_any_element(),
                CatalogPhase::Unavailable => widgets::empty_state(
                    "The catalog needs a team backend",
                    "In solo mode the local proxy has no catalog to serve. Start a team backend to browse and edit models.",
                    cx,
                ),
                CatalogPhase::Failed(error) => widgets::failure_state(
                    &crate::domain::dashboard::TelemetryError::Unreachable(error.clone()),
                    cx,
                ),
                CatalogPhase::Ready(catalog) if catalog.is_empty() => widgets::empty_state(
                    "The catalog is empty",
                    "The backend reported no models. Check its configuration.",
                    cx,
                ),
                CatalogPhase::Ready(_) if rows.is_empty() => widgets::empty_state(
                    "No models match your search",
                    "Clear the search or pick another provider.",
                    cx,
                ),
                CatalogPhase::Ready(_) => {
                    // Only the visible slice is built and painted; GPUI does not
                    // cull children a clipped scroll container holds.
                    self.rows_list.sync(rows.len(), None, |_| None);
                    let list_rows = rows.clone();
                    let entity = cx.entity();
                    v_flex()
                        .flex_1()
                        .w_full()
                        .min_h_0()
                        .child(self.header_row(cx))
                        .child(
                            div().flex_1().min_h_0().child(
                                list(self.rows_list.state(), move |index, _window, cx| {
                                    entity.update(cx, |this, cx| {
                                        this.row(&list_rows[index], admin, cx)
                                    })
                                })
                                .h_full(),
                            ),
                        )
                        .into_any_element()
                }
            })
    }
}

impl CatalogPage {
    fn controls(&self, phase: &CatalogPhase, admin: bool, cx: &mut Context<Self>) -> AnyElement {
        let providers = self
            .store
            .read(cx)
            .catalog()
            .map(|catalog| catalog.providers())
            .unwrap_or_default();

        let entity = cx.entity();
        let selected = self.provider.clone();
        let menu = move |menu: PopupMenu, _window: &mut Window, _cx: &mut Context<PopupMenu>| {
            let all = entity.clone();
            let menu = menu.item(PopupMenuItem::new("All providers").on_click(
                move |_, _, cx: &mut App| {
                    all.update(cx, |this, cx| this.set_provider(None, cx));
                },
            ));

            providers.iter().fold(menu, |menu, provider| {
                let provider = provider.clone();
                let entity = entity.clone();
                let is_current = selected.as_deref() == Some(provider.as_str());

                menu.item(
                    PopupMenuItem::new(provider.clone())
                        .checked(is_current)
                        .on_click(move |_, _, cx: &mut App| {
                            let provider = provider.clone();
                            entity.update(cx, |this, cx| this.set_provider(Some(provider), cx));
                        }),
                )
            })
        };

        let mut row = h_flex().items_center().gap_2();

        if !matches!(phase, CatalogPhase::Unavailable) {
            row = row
                .child(
                    div()
                        .w(px(240.))
                        .flex_shrink_0()
                        .child(Input::new(&self.search).small().cleanable(true)),
                )
                .child(
                    gpui_kit::component::button::DropdownButton::new("catalog-provider-filter")
                        .button(
                            Button::new("catalog-provider-trigger")
                                .small()
                                .outline()
                                .label(
                                    self.provider
                                        .clone()
                                        .unwrap_or_else(|| "All providers".to_owned()),
                                ),
                        )
                        .dropdown_menu(menu),
                );
        }

        if !admin {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("read-only"),
            );
        }

        row.child({
            let store = self.store.clone();
            let loading = self.store.read(cx).is_fetching();
            Button::new("catalog-refresh")
                .label(if loading { "Refreshing…" } else { "Refresh" })
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.fetch(cx));
                })
        })
        .into_any_element()
    }

    fn header_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = |label: &'static str, flex: f32| {
            h_flex()
                .flex_grow(flex)
                .flex_basis(px(0.))
                .items_center()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(label),
                )
                .into_any_element()
        };

        h_flex()
            .w_full()
            .items_center()
            .gap_3()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(crate::ui::theme::surface(cx))
            .child(header("Model", 4.0))
            .child(header("Provider", 2.0))
            .child(header("Category", 2.0))
            .child(header("Input /1M", 1.5))
            .child(header("Output /1M", 1.5))
            .child(header("Context", 1.5))
            .child(
                h_flex().w(px(96.)).flex_shrink_0().justify_end().child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Enabled"),
                ),
            )
    }

    fn row(&self, entry: &CatalogEntry, admin: bool, cx: &mut Context<Self>) -> AnyElement {
        let cell = |flex: f32| {
            h_flex()
                .flex_grow(flex)
                .flex_basis(px(0.))
                .min_w_0()
                .items_center()
        };

        let store = self.store.clone();
        let provider = entry.provider.clone();
        let model_id = entry.model_id.clone();
        let enabled = entry.enabled;

        h_flex()
            .id(ElementId::Name(
                format!("catalog-{provider}-{model_id}").into(),
            ))
            .w_full()
            .items_center()
            .gap_3()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .hover(|this| this.bg(cx.theme().table_hover))
            .child(
                cell(4.0).gap_2().child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_sm()
                                .text_ellipsis()
                                .child(entry.title().to_owned()),
                        )
                        .when(
                            entry.display_name != entry.model_id && !entry.display_name.is_empty(),
                            |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .font_family("monospace")
                                        .text_color(cx.theme().muted_foreground)
                                        .text_ellipsis()
                                        .child(entry.model_id.clone()),
                                )
                            },
                        ),
                ),
            )
            .child(
                cell(2.0).child(
                    div()
                        .text_xs()
                        .text_ellipsis()
                        .child(entry.provider.clone()),
                ),
            )
            .child(
                cell(2.0).child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if entry.category.is_empty() {
                            "—".to_owned()
                        } else {
                            entry.category.clone()
                        }),
                ),
            )
            .child(
                cell(1.5).child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .child(format::usd(entry.input_per_million)),
                ),
            )
            .child(
                cell(1.5).child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .child(format::usd(entry.output_per_million)),
                ),
            )
            .child(
                cell(1.5).child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .text_color(cx.theme().muted_foreground)
                        .child(if entry.context_window > 0 {
                            format::tokens(entry.context_window as u64)
                        } else {
                            "—".to_owned()
                        }),
                ),
            )
            .child(
                h_flex()
                    .w(px(96.))
                    .flex_shrink_0()
                    .justify_end()
                    .gap_2()
                    .child(
                        Switch::new(ElementId::Name(
                            format!("catalog-switch-{provider}-{model_id}").into(),
                        ))
                        .checked(enabled)
                        .when(admin, |switch| {
                            let store = store.clone();
                            let provider = provider.clone();
                            let model_id = model_id.clone();
                            switch.on_click(move |_, _, cx| {
                                let store = store.clone();
                                let provider = provider.clone();
                                let model_id = model_id.clone();
                                store.update(cx, |store, cx| {
                                    store.set_enabled(provider, model_id, !enabled, cx);
                                });
                            })
                        }),
                    ),
            )
            .into_any_element()
    }
}

fn source_badge(source: &str, admin: bool, cx: &App) -> AnyElement {
    if source.is_empty() {
        return div().into_any_element();
    }

    let color = if admin {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };

    div()
        .px_2()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .border_1()
        .border_color(color.opacity(0.3))
        .text_xs()
        .text_color(color)
        .child(source.to_owned())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use crate::domain::catalog::Catalog;

    #[test]
    fn a_seeded_catalog_filters_through_the_page_rules() {
        let catalog = Catalog {
            entries: vec![
                crate::domain::catalog::CatalogEntry {
                    model_id: "claude-opus-4".to_owned(),
                    provider: "anthropic".to_owned(),
                    enabled: true,
                    ..Default::default()
                },
                crate::domain::catalog::CatalogEntry {
                    model_id: "gemini-2.5-pro".to_owned(),
                    provider: "google".to_owned(),
                    enabled: true,
                    ..Default::default()
                },
            ],
            admin_editable: false,
            ..Catalog::default()
        };

        assert_eq!(catalog.filtered("claude", None).len(), 1);
        assert_eq!(catalog.filtered("", Some("google")).len(), 1);
    }
}
