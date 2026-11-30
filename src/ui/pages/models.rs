//! Models: two tabs over the same catalog.
//!
//! Catalog answers "what exists and what does it list at". Usage answers "what
//! did I actually spend, and did the prompt cache work". Both read state that is
//! already fetched, so switching tabs never issues a request.

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::catalog::CatalogEntry;
use crate::domain::format;
use crate::domain::model_usage::{CacheTier, ModelUsage, from_spans};
use crate::ui::catalog_store::{CatalogPhase, CatalogStore};
use crate::ui::store::DashboardStore;
use crate::ui::virtual_rows::RowsList;
use crate::ui::widgets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelsTab {
    Catalog,
    Usage,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogSort {
    Name,
    Provider,
    InputPrice,
    OutputPrice,
    Category,
}

struct UsageCache {
    snapshot: usize,
    rows: std::sync::Arc<Vec<ModelUsage>>,
}

pub struct ModelsPage {
    catalog: Entity<CatalogStore>,
    dashboard: Entity<DashboardStore>,
    search: Entity<InputState>,
    tab: ModelsTab,
    query: String,
    sort: CatalogSort,
    ascending: bool,
    selected: Option<String>,
    /// Per-model totals for one snapshot. Recomputing them per render cloned the
    /// whole span page and re-aggregated it on every frame.
    usage_cache: Option<UsageCache>,
    catalog_list: RowsList,
    usage_list: RowsList,
    focus: FocusHandle,
}

impl ModelsPage {
    pub fn new(
        catalog: Entity<CatalogStore>,
        dashboard: Entity<DashboardStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
            catalog,
            dashboard,
            search,
            tab: ModelsTab::Catalog,
            query: String::new(),
            sort: CatalogSort::Name,
            ascending: true,
            selected: None,
            usage_cache: None,
            catalog_list: RowsList::new(px(72.)),
            usage_list: RowsList::new(px(56.)),
            focus: cx.focus_handle(),
        }
    }

    pub fn tab(&self) -> ModelsTab {
        self.tab
    }

    pub fn set_tab(&mut self, tab: ModelsTab, cx: &mut Context<Self>) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        cx.notify();
    }

    pub fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        self.query = query;
        cx.notify();
    }

    pub fn set_sort(&mut self, sort: CatalogSort, cx: &mut Context<Self>) {
        if self.sort == sort {
            self.ascending = !self.ascending;
        } else {
            self.sort = sort;
            self.ascending = true;
        }
        cx.notify();
    }

    pub fn select(&mut self, model_id: Option<String>, cx: &mut Context<Self>) {
        self.selected = model_id;
        cx.notify();
    }

    pub fn catalog_rows(&self, cx: &App) -> Vec<CatalogEntry> {
        let Some(catalog) = self.catalog.read(cx).catalog() else {
            return Vec::new();
        };

        let mut rows: Vec<CatalogEntry> = catalog
            .entries
            .iter()
            .filter(|entry| entry.matches(&self.query))
            .cloned()
            .collect();

        rows.sort_by(|a, b| {
            let order = match self.sort {
                CatalogSort::Name => a.title().to_lowercase().cmp(&b.title().to_lowercase()),
                CatalogSort::Provider => a.provider.cmp(&b.provider),
                CatalogSort::InputPrice => a.input_per_million.total_cmp(&b.input_per_million),
                CatalogSort::OutputPrice => a.output_per_million.total_cmp(&b.output_per_million),
                CatalogSort::Category => a.category.cmp(&b.category),
            };
            // Ties fall back to the name so the table cannot reshuffle itself.
            let order = order.then_with(|| a.title().to_lowercase().cmp(&b.title().to_lowercase()));
            if self.ascending {
                order
            } else {
                order.reverse()
            }
        });

        rows
    }

    pub fn usage_rows(&mut self, cx: &App) -> std::sync::Arc<Vec<ModelUsage>> {
        let Some(snapshot) = self.dashboard.read(cx).dashboard().snapshot() else {
            return std::sync::Arc::new(Vec::new());
        };
        let key = std::sync::Arc::as_ptr(&snapshot.data) as usize;

        if let Some(cache) = &self.usage_cache
            && cache.snapshot == key
        {
            return cache.rows.clone();
        }

        let rows = std::sync::Arc::new(from_spans(&snapshot.data.spans));
        self.usage_cache = Some(UsageCache {
            snapshot: key,
            rows: rows.clone(),
        });
        rows
    }
}

