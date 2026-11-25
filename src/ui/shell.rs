//! The application shell: navigation, and the slot each page renders into.
//!
//! Pages are not spawned on demand. A page that owns state (the dashboard, the
//! traces table) is created once and kept alive, so flipping tabs does not throw
//! away a fetch or a filter, which is how the Flutter app behaved with its
//! keep-alive providers.

use gpui_kit::assets::IconName;
use gpui_kit::component::ThemeMode;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu, SidebarMenuItem};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::*;

use crate::ui::catalog_store::CatalogStore;
use crate::ui::pages::{
    catalog, dashboard, diagnostics, models, onboarding, search, settings, today, traces,
};
use crate::ui::process_store::ProcessStore;
use crate::ui::store::DashboardStore;
use crate::ui::theme;

gpui_kit::actions!(
    candela,
    [
        GoToday,
        GoDiagnostics,
        GoDashboard,
        GoTraces,
        GoSearch,
        GoModels,
        GoCatalog,
        GoSettings
    ]
);

/// Binds the page shortcuts. Ctrl+1 through Ctrl+8, in sidebar order, so the
/// keyboard and the pointer agree on what "the fourth page" means.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-1", GoToday, None),
        KeyBinding::new("ctrl-2", GoDiagnostics, None),
        KeyBinding::new("ctrl-3", GoDashboard, None),
        KeyBinding::new("ctrl-4", GoTraces, None),
        KeyBinding::new("ctrl-5", GoSearch, None),
        KeyBinding::new("ctrl-6", GoModels, None),
        KeyBinding::new("ctrl-7", GoCatalog, None),
        KeyBinding::new("ctrl-8", GoSettings, None),
    ]);
}

/// The navigation destinations, in the order the sidebar shows them.
///
/// Order matches the Flutter app: the state of the proxy comes before the
/// dashboard because a reader who just installed the app needs to know whether
/// anything is running at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Today,
    Diagnostics,
    Dashboard,
    Traces,
    Search,
    Models,
    Catalog,
    Settings,
}

impl Page {
    pub const ALL: [Self; 8] = [
        Self::Today,
        Self::Diagnostics,
        Self::Dashboard,
        Self::Traces,
        Self::Search,
        Self::Models,
        Self::Catalog,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Diagnostics => "Diagnostics",
            Self::Dashboard => "Dashboard",
            Self::Traces => "Traces",
            Self::Search => "Search",
            Self::Models => "Models",
            Self::Catalog => "Catalog",
            Self::Settings => "Settings",
        }
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Today => IconName::Sun,
            Self::Diagnostics => IconName::Stethoscope,
            Self::Dashboard => IconName::ChartLine,
            Self::Traces => IconName::Route,
            Self::Search => IconName::Search,
            Self::Models => IconName::Boxes,
            Self::Catalog => IconName::Library,
            Self::Settings => IconName::Settings,
        }
    }

    /// What the page is for, shown until its port lands.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Today => "Spend, budget and grants for today, with the model breakdown.",
            Self::Diagnostics => "Auth, config, provider connectivity and runtime health checks.",
            Self::Dashboard => "Usage over time with range and scope controls.",
            Self::Traces => "Searchable span list with prompt and completion detail.",
            Self::Search => "Full-text span search through the embedded dashboard.",
            Self::Models => "Per-model cost, latency and cache efficiency.",
            Self::Catalog => "Browse, enable and delete catalog entries.",
            Self::Settings => "Config editor, mode switcher, caching, theme.",
        }
    }
}

pub struct Shell {
    page: Page,
    store: Entity<DashboardStore>,
    pages: Pages,
    /// Kept alive so the icon stays exported for the life of the app.
    tray: Option<ksni::blocking::Handle<crate::services::tray::CandelaTray>>,
    /// Set when no config file exists: the wizard runs instead of the app.
    needs_onboarding: bool,
    onboarding_page: Entity<onboarding::OnboardingPage>,
    collapsed: bool,
    /// The shell holds focus so page shortcuts still fire after a click on
    /// empty chrome. Without a focused element GPUI has nowhere to dispatch a
    /// key event from, and every binding silently stops working.
    focus: FocusHandle,
    focused_once: bool,
}

impl Shell {
    /// The page named by `--page <name>`, when one was given.
    ///
    /// Screenshots and manual checks need to land on a specific page without a
    /// human clicking; the shortcut path cannot be driven from a script that has
    /// no pointer.
    fn page_from_args() -> Option<Page> {
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            let value = match arg.strip_prefix("--page=") {
                Some(value) => value.to_owned(),
                None if arg == "--page" => args.next()?,
                None => continue,
            };

            let wanted = value.to_lowercase();
            return Page::ALL
                .into_iter()
                .find(|page| page.label().to_lowercase() == wanted);
        }

