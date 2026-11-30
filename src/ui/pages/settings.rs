//! Settings: the controls that write back to `config.yaml`.
//!
//! Every write goes through `services::config_edit`, which edits the parsed
//! syntax tree in place, so a toggle never flattens the comments a user wrote by
//! hand. After a write the config is re-read and the proxy client rebuilt, so the
//! window shows the state the file now has rather than the state it had.

use gpui_kit::base::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, Textarea};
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
use crate::services::config;
use crate::services::config_edit;
use crate::services::file_picker;
use crate::services::ide;
use crate::services::install;
use crate::services::paths::Paths;
use crate::services::preferences;
use crate::services::update;
use crate::ui::process_store::ProcessStore;
use crate::ui::store::DashboardStore;
use crate::ui::update_store::UpdateStore;
use crate::ui::widgets;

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
    /// Shared so a new config path reaches the proxy this app spawns.
    processes: Entity<ProcessStore>,
    port_input: Entity<InputState>,
    config_path_input: Entity<InputState>,
    yaml_input: Entity<TextareaState>,
    message: Option<(bool, String)>,
    path_status: Option<(bool, String)>,
    yaml_status: Option<(bool, String)>,
    /// The editor holds text the file does not, so a structured edit must not
    /// replace it behind the user's back.
    yaml_dirty: bool,
    install_status: Option<(bool, String)>,
    install_running: bool,
    service_binary: Option<std::path::PathBuf>,
    ide_status: Option<(bool, String)>,
    /// Found under the home directory.
    ide_projects: Vec<std::path::PathBuf>,
    ide_scanning: bool,
    login_status: Option<(bool, String)>,
    /// Shared with the tray so both see the same verdict.
    updates: Entity<UpdateStore>,
    upgrade_status: Option<(bool, String)>,
    focus: FocusHandle,
}