impl Render for ModelsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let phase = self.catalog.read(cx).phase().clone();
        let subtitle = match &phase {
            CatalogPhase::Ready(catalog) => {
                format!("{} models in the catalog", catalog.entries.len())
            }
            CatalogPhase::Unavailable => "catalog needs a team backend".to_owned(),
            CatalogPhase::Failed(error) => error.clone(),
            _ => "loading…".to_owned(),
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Models",
                Some(subtitle),
                None,
                self.tabs(cx),
                cx,
            ))
            .child(v_flex().flex_1().w_full().min_h_0().child(match self.tab {
                ModelsTab::Catalog => self.catalog_tab(&phase, cx),
                ModelsTab::Usage => self.usage_tab(cx),
            }))
    }
}

impl ModelsPage {
    fn tabs(&self, cx: &mut Context<Self>) -> AnyElement {
        let tab_button = |id: &'static str, tab: ModelsTab, label: &'static str| {
            let active = self.tab == tab;
            Button::new(id)
                .label(label)
                .small()
                .when(active, |button| button.primary())
                .when(!active, |button| button.ghost())
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
        };

        h_flex()
            .items_center()
            .gap_2()
            .child(tab_button(
                "models-tab-catalog",
                ModelsTab::Catalog,
                "Catalog",
            ))
            .child(tab_button("models-tab-usage", ModelsTab::Usage, "Usage"))
            .into_any_element()
    }

