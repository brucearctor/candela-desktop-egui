//! Settings: the controls that write back to `config.yaml`.
//!
//! Every write goes through `services::config_edit`, which edits the parsed
//! syntax tree in place, so a toggle never flattens the comments a user wrote by
//! hand. After a write the config is re-read and the proxy client rebuilt, so the
//! window shows the state the file now has rather than the state it had.

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::domain::config::{CacheTtl, CachingMode};
use crate::domain::format;
use crate::domain::update::{InstallChannel, UpdateStatus};
use crate::services::autostart;
use crate::services::brew;
use crate::services::config_edit;
use crate::services::ide;
use crate::services::update;
use crate::ui::store::DashboardStore;
use crate::ui::widgets;

/// Where an IDE write goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdeTarget {
    Continue,
    Zed,
    OpenDesign(std::path::PathBuf),
}

impl IdeTarget {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Continue => "Continue",
            Self::Zed => "Zed",
            Self::OpenDesign(_) => "Open Design",
        }
    }
}

pub struct SettingsPage {
    store: Entity<DashboardStore>,
    port_input: Entity<InputState>,
    message: Option<(bool, String)>,
    /// Outcome of the last IDE write, shown under that section.
    ide_status: Option<(bool, String)>,
    /// Open Design projects found under the home directory.
    ide_projects: Vec<std::path::PathBuf>,
    ide_scanning: bool,
    /// Last outcome of the start-at-login toggle.
    login_status: Option<(bool, String)>,
    /// Last release check, if one has run.
    update_check: Option<update::Check>,
    update_running: bool,
    /// Outcome of an attempted brew upgrade.
    upgrade_status: Option<(bool, String)>,
    focus: FocusHandle,
}