impl SettingsPage {
    pub fn new(
        store: Entity<DashboardStore>,
        processes: Entity<ProcessStore>,
        updates: Entity<UpdateStore>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let loaded = store.read(cx).config().clone();
        let port = loaded.config.port.to_string();
        let port_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("8181");
            state.set_value(port, window, cx);
            state
        });

        let config_path = loaded.path.display().to_string();
        let config_path_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx)
                .placeholder("~/.config/candela/config.yaml or any absolute path");
            state.set_value(config_path, window, cx);
            state
        });

        let raw = config::read_text(&loaded.path).unwrap_or_default();
        let yaml_input = cx.new(|cx| TextareaState::new(window, cx).default_value(raw));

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

        cx.subscribe_in(
            &config_path_input,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.path_status = None;
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &yaml_input,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.yaml_dirty = true;
                    this.yaml_status = None;
                    cx.notify();
                }
            },
        )
        .detach();

        // The store changes from its own background task, so this page repaints
        // when a check lands rather than only when the next click asks.
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();

        Self {
            store,
            processes,
            port_input,
            config_path_input,
            yaml_input,
            message: None,
            path_status: None,
            yaml_status: None,
            yaml_dirty: false,
            install_status: None,
            install_running: false,
            service_binary: install::detect(&Paths::from_env()),
            ide_status: None,
            ide_projects: Vec::new(),
            ide_scanning: false,
            login_status: None,
            updates,
            upgrade_status: None,
            focus: cx.focus_handle(),
        }
    }

    pub fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.update(cx, |updates, cx| updates.check(cx));
    }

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

    pub fn channel(&self) -> InstallChannel {
        update::install_channel()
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
        window: &mut Window,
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
                self.refresh_after_write(window, cx);
            }
            Err(error) => self.message = Some((false, error.to_string())),
        }
        cx.notify();
    }

    /// Mirrors the file into the fields that can go stale after a write.
    ///
    /// The YAML editor is left alone while it holds unsaved text: replacing it
    /// would discard what the user is typing to show them a toggle they just hit.
    fn refresh_after_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loaded = self.store.read(cx).config().clone();

        self.port_input.update(cx, |state, cx| {
            state.set_value(loaded.config.port.to_string(), window, cx);
        });

        if !self.yaml_dirty {
            let raw = config::read_text(&loaded.path).unwrap_or_default();
            self.yaml_input
                .update(cx, |state, cx| state.set_value(raw, window, cx));
        }

        self.sync_processes(cx);
    }

    fn sync_processes(&mut self, cx: &mut Context<Self>) {
        let loaded = self.store.read(cx).config().clone();
        let providers: Vec<String> = loaded
            .config
            .providers
            .iter()
            .map(|provider| provider.name.clone())
            .collect();
        let port = loaded.config.port;
        let lm_studio_port = loaded.config.lm_studio_port;
        let auto_start_proxy = loaded.config.auto_start_proxy;
        let path = loaded.path;

        self.processes.update(cx, |processes, _| {
            processes.set_config_path(path);
            processes.configure(providers, port, lm_studio_port, auto_start_proxy);
        });
    }

    /// Reads the file again and replaces every field, including unsaved text.
    pub fn reload_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| store.reload_config(cx));

        let loaded = self.store.read(cx).config().clone();
        self.config_path_input.update(cx, |state, cx| {
            state.set_value(loaded.path.display().to_string(), window, cx);
        });
        self.port_input.update(cx, |state, cx| {
            state.set_value(loaded.config.port.to_string(), window, cx);
        });
        let raw = config::read_text(&loaded.path).unwrap_or_default();
        self.yaml_input
            .update(cx, |state, cx| state.set_value(raw, window, cx));
        self.yaml_dirty = false;
        self.service_binary = install::detect(&Paths::from_env());
        self.sync_processes(cx);
        self.processes
            .update(cx, |processes, cx| processes.detect(cx));
        self.message = None;
        self.yaml_status = None;
        cx.notify();
    }

    /// Saves the path typed in the field. An empty value clears the override and
    /// returns to the normal search order.
    pub fn apply_config_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = Paths::from_env();
        let typed = self.config_path_input.read(cx).value().trim().to_owned();

        let outcome = if typed.is_empty() {
            preferences::set_config_path(&paths, None)
        } else {
            let home = paths.home_dir().ok();
            let expanded = expand_home(&typed, home.as_deref());
            if !expanded.is_absolute() {
                self.path_status = Some((
                    false,
                    format!(
                        "{} is not an absolute path — relative paths depend on where the app started",
                        expanded.display()
                    ),
                ));
                cx.notify();
                return;
            }
            preferences::set_config_path(&paths, Some(expanded.as_path()))
        };

        match outcome {
            Ok(()) => {
                self.store.update(cx, |store, cx| store.reload_config(cx));
                let loaded = self.store.read(cx).config().clone();
                self.config_path_input.update(cx, |state, cx| {
                    state.set_value(loaded.path.display().to_string(), window, cx);
                });
                self.port_input.update(cx, |state, cx| {
                    state.set_value(loaded.config.port.to_string(), window, cx);
                });
                let raw = config::read_text(&loaded.path).unwrap_or_default();
                self.yaml_input
                    .update(cx, |state, cx| state.set_value(raw, window, cx));
                self.yaml_dirty = false;
                self.sync_processes(cx);
                self.processes
                    .update(cx, |processes, cx| processes.detect(cx));

                self.path_status = Some(if loaded.exists() {
                    (true, format!("using {}", loaded.path.display()))
                } else {
                    (
                        false,
                        format!(
                            "{} does not exist yet — save the editor to create it",
                            loaded.path.display()
                        ),
                    )
                });
            }
            Err(error) => self.path_status = Some((false, error.to_string())),
        }
        cx.notify();
    }

    /// Opens the desktop's own file chooser, when it has one.
    pub fn browse_config(&mut self, cx: &mut Context<Self>) {
        self.path_status = Some((true, "choosing a file…".to_owned()));
        cx.notify();

        let paths = Paths::from_env();
        let start = self
            .store
            .read(cx)
            .config()
            .path
            .parent()
            .filter(|parent| parent.is_dir())
            .map(std::path::Path::to_path_buf)
            .or_else(|| paths.home_dir().ok())
            .unwrap_or_else(|| std::path::PathBuf::from("."));

        cx.spawn(async move |this, cx| {
            let picked = cx
                .background_executor()
                .spawn(
                    async move { file_picker::pick(&paths, "Choose the Candela config", &start) },
                )
                .await;

            this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) => {
                    this.config_path_input.update(cx, |state, cx| {
                        state.set_value(path.display().to_string(), window, cx);
                    });
                    this.apply_config_path(window, cx);
                }
                Ok(None) => {
                    this.path_status = None;
                    cx.notify();
                }
                Err(error) => {
                    this.path_status = Some((false, error));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Saves the editor's text after the same validation the app uses on load.
    pub fn save_yaml(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = self.store.read(cx).config().path.clone();
        if path.as_os_str().is_empty() {
            self.yaml_status = Some((false, "no config file to write".to_owned()));
            cx.notify();
            return;
        }

        let text = self.yaml_input.read(cx).value().to_string();
        match config::save_text(&path, &text) {
            Ok(warnings) => {
                self.yaml_dirty = false;
                self.store.update(cx, |store, cx| store.reload_config(cx));
                self.refresh_after_write(window, cx);
                self.processes
                    .update(cx, |processes, cx| processes.detect(cx));

                self.yaml_status = Some(if warnings.is_empty() {
                    (true, format!("saved {}", path.display()))
                } else {
                    (
                        true,
                        format!(
                            "saved with {} warning(s): {}",
                            warnings.len(),
                            warnings.join("; ")
                        ),
                    )
                });
            }
            Err(error) => self.yaml_status = Some((false, error.to_string())),
        }
        cx.notify();
    }

    /// Installs the CLI and then asks the process table to look again.
    pub fn install_service(&mut self, cx: &mut Context<Self>) {
        if self.install_running {
            return;
        }
        self.install_running = true;
        self.install_status = Some((true, "installing candela…".to_owned()));
        cx.notify();

        let paths = Paths::from_env();

        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move { install::install(&paths) })
                .await;

            this.update(cx, |this, cx| {
                this.install_running = false;
                this.service_binary = install::detect(&Paths::from_env());

                this.install_status = Some(match outcome {
                    Ok(outcome) => {
                        this.processes
                            .update(cx, |processes, cx| processes.detect(cx));
                        (true, outcome.message())
                    }
                    Err(error) => (false, error.to_string()),
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_port(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.port_input.read(cx).value().to_string();
        match raw.trim().parse::<u16>() {
            Ok(port) if port > 0 => {
                self.apply_setting(window, cx, |path| config_edit::set_port(path, port))
            }
            _ => {
                self.message = Some((false, format!("`{raw}` is not a port")));
                cx.notify();
            }
        }
    }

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
                    .child(self.service_section(cx))
                    .child(self.service_config_section(cx))
                    .child(self.connection_section(&config, cx))
                    .child(self.login_section(cx))
                    .child(self.update_section(cx))
                    .child(self.ide_section(cx))
                    .child(self.caching_section(&config, cx))
                    .child(self.optimizations_section(&config, cx))
                    .child(issues_section(&issues, &loaded.warnings, cx))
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
            Button::new("settings-reload")
                .label("Reload")
                .small()
                .outline()
                .on_click(cx.listener(|this, _, window, cx| this.reload_from_disk(window, cx)))
        })
        .into_any_element()
    }

    fn service_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let binary = self
            .service_binary
            .as_ref()
            .map(|path| path.display().to_string());

        let install_control = if binary.is_none() {
            Button::new("service-install")
                .label(if self.install_running {
                    "Installing…"
                } else {
                    "Install"
                })
                .small()
                .primary()
                .when(!self.install_running, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.install_service(cx)))
                })
                .into_any_element()
        } else {
            div().into_any_element()
        };

        let mut body = v_flex()
            .gap_3()
            .child(field_row(
                "Candela service",
                match &binary {
                    Some(path) => format!("found at {path}"),
                    None => "not found on PATH or in the usual install locations".to_owned(),
                },
                install_control,
                cx,
            ))
            .child(field_row(
                "Config file",
                "Any absolute path. A proxy started from here receives it as CANDELA_CONFIG."
                    .to_owned(),
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .w(px(340.))
                            .min_w_0()
                            .child(Input::new(&self.config_path_input).small()),
                    )
                    .child(
                        Button::new("config-path-apply")
                            .label("Use")
                            .small()
                            .outline()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.apply_config_path(window, cx)
                            })),
                    )
                    .child(
                        Button::new("config-path-browse")
                            .label("Browse…")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| this.browse_config(cx))),
                    )
                    .child(
                        Button::new("config-path-default")
                            .label("Default")
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.config_path_input.update(cx, |state, cx| {
                                    state.set_value("", window, cx);
                                });
                                this.apply_config_path(window, cx);
                            })),
                    )
                    .into_any_element(),
                cx,
            ));

        if let Some((ok, text)) = &self.path_status {
            body = body.child(status_line(*ok, text.clone(), cx));
        }
        if let Some((ok, text)) = &self.install_status {
            body = body.child(status_line(*ok, text.clone(), cx));
        }

        section(
            "Candela service",
            "Installs the CLI with Homebrew, mise, or Go when it is missing, and points both the app and the proxy at one config file.",
            cx,
            body,
        )
    }

    fn service_config_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let loaded = self.store.read(cx).config().clone();
        let modified = loaded
            .modified_at
            .map(format::date_time)
            .unwrap_or_else(|| "unknown".to_owned());

        let mut controls = h_flex()
            .items_center()
            .gap_2()
            .child(
                Button::new("yaml-save")
                    .label("Save")
                    .small()
                    .primary()
                    .on_click(cx.listener(|this, _, window, cx| this.save_yaml(window, cx))),
            )
            .child(
                Button::new("yaml-reload")
                    .label("Reload")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| this.reload_from_disk(window, cx))),
            );

        if self.yaml_dirty {
            controls = controls.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().warning)
                    .child("unsaved changes"),
            );
        }

        let mut body = v_flex()
            .gap_3()
            .child(kv(
                "Path",
                if loaded.path.as_os_str().is_empty() {
                    "not resolved".to_owned()
                } else {
                    loaded.path.display().to_string()
                },
                cx,
            ))
            .child(kv("Last modified", modified, cx))
            .child(
                div()
                    .w_full()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .overflow_hidden()
                    .child(
                        Textarea::new(&self.yaml_input)
                            .w_full()
                            .h(px(340.))
                            .font_family("monospace")
                            .text_sm(),
                    ),
            )
            .child(controls);

        if let Some((ok, text)) = &self.yaml_status {
            body = body.child(status_line(*ok, text.clone(), cx));
        }

        section(
            "Service configuration",
            "The raw YAML the service reads. Save validates it with the same parser the app loads it with, and an invalid draft is never written.",
            cx,
            body,
        )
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
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.apply_port(window, cx)),
                                ),
                        )
                        .into_any_element(),
                    cx,
                ))
                .child(field_row(
                    "Start the proxy on launch",
                    "Runs `candela start` when the app opens.".to_owned(),
                    Switch::new("settings-auto-start")
                        .checked(config.auto_start_proxy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let enabled = !this.store.read(cx).config().config.auto_start_proxy;
                            this.apply_setting(window, cx, |path| {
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

    fn update_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let channel = self.channel();
        let updates = self.updates.read(cx);
        let status = updates.status();
        let check = updates.result().cloned();
        let checking = updates.checking();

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
                            .child(match (&check, status) {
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
                            .label(if checking { "Checking…" } else { "Check now" })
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
                    |this, mode, window, cx| {
                        this.apply_setting(window, cx, |path| {
                            config_edit::set_caching_mode(path, mode)
                        })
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
                    |this, ttl, window, cx| {
                        this.apply_setting(window, cx, |path| {
                            config_edit::set_cache_ttl(path, &ttl)
                        })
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_setting(window, cx, |path| {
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
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.apply_setting(window, cx, |path| {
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
    on_pick: impl Fn(&mut SettingsPage, T, &mut Window, &mut Context<SettingsPage>) + 'static,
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
                .on_click(cx.listener(move |this, _, window, cx| on_pick(this, value, window, cx))),
        );
    }

    row.into_any_element()
}

fn issues_section(
    issues: &[crate::domain::config::ConfigIssue],
    warnings: &[String],
    cx: &App,
) -> AnyElement {
    let mut list = v_flex().gap_2();

    if issues.is_empty() && warnings.is_empty() {
        list = list.child(
            div()
                .text_xs()
                .text_color(cx.theme().success)
                .child("No problems found in the config."),
        );
    }

    for warning in warnings {
        list = list.child(
            h_flex()
                .gap_2()
                .items_center()
                .child(severity_badge("parse", cx.theme().warning))
                .child(div().text_xs().child(warning.clone()))
                .child(
                    div()
                        .text_xs()
                        .font_family("monospace")
                        .text_color(cx.theme().muted_foreground)
                        .child("file"),
                ),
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
                .child(severity_badge(
                    &format!("{:?}", issue.severity).to_lowercase(),
                    color,
                ))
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

fn severity_badge(label: &str, color: Hsla) -> AnyElement {
    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(color.opacity(0.12))
        .text_xs()
        .text_color(color)
        .child(label.to_owned())
        .into_any_element()
}

fn status_line(ok: bool, text: String, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .text_color(if ok {
            cx.theme().success
        } else {
            cx.theme().danger
        })
        .child(text)
        .into_any_element()
}

/// `~` and `~/x` are what people type in a path field.
fn expand_home(raw: &str, home: Option<&std::path::Path>) -> std::path::PathBuf {
    if raw == "~"
        && let Some(home) = home
    {
        return home.to_path_buf();
    }
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    std::path::PathBuf::from(raw)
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
    use crate::ui::pages::settings::expand_home;

    #[test]
    fn caching_controls_show_the_wire_spellings() {
        // The buttons label themselves with the user-facing words, but the file
        // must receive the strings the CLI parses.
        assert_eq!(CachingMode::Off.as_str(), "off");
        assert_eq!(CachingMode::Auto.as_str(), "auto");
        assert_eq!(CachingMode::SystemOnly.as_str(), "system-only");
        assert_eq!(CacheTtl::OneHour.as_str(), "1h");
    }

    #[test]
    fn a_tilde_path_becomes_the_home_directory() {
        let home = std::path::Path::new("/home/dev");

        assert_eq!(
            expand_home("~", Some(home)),
            std::path::PathBuf::from("/home/dev")
        );
        assert_eq!(
            expand_home("~/candela/config.yaml", Some(home)),
            std::path::PathBuf::from("/home/dev/candela/config.yaml")
        );
        assert_eq!(
            expand_home("/srv/team/config.yaml", Some(home)),
            std::path::PathBuf::from("/srv/team/config.yaml")
        );
        assert_eq!(expand_home("~", None), std::path::PathBuf::from("~"));
    }
}