    fn catalog_tab(&mut self, phase: &CatalogPhase, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.catalog_rows(cx);

        if matches!(phase, CatalogPhase::Unavailable) {
            return widgets::empty_state(
                "The catalog needs a team backend",
                "In solo mode the local proxy has no catalog to serve. Start a team backend to browse models.",
                cx,
            );
        }

        if matches!(phase, CatalogPhase::Empty | CatalogPhase::Loading) {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .child(Spinner::new().large())
                .into_any_element();
        }

        let selected = self
            .selected
            .clone()
            .and_then(|id| rows.iter().find(|entry| entry.model_id == id).cloned());

        v_flex()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .px_6()
                    .py_2()
                    .child(
                        div()
                            .w(px(260.))
                            .flex_shrink_0()
                            .child(Input::new(&self.search).small().cleanable(true)),
                    ),
            )
            .child(self.catalog_header(cx))
            .child({
                // The catalog can hold hundreds of entries; build only the slice
                // on screen instead of every row on every scroll frame.
                self.catalog_list.sync(rows.len(), None, |_| None);
                let list_rows = rows;
                let entity = cx.entity();
                div().flex_1().min_h_0().child(
                    list(self.catalog_list.state(), move |index, _window, cx| {
                        entity.update(cx, |this, cx| this.catalog_row(&list_rows[index], cx))
                    })
                    .h_full(),
                )
            })
            .when_some(selected, |this, entry| this.child(self.detail(&entry, cx)))
            .into_any_element()
    }

    fn catalog_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let header = |label: &'static str, flex: f32, sort: Option<CatalogSort>| {
            let mut cell = h_flex().flex_grow(flex).flex_basis(px(0.)).items_center();
            match sort {
                Some(sort) => {
                    let active = self.sort == sort;
                    let arrow = if !active {
                        ""
                    } else if self.ascending {
                        " ↑"
                    } else {
                        " ↓"
                    };
                    cell = cell.child(
                        div()
                            .id(("models-sort", sort as usize))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(if active {
                                cx.theme().foreground
                            } else {
                                cx.theme().muted_foreground
                            })
                            .on_click(cx.listener(move |this, _, _, cx| this.set_sort(sort, cx)))
                            .child(format!("{label}{arrow}")),
                    );
                }
                None => {
                    cell = cell.child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(label),
                    );
                }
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
            .bg(crate::ui::theme::surface(cx))
            .child(header("Model", 4.0, Some(CatalogSort::Name)))
            .child(header("Provider", 2.0, Some(CatalogSort::Provider)))
            .child(header("In $/M", 1.5, Some(CatalogSort::InputPrice)))
            .child(header("Out $/M", 1.5, Some(CatalogSort::OutputPrice)))
            .child(header("Category", 2.0, Some(CatalogSort::Category)))
    }

    fn catalog_row(&self, entry: &CatalogEntry, cx: &mut Context<Self>) -> AnyElement {
        let cell = |flex: f32| {
            h_flex()
                .flex_grow(flex)
                .flex_basis(px(0.))
                .min_w_0()
                .items_center()
        };

        let is_selected = self.selected.as_deref() == Some(entry.model_id.as_str());
        let model_id = entry.model_id.clone();

        h_flex()
            .id(ElementId::Name(
                format!("model-{}-{}", entry.provider, entry.model_id).into(),
            ))
            .w_full()
            .items_center()
            .gap_3()
            .px_6()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(is_selected, |this| this.bg(cx.theme().list_active))
            .hover(|this| this.bg(cx.theme().table_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = if this.selected.as_deref() == Some(model_id.as_str()) {
                    None
                } else {
                    Some(model_id.clone())
                };
                this.select(next, cx);
            }))
            .child(
                cell(4.0)
                    .child(
                        div()
                            .text_sm()
                            .text_ellipsis()
                            .child(entry.title().to_owned()),
                    )
                    .when(!entry.enabled, |this| {
                        this.child(
                            div()
                                .ml_2()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("disabled"),
                        )
                    }),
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
            .into_any_element()
    }

    fn detail(&mut self, entry: &CatalogEntry, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.usage_rows(cx);
        let usage = rows.iter().find(|row| row.model == entry.model_id).cloned();

        let mut facts: Vec<(&'static str, String)> = vec![
            ("Model", entry.model_id.clone()),
            ("Provider", entry.provider.clone()),
            (
                "Context",
                if entry.context_window > 0 {
                    format::tokens(entry.context_window as u64)
                } else {
                    "unknown".to_owned()
                },
            ),
            (
                "List price",
                format!(
                    "{} in / {} out per 1M",
                    format::usd(entry.input_per_million),
                    format::usd(entry.output_per_million)
                ),
            ),
        ];

        if let Some(usage) = &usage {
            facts.extend([
                ("Calls", usage.calls.to_string()),
                ("Input", format::tokens(usage.input_tokens)),
                ("Output", format::tokens(usage.output_tokens)),
                ("Cost", format::usd(usage.cost_usd)),
                ("Avg / call", format::usd(usage.avg_cost_per_call())),
                ("Avg latency", format::latency(usage.avg_latency_ms())),
                ("Cache reads", format::tokens(usage.cache_read_tokens)),
                ("Cache writes", format::tokens(usage.cache_creation_tokens)),
            ]);
        } else {
            facts.push(("Usage", "no calls in this range".to_owned()));
        }

        v_flex()
            .w_full()
            .gap_2()
            .px_12()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(entry.title().to_owned()),
                    )
                    .when_some(
                        usage.as_ref().and_then(ModelUsage::cache_efficiency),
                        |this, efficiency| {
                            this.child(cache_badge(efficiency.tier, efficiency.rate, cx))
                        },
                    ),
            )
            .child(h_flex().w_full().flex_wrap().gap_x_6().gap_y_1().children(
                facts.into_iter().map(|(label, value)| {
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(label),
                        )
                        .child(div().text_xs().font_family("monospace").child(value))
                        .into_any_element()
                }),
            ))
            .into_any_element()
    }

    fn usage_tab(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self.usage_rows(cx);

        if rows.is_empty() {
            return widgets::empty_state(
                "No calls in this range yet",
                "Usage appears once LLM calls flow through the proxy.",
                cx,
            );
        }

        v_flex()
            .flex_1()
            .w_full()
            .min_h_0()
            .child(self.usage_header(cx))
            .child({
                self.usage_list.sync(rows.len(), None, |_| None);
                let list_rows = rows;
                let entity = cx.entity();
                div().flex_1().min_h_0().child(
                    list(self.usage_list.state(), move |index, _window, cx| {
                        let row = &list_rows[index];
                        entity.update(cx, |_, cx| usage_row(row, cx))
                    })
                    .h_full(),
                )
            })
            .into_any_element()
    }

    fn usage_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(header("Calls", 1.0))
            .child(header("In / Out", 2.0))
            .child(header("Cost", 1.5))
            .child(header("Avg / call", 1.5))
            .child(header("Out ratio", 1.5))
            .child(header("Cache", 2.0))
    }
}