        None
    }

    /// The application shell: reads config, points at the local proxy, and
    /// starts polling.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = cx.new(DashboardStore::new);
        store.update(cx, |store, cx| store.start(cx));
        Self::with_store(window, store, cx)
    }

    /// A shell around an existing store. Tests use this so a window can be
    /// rendered without a proxy, a poll timer, or a real config on disk.
    pub fn with_store(
        window: &mut Window,
        store: Entity<DashboardStore>,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::apply(ThemeMode::Dark, cx);

        let traces_store = store.clone();
        let traces = cx.new(|cx| traces::TracesPage::new(traces_store, window, cx));

        let port = store.read(cx).port();
        let catalog_store = cx.new(|cx| {
            let mut store = CatalogStore::new(port);
            store.start(cx);
            store
        });
        let models_store = catalog_store.clone();
        let catalog = cx.new(|cx| catalog::CatalogPage::new(catalog_store, window, cx));

        let models_dashboard = store.clone();
        let models =
            cx.new(|cx| models::ModelsPage::new(models_store, models_dashboard, window, cx));

        let settings_store = store.clone();
        let settings_page = cx.new(|cx| settings::SettingsPage::new(settings_store, window, cx));

        let diagnostics_page = cx.new(diagnostics::DiagnosticsPage::new);

        let search_store = store.clone();
        let search_page = cx.new(|cx| search::SearchPage::new(search_store, window, cx));

        let needs_onboarding = !store.read(cx).config().exists();
        let shell = cx.entity().downgrade();
        let onboarding_store = store.clone();
        let onboarding_page = cx.new(|cx| {
            onboarding::OnboardingPage::new(
                onboarding_store,
                std::rc::Rc::new(move |cx: &mut App| {
                    let _ = shell.update(cx, |shell, cx| shell.finish_onboarding(cx));
                }),
                window,
                cx,
            )
        });

        let config = store.read(cx).config().config.clone();
        let providers: Vec<String> = config.providers.iter().map(|p| p.name.clone()).collect();
        let processes =
            cx.new(|_| ProcessStore::new(providers, config.port, config.lm_studio_port));
        processes.update(cx, |store, cx| {
            store.detect(cx);
            store.start_polling(cx);
        });

        Self {
            page: Self::page_from_args().unwrap_or(Page::Today),
            store,
            needs_onboarding,
            onboarding_page,
            tray: None,
            pages: Pages {
                processes,
                traces,
                catalog,
                models,
                search: search_page,
                settings: settings_page,
                diagnostics: diagnostics_page,
            },
            collapsed: false,
            focus: cx.focus_handle(),
            focused_once: false,
        }
    }

    /// Connects the tray icon to the app: left click or "Show" raises the window,
    /// "Quit" exits.
    ///
    /// The channel is polled rather than awaited on a blocking thread, so a quit
    /// during a poll still lands before the next frame.
    pub fn attach_tray(
        &mut self,
        tray: crate::services::tray::RunningTray,
        cx: &mut Context<Self>,
    ) {
        use crate::services::tray::TrayCommand;

        let crate::services::tray::RunningTray { handle, commands } = tray;
        self.tray = Some(handle);

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;

                while let Ok(command) = commands.try_recv() {
                    let alive = this
                        .update(cx, |_, cx| {
                            // One line per command: a tray that does nothing is
                            // otherwise indistinguishable from a tray that never
                            // received the click.
                            eprintln!("candela: tray {command:?}");
                            match command {
                                TrayCommand::Show => cx.activate(true),
                                TrayCommand::Quit => cx.quit(),
                            }
                        })
                        .is_ok();

                    if !alive {
                        return;
                    }
                }

                if this.update(cx, |_, _| ()).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// True while the first-run wizard owns the window.
    pub fn needs_onboarding(&self) -> bool {
        self.needs_onboarding
    }

    pub fn onboarding(&self) -> &Entity<onboarding::OnboardingPage> {
        &self.onboarding_page
    }

    /// Called by the wizard once the config is on disk: re-read it, rebuild the
    /// process rows it just configured, and hand the window back to the app.
    pub fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        self.needs_onboarding = false;
        self.store.update(cx, |store, cx| store.reload_config(cx));

        let config = self.store.read(cx).config().config.clone();
        let providers: Vec<String> = config.providers.iter().map(|p| p.name.clone()).collect();
        let processes =
            cx.new(|_| ProcessStore::new(providers, config.port, config.lm_studio_port));
        processes.update(cx, |store, cx| {
            store.detect(cx);
            store.start_polling(cx);
        });
        self.pages.processes = processes;

        cx.notify();
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn navigate_to(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.page = page;
        cx.notify();
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.page;

        Sidebar::new("candela-sidebar")
            .w(px(216.))
            .collapsible(false)
            .collapsed(self.collapsed)
            .child(
                SidebarMenu::new().children(Page::ALL.into_iter().map(|page| {
                    SidebarMenuItem::new(page.label())
                        .icon(page.icon())
                        .active(page == active)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.navigate_to(page, cx);
                        }))
                })),
            )
            .footer(
                v_flex()
                    .w_full()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("GPUI rewrite"),
                    ),
            )
    }

    pub fn store(&self) -> &Entity<DashboardStore> {
        &self.store
    }

    /// The traces page entity, so a test can assert its state directly.
    pub fn traces_entity(&self) -> &Entity<traces::TracesPage> {
        &self.pages.traces
    }

    /// The local process table, so a test can assert what it reports.
    pub fn processes_entity(&self) -> &Entity<ProcessStore> {
        &self.pages.processes
    }

    fn page_body(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .bg(cx.theme().background)
            .child(content(self.page, &self.store, &self.pages, cx))
            .into_any_element()
    }
}