impl SettingsPage {
    pub fn new(store: Entity<DashboardStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let port = store.read(cx).port().to_string();
        let port_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("8181");
            state.set_value(port, window, cx);
            state
        });

        // Clear the "saved" note as soon as the field diverges from the file.
        cx.subscribe_in(
            &port_input,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.message = None;
                    cx.notify();
                }
            },
        )
        .detach();

        Self {
            store,
            port_input,
            message: None,
            ide_status: None,
            ide_projects: Vec::new(),
            ide_scanning: false,
            login_status: None,
            update_check: None,
            update_running: false,
            upgrade_status: None,
            focus: cx.focus_handle(),
        }
    }

    /// Asks the release feed whether a newer version exists, off the UI thread.
    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if self.update_running {
            return;
        }
        self.update_running = true;
        self.update_check = Some(update::Check {
            status: UpdateStatus::Checking,
            latest: None,
            error: None,
        });
        cx.notify();

        let current = update::current_version().to_owned();

        cx.spawn(async move |this, cx| {
            let check = cx
                .background_executor()
                .spawn(async move { update::check(update::RELEASE_FEED, &current) })
                .await;

            this.update(cx, |this, cx| {
                this.update_running = false;
                this.update_check = Some(check);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Upgrades through Homebrew, when this is a Homebrew install with brew
    /// present.
    pub fn upgrade(&mut self, cx: &mut Context<Self>) {
        let paths = crate::services::paths::Paths::from_env();

        if !brew::is_installed(&paths) {
            self.upgrade_status = Some((
                false,
                "Homebrew is not installed here. Update by hand from the releases page.".to_owned(),
            ));
            cx.notify();
            return;
        }

        self.upgrade_status = Some((true, "upgrading…".to_owned()));
        cx.notify();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { brew::upgrade_cask(&paths, crate::domain::update::CASK) })
                .await;

            this.update(cx, |this, cx| {
                this.upgrade_status = Some(match outcome {
                    Ok(()) => (
                        true,
                        "upgraded. Restart Candela to run the new version.".to_owned(),
                    ),
                    Err(error) => (false, error.to_string()),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Which channel this copy came from.
    pub fn channel(&self) -> InstallChannel {
        let executable = std::env::current_exe().unwrap_or_default();
        crate::domain::update::detect_channel(
            &executable,
            brew::has_cask_receipt("candela-desktop"),
        )
    }

    /// The current autostart state, for the toggle and for tests.
    pub fn login_state(&self) -> crate::domain::autostart::AutostartState {
        autostart::state(&crate::services::paths::Paths::from_env())
    }

    /// Enables or disables starting at login.
    ///
    /// A file at our path that this app did not write is reported and left alone:
    /// the toggle must not destroy someone else's entry to look like it worked.
    pub fn set_login_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let paths = crate::services::paths::Paths::from_env();

        self.login_status = Some(if enabled {
            match autostart::enable(&paths) {
                Ok(path) => (true, format!("enabled: {}", path.display())),
                Err(error) => (false, error.to_string()),
            }
        } else {
            match autostart::disable(&paths) {
                Ok(removed) => (
                    true,
                    if removed {
                        "disabled".to_owned()
                    } else {
                        "already off".to_owned()
                    },
                ),
                Err(error) => (false, error.to_string()),
            }
        });

        cx.notify();
    }

    /// The base URL an OpenAI-compatible client should use.
    pub fn endpoint(&self, cx: &App) -> String {
        format!("{}/v1", self.store.read(cx).proxy_url())
    }

    /// Configures Continue or Zed. Blocking file work runs off the UI thread.
    pub fn write_ide(&mut self, target: IdeTarget, cx: &mut Context<Self>) {
        let endpoint = self.endpoint(cx);
        let paths = crate::services::paths::Paths::from_env();
        let label = target.label();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    match &target {
                        IdeTarget::Continue => ide::write_continue(&paths, &endpoint),
                        IdeTarget::Zed => ide::write_zed(&paths, &endpoint),
                        IdeTarget::OpenDesign(root) => ide::write_open_design(root, &endpoint),
                    }
                })
                .await;

            this.update(cx, |this, cx| {
                this.ide_status = Some(match outcome {
                    Ok(outcome) => (true, format!("{label}: {}", outcome.label())),
                    Err(error) => (false, error.to_string()),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Scans the home directory for Open Design projects, off the UI thread.
    pub fn detect_ide_projects(&mut self, cx: &mut Context<Self>) {
        if self.ide_scanning {
            return;
        }
        self.ide_scanning = true;
        cx.notify();

        let paths = crate::services::paths::Paths::from_env();

        cx.spawn(async move |this, cx| {
            let found = cx
                .background_executor()
                .spawn(async move {
                    let home = paths.home_dir().ok()?;
                    Some(ide::find_open_design_projects(&home, 3))
                })
                .await;

            this.update(cx, |this, cx| {
                this.ide_scanning = false;
                this.ide_projects = found.unwrap_or_default();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn message(&self) -> Option<(bool, String)> {
        self.message.as_ref().map(|(ok, text)| (*ok, text.clone()))
    }

    fn apply_setting(
        &mut self,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&std::path::Path) -> Result<(), crate::services::config::ConfigError>,
    ) {
        let path = self.store.read(cx).config().path.clone();

        if path.as_os_str().is_empty() {
            self.message = Some((false, "no config file to write".to_owned()));
            cx.notify();
            return;
        }

        match edit(&path) {
            Ok(()) => {
                self.message = Some((true, "saved".to_owned()));
                self.store.update(cx, |store, cx| store.reload_config(cx));
            }
            Err(error) => self.message = Some((false, error.to_string())),
        }
        cx.notify();
    }

    fn apply_port(&mut self, cx: &mut Context<Self>) {
        let raw = self.port_input.read(cx).value().to_string();
        match raw.trim().parse::<u16>() {
            Ok(port) if port > 0 => {
                self.apply_setting(cx, |path| config_edit::set_port(path, port))
            }
            _ => {
                self.message = Some((false, format!("`{raw}` is not a port")));
                cx.notify();
            }
        }
    }

    /// Read-only view of what the file holds, for tests and for the summary line.
    pub fn proxy_port(&self, cx: &App) -> u16 {
        self.store.read(cx).port()
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let loaded = self.store.read(cx).config().clone();
        let config = loaded.config.clone();
        let issues = config.validate();
        let mode = config.mode();

        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .child(widgets::page_header(
                "Settings",
                Some(format!("{} · {}", loaded.path.display(), mode.label())),
                None,
                self.status(cx),
                cx,
            ))
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .gap_4()
                    .p_6()
                    .overflow_y_scrollbar()
                    .child(self.connection_section(&config, cx))
                    .child(self.login_section(cx))
                    .child(self.update_section(cx))
                    .child(self.ide_section(cx))
                    .child(self.caching_section(&config, cx))
                    .child(self.optimizations_section(&config, cx))
                    .child(issues_section(&issues, cx))
                    .child(self.advanced_section(&loaded, cx)),
            )
    }
}

impl SettingsPage {
    fn status(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().items_center().gap_3();

        if let Some((ok, text)) = &self.message {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(if *ok {
                        cx.theme().success
                    } else {
                        cx.theme().danger
                    })
                    .child(text.clone()),
            );
        }

        row.child({
            let store = self.store.clone();
            Button::new("settings-reload")
                .label("Reload")
                .small()
                .outline()
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| store.reload_config(cx));
                })
        })
        .into_any_element()
    }

    fn connection_section(
        &self,
        config: &crate::domain::config::CandelaConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        section(
            "Connection",
            "Where the app talks to the proxy.",
            cx,
            v_flex()
                .gap_3()
                .child(field_row(
                    "Proxy port",
                    format!("currently {}", config.port),
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(120.))
                                .child(Input::new(&self.port_input).small()),
                        )
                        .child(
                            Button::new("settings-apply-port")
                                .label("Apply")
                                .small()
                                .outline()
                                .on_click(cx.listener(|this, _, _, cx| this.apply_port(cx))),
                        )
                        .into_any_element(),
                    cx,
                ))
                .child(field_row(
                    "Start the proxy on launch",
                    "Runs `candela start` when the app opens.".to_owned(),
                    Switch::new("settings-auto-start")
                        .checked(config.auto_start_proxy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            let enabled = !this.store.read(cx).config().config.auto_start_proxy;
                            this.apply_setting(cx, |path| {
                                config_edit::set_auto_start_proxy(path, enabled)
                            });
                        }))
                        .into_any_element(),
                    cx,
                ))
                .child(field_row(
                    "Local runtime port",
                    format!(
                        "LM Studio compatibility listener, currently {}",
                        config.lm_studio_port
                    ),
                    div().into_any_element(),
                    cx,
                )),
        )
    }

    /// Version and update affordance.
    fn update_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let channel = self.channel();
        let status = self
            .update_check
            .as_ref()
            .map(|check| check.status)
            .unwrap_or(UpdateStatus::Idle);

        let mut body = v_flex()
            .gap_2()
            .child(kv("Version", update::current_version().to_owned(), cx))
            .child(kv("Installed via", channel.label().to_owned(), cx))
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .text_color(match status {
                                UpdateStatus::Available => cx.theme().warning,
                                UpdateStatus::Error => cx.theme().danger,
                                _ => cx.theme().muted_foreground,
                            })
                            .child(match (&self.update_check, status) {
                                (Some(check), UpdateStatus::Available) => format!(
                                    "{} available",
                                    check.latest.clone().unwrap_or_default()
                                ),
                                (Some(check), UpdateStatus::Error) => check
                                    .error
                                    .clone()
                                    .unwrap_or_else(|| status.label().to_owned()),
                                _ => status.label().to_owned(),
                            }),
                    )
                    .child(
                        Button::new("update-check")
                            .label(if self.update_running {
                                "Checking…"
                            } else {
                                "Check now"
                            })
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(cx))),
                    )
                    .when(
                        status == UpdateStatus::Available && channel.can_self_upgrade(),
                        |this| {
                            this.child(
                                Button::new("update-upgrade")
                                    .label("Upgrade")
                                    .small()
                                    .primary()
                                    .on_click(cx.listener(|this, _, _, cx| this.upgrade(cx))),
                            )
                        },
                    ),
            );

        if status == UpdateStatus::Available && !channel.can_self_upgrade() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(channel.instructions()),
            );
        }

        if let Some((ok, text)) = &self.upgrade_status {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(if *ok {
                        cx.theme().success
                    } else {
                        cx.theme().danger
                    })
                    .child(text.clone()),
            );
        }

        section(
            "Updates",
            "The check reads the public releases feed. Only a Homebrew install can upgrade itself.",
            cx,
            body,
        )
    }

    /// Starts the app when the session starts.
    fn login_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.login_state();
        let enabled = state.is_enabled();

        let mut body = v_flex().gap_2().child(field_row(
            "Start Candela at login",
            match state {
                crate::domain::autostart::AutostartState::Absent => {
                    "No autostart entry. Writes ~/.config/autostart/candela-desktop.desktop"
                        .to_owned()
                }
                crate::domain::autostart::AutostartState::Enabled => {
                    "Launches with your session".to_owned()
                }
                crate::domain::autostart::AutostartState::Foreign => {
                    "An entry exists that Candela did not write. It is left untouched.".to_owned()
                }
            },
            Switch::new("settings-login")
                .checked(enabled)
                .when(
                    state != crate::domain::autostart::AutostartState::Foreign,
                    |switch| {
                        switch.on_click(cx.listener(|this, _, _, cx| {
                            let next = !this.login_state().is_enabled();
                            this.set_login_enabled(next, cx);
                        }))
                    },
                )
                .into_any_element(),
            cx,
        ));

        if let Some((ok, text)) = &self.login_status {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(if *ok {
                        cx.theme().success
                    } else {
                        cx.theme().danger
                    })
                    .child(text.clone()),
            );
        }

        section(
            "Startup",
            "A login entry is one desktop file, and it is only removed when Candela wrote it.",
            cx,
            body,
        )
    }

    /// Configures the editors and tools that talk to the proxy.
    fn ide_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let endpoint = self.endpoint(cx);
        let mut body = v_flex()
            .gap_3()
            .child(field_row(
                "Continue (VS Code, JetBrains)",
                "Adds a Candela model entry to ~/.continue/config.json".to_owned(),
                Button::new("ide-continue")
                    .label("Configure")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.write_ide(IdeTarget::Continue, cx)))
                    .into_any_element(),
                cx,
            ))
            .child(field_row(
                "Zed",
                "Sets language_models.openai.api_url in ~/.config/zed/settings.json".to_owned(),
                Button::new("ide-zed")
                    .label("Configure")
                    .small()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.write_ide(IdeTarget::Zed, cx)))
                    .into_any_element(),
                cx,
            ));

        // Open Design needs a project root before it has anywhere to write.
        let mut project_rows = v_flex().gap_2();
        for (index, project) in self.ide_projects.iter().enumerate() {
            let root = project.clone();
            project_rows = project_rows.child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_ellipsis()
                            .font_family("monospace")
                            .text_xs()
                            .child(project.display().to_string()),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("ide-od-{index}").into()))
                            .label("Configure")
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.write_ide(IdeTarget::OpenDesign(root.clone()), cx);
                            })),
                    ),
            );
        }

        body = body.child(field_row(
            "Open Design",
            if self.ide_scanning {
                "Looking for projects with a .od/ directory…".to_owned()
            } else if self.ide_projects.is_empty() {
                "No project found yet. Scan your home directory for one.".to_owned()
            } else {
                format!("{} project(s) found", self.ide_projects.len())
            },
            Button::new("ide-scan")
                .label(if self.ide_scanning {
                    "Scanning…"
                } else {
                    "Scan"
                })
                .small()
                .outline()
                .on_click(cx.listener(|this, _, _, cx| this.detect_ide_projects(cx)))
                .into_any_element(),
            cx,
        ));

        if !self.ide_projects.is_empty() {
            body = body.child(project_rows);
        }

        body = body
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Endpoint: {endpoint}")),
            )
            .when_some(self.ide_status.clone(), |this, (ok, text)| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(if ok {
                            cx.theme().success
                        } else {
                            cx.theme().danger
                        })
                        .child(text),
                )
            });

        section(
            "IDE integration",
            "Writes the proxy endpoint into tools that speak the OpenAI API. Existing entries and keys are preserved.",
            cx,
            body,
        )
    }

    fn caching_section(
        &self,
        config: &crate::domain::config::CandelaConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let anthropic = config
            .vertex_ai
            .as_ref()
            .map(|vertex| vertex.anthropic.clone())
            .unwrap_or_default();

        let body = v_flex()
            .gap_3()
            .child(field_row(
                "Mode",
                "off, auto, or system prompts only".to_owned(),
                option_row(
                    &[
                        ("Off", anthropic.mode == CachingMode::Off, CachingMode::Off),
                        (
                            "Auto",
                            anthropic.mode == CachingMode::Auto,
                            CachingMode::Auto,
                        ),
                        (
                            "System only",
                            anthropic.mode == CachingMode::SystemOnly,
                            CachingMode::SystemOnly,
                        ),
                    ],
                    cx,
                    |this, mode, cx| {
                        this.apply_setting(cx, |path| config_edit::set_caching_mode(path, mode))
                    },
                ),
                cx,
            ))
            .child(field_row(
                "Cache TTL",
                format!("currently {}", anthropic.ttl.as_str()),
                option_row(
                    &[
                        (
                            "5m",
                            anthropic.ttl == CacheTtl::FiveMinutes,
                            CacheTtl::FiveMinutes,
                        ),
                        ("1h", anthropic.ttl == CacheTtl::OneHour, CacheTtl::OneHour),
                    ],
                    cx,
                    |this, ttl, cx| {
                        this.apply_setting(cx, |path| config_edit::set_cache_ttl(path, &ttl))
                    },
                ),
                cx,
            ));

        section(
            "Prompt caching",
            "Applies to Anthropic calls. Long coding sessions usually want 1h.",
            cx,
            body,
        )
    }

    fn optimizations_section(
        &self,
        config: &crate::domain::config::CandelaConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let optimizations = config.optimizations.clone().unwrap_or_default();
        let semantic = optimizations.semantic_cache;
        let compression = optimizations.context_compression;

        section(
            "Optimizations",
            "Proxy-side savings that change what reaches the provider.",
            cx,
            v_flex()
                .gap_3()
                .child(field_row(
                    "Semantic cache",
                    "Answers repeated prompts without a provider call".to_owned(),
                    Switch::new("settings-semantic")
                        .checked(semantic)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_setting(cx, |path| {
                                config_edit::set_optimizations(path, !semantic, compression)
                            });
                        }))
                        .into_any_element(),
                    cx,
                ))
                .child(field_row(
                    "Context compression",
                    "Trims long histories before they are sent".to_owned(),
                    Switch::new("settings-compression")
                        .checked(compression)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.apply_setting(cx, |path| {
                                config_edit::set_optimizations(path, semantic, !compression)
                            });
                        }))
                        .into_any_element(),
                    cx,
                )),
        )
    }

    fn advanced_section(
        &self,
        loaded: &crate::services::config::LoadedConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let modified = loaded
            .modified_at
            .map(format::date_time)
            .unwrap_or_else(|| "unknown".to_owned());

        section(
            "File",
            "Edits above preserve comments and formatting. Team mode fields (`remote`, `audience`) are edited in the file.",
            cx,
            v_flex()
                .gap_2()
                .child(kv("Path", loaded.path.display().to_string(), cx))
                .child(kv("Last modified", modified, cx))
                .child(kv(
                    "Source",
                    if loaded.exists() {
                        "file".to_owned()
                    } else {
                        "missing, using defaults".to_owned()
                    },
                    cx,
                )),
        )
    }
}