fn usage_row(row: &ModelUsage, cx: &App) -> AnyElement {
    let cell = |flex: f32| {
        h_flex()
            .flex_grow(flex)
            .flex_basis(px(0.))
            .min_w_0()
            .items_center()
    };

    h_flex()
        .w_full()
        .items_center()
        .gap_3()
        .px_6()
        .py_2()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            cell(4.0).child(
                v_flex()
                    .min_w_0()
                    .child(div().text_sm().text_ellipsis().child(row.model.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(row.provider.clone()),
                    ),
            ),
        )
        .child(
            cell(1.0).child(
                div()
                    .text_xs()
                    .font_family("monospace")
                    .child(row.calls.to_string()),
            ),
        )
        .child(
            cell(2.0).child(div().text_xs().font_family("monospace").child(format!(
                "{} / {}",
                format::tokens(row.input_tokens),
                format::tokens(row.output_tokens)
            ))),
        )
        .child(
            cell(1.5).child(
                div()
                    .text_xs()
                    .font_family("monospace")
                    .child(format::usd(row.cost_usd)),
            ),
        )
        .child(
            cell(1.5).child(
                div()
                    .text_xs()
                    .font_family("monospace")
                    .child(format::usd(row.avg_cost_per_call())),
            ),
        )
        .child(
            cell(1.5).child(
                div().text_xs().font_family("monospace").child(
                    row.output_ratio()
                        .map(format::percent)
                        .unwrap_or_else(|| "—".to_owned()),
                ),
            ),
        )
        .child(
            cell(2.0).child(match row.cache_efficiency() {
                Some(efficiency) => cache_badge(efficiency.tier, efficiency.rate, cx),
                None => div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("—")
                    .into_any_element(),
            }),
        )
        .into_any_element()
}

fn cache_badge(tier: CacheTier, rate: f64, cx: &App) -> AnyElement {
    let color = match tier {
        CacheTier::Excellent => cx.theme().success,
        CacheTier::Good => cx.theme().info,
        CacheTier::Low => cx.theme().warning,
    };

    h_flex()
        .gap_2()
        .child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(color.opacity(0.12))
                .text_xs()
                .text_color(color)
                .child(tier.label()),
        )
        .child(
            div()
                .text_xs()
                .font_family("monospace")
                .text_color(color)
                .child(format::percent(rate)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use super::CatalogSort;

    #[test]
    fn sort_columns_are_distinct_so_a_tie_break_never_collides() {
        let columns = [
            CatalogSort::Name,
            CatalogSort::Provider,
            CatalogSort::InputPrice,
            CatalogSort::OutputPrice,
            CatalogSort::Category,
        ];

        for (index, column) in columns.iter().enumerate() {
            assert!(
                !columns[..index].contains(column),
                "{column:?} appears twice"
            );
        }
    }
}