/// The selected page's body. Each port moves a match arm from the placeholder
/// to a real view.
/// The long-lived page entities. One Arc each, created once so a repaint never
/// loses a filter, a scroll position or a fetch.
pub struct Pages {
    pub processes: Entity<ProcessStore>,
    pub traces: Entity<traces::TracesPage>,
    pub catalog: Entity<catalog::CatalogPage>,
    pub models: Entity<models::ModelsPage>,
    pub search: Entity<search::SearchPage>,
    pub settings: Entity<settings::SettingsPage>,
    pub diagnostics: Entity<diagnostics::DiagnosticsPage>,
}

fn content(page: Page, store: &Entity<DashboardStore>, pages: &Pages, cx: &App) -> AnyElement {
    match page {
        Page::Today => today::render(store, &pages.processes, cx),
        Page::Dashboard => dashboard::render(store, cx),
        Page::Traces => pages.traces.clone().into_any_element(),
        Page::Catalog => pages.catalog.clone().into_any_element(),
        Page::Models => pages.models.clone().into_any_element(),
        Page::Search => pages.search.clone().into_any_element(),
        Page::Settings => pages.settings.clone().into_any_element(),
        Page::Diagnostics => pages.diagnostics.clone().into_any_element(),
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_once {
            self.focused_once = true;
            window.focus(&self.focus, cx);
        }

        if self.needs_onboarding {
            return self.onboarding_page.clone().into_any_element();
        }

        h_flex()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &GoToday, _, cx| this.navigate_to(Page::Today, cx)))
            .on_action(
                cx.listener(|this, _: &GoDiagnostics, _, cx| {
                    this.navigate_to(Page::Diagnostics, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &GoDashboard, _, cx| this.navigate_to(Page::Dashboard, cx)),
            )
            .on_action(cx.listener(|this, _: &GoTraces, _, cx| this.navigate_to(Page::Traces, cx)))
            .on_action(cx.listener(|this, _: &GoSearch, _, cx| this.navigate_to(Page::Search, cx)))
            .on_action(cx.listener(|this, _: &GoModels, _, cx| this.navigate_to(Page::Models, cx)))
            .on_action(
                cx.listener(|this, _: &GoCatalog, _, cx| this.navigate_to(Page::Catalog, cx)),
            )
            .on_action(
                cx.listener(|this, _: &GoSettings, _, cx| this.navigate_to(Page::Settings, cx)),
            )
            .child(self.sidebar(cx))
            .child(
                div()
                    .h_full()
                    .w(px(1.))
                    .flex_shrink_0()
                    .bg(cx.theme().border),
            )
            .child(self.page_body(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Only `Page`: this module globs `gpui_kit::*`, and `use super::*` would
    // re-import GPUI's `test` macro over the builtin attribute.
    use super::Page;

    #[test]
    fn every_page_has_a_label_an_icon_and_a_purpose() {
        for page in Page::ALL {
            assert!(!page.label().is_empty());
            assert!(!page.purpose().is_empty());
        }
    }

    #[test]
    fn labels_are_unique_so_the_sidebar_cannot_show_two_todays() {
        let mut labels: Vec<_> = Page::ALL.iter().map(|page| page.label()).collect();
        let count = labels.len();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), count);
    }

    #[test]
    fn diagnostics_comes_before_the_dashboard() {
        let order: Vec<_> = Page::ALL.iter().map(|page| page.label()).collect();
        let diagnostics = order.iter().position(|l| *l == "Diagnostics").unwrap();
        let dashboard = order.iter().position(|l| *l == "Dashboard").unwrap();
        assert!(diagnostics < dashboard);
    }
}