fn section(
    title: &'static str,
    description: &'static str,
    cx: &App,
    body: impl IntoElement,
) -> AnyElement {
    widgets::panel(cx)
        .w_full()
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(description),
                ),
        )
        .child(body)
        .into_any_element()
}

fn field_row(title: &'static str, hint: String, control: AnyElement, cx: &App) -> AnyElement {
    h_flex()
        .w_full()
        .items_center()
        .gap_4()
        .child(
            v_flex()
                .flex_1()
                .gap_1()
                .child(div().text_sm().child(title))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(hint),
                ),
        )
        .child(control)
        .into_any_element()
}

fn option_row<T: Copy + 'static>(
    options: &[(&'static str, bool, T)],
    cx: &mut Context<SettingsPage>,
    on_pick: impl Fn(&mut SettingsPage, T, &mut Context<SettingsPage>) + 'static,
) -> AnyElement {
    let mut row = h_flex().items_center().gap_2();
    let on_pick = std::rc::Rc::new(on_pick);

    for (label, active, value) in options.iter().copied() {
        let on_pick = on_pick.clone();
        row = row.child(
            Button::new(ElementId::Name(format!("settings-option-{label}").into()))
                .label(label)
                .small()
                .when(active, |button| button.primary())
                .when(!active, |button| button.ghost())
                .on_click(cx.listener(move |this, _, _, cx| on_pick(this, value, cx))),
        );
    }

    row.into_any_element()
}

fn issues_section(issues: &[crate::domain::config::ConfigIssue], cx: &App) -> AnyElement {
    let mut list = v_flex().gap_2();

    if issues.is_empty() {
        list = list.child(
            div()
                .text_xs()
                .text_color(cx.theme().success)
                .child("No problems found in the config."),
        );
    }

    for issue in issues {
        let color = match issue.severity {
            crate::domain::config::Severity::Error => cx.theme().danger,
            crate::domain::config::Severity::Warning => cx.theme().warning,
        };

        list = list.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(color.opacity(0.12))
                        .text_xs()
                        .text_color(color)
                        .child(format!("{:?}", issue.severity).to_lowercase()),
                )
                .child(div().text_xs().child(issue.message.clone()))
                .child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .text_color(cx.theme().muted_foreground)
                        .child(issue.field),
                ),
        );
    }

    section(
        "Validation",
        "Problems that would stop the CLI, or make it behave differently than you expect.",
        cx,
        list,
    )
}

fn kv(label: &'static str, value: String, cx: &App) -> AnyElement {
    h_flex()
        .gap_3()
        .child(
            div()
                .w(px(120.))
                .flex_shrink_0()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .text_xs()
                .font_family("monospace")
                .text_ellipsis()
                .child(value),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    // Explicit imports: this module globs `gpui_kit::*`, so `use super::*` would
    // shadow the builtin `#[test]` attribute.
    use crate::domain::config::{CacheTtl, CachingMode};

    #[test]
    fn caching_controls_show_the_wire_spellings() {
        // The buttons label themselves with the user-facing words, but the file
        // must receive the strings the CLI parses.
        assert_eq!(CachingMode::Off.as_str(), "off");
        assert_eq!(CachingMode::Auto.as_str(), "auto");
        assert_eq!(CachingMode::SystemOnly.as_str(), "system-only");
        assert_eq!(CacheTtl::OneHour.as_str(), "1h");
    }
}
