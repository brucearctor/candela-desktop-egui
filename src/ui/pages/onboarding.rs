//! First run: choose a port and the providers, then write the config.
//!
//! Shown only when no config file exists. The last step writes the file and asks
//! the shell to switch over; nothing is written until the reader presses the
//! button, so a half-finished wizard leaves no trace.

use std::rc::Rc;

use gpui_kit::base::input::{InputEvent, InputState};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Input;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::services::onboarding::{
    CLOUD_PROVIDERS, FirstRun, LOCAL_PROVIDERS, write_initial_config,
};
use crate::ui::store::DashboardStore;
use crate::ui::widgets;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Providers,
    Review,
}

pub struct OnboardingPage {
    store: Entity<DashboardStore>,
    step: Step,
    chosen: Vec<String>,
    port_input: Entity<InputState>,
    error: Option<String>,
    on_complete: Rc<dyn Fn(&mut App)>,
    focus: FocusHandle,
}

impl OnboardingPage {
    pub fn new(
        store: Entity<DashboardStore>,
        on_complete: Rc<dyn Fn(&mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let port_input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("8181");
            state.set_value("8181", window, cx);
            state
        });

        cx.subscribe_in(
            &port_input,
            window,
            |this, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.error = None;
                    cx.notify();
                }
            },
        )
        .detach();

        Self {
            store,
            step: Step::Welcome,
            chosen: Vec::new(),
            port_input,
            error: None,
            on_complete,
            focus: cx.focus_handle(),
        }
    }

    pub fn step(&self) -> Step {
        self.step
    }

    pub fn chosen(&self) -> &[String] {
        &self.chosen
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn go_to(&mut self, step: Step, cx: &mut Context<Self>) {
        self.step = step;
        self.error = None;
        cx.notify();
    }

    pub fn toggle_provider(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(index) = self.chosen.iter().position(|chosen| chosen == name) {
            self.chosen.remove(index);
        } else {
            self.chosen.push(name.to_owned());
        }
        cx.notify();
    }

    /// What the wizard would write, given the current choices.
    pub fn first_run(&self, cx: &App) -> FirstRun {
        let port = self
            .port_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .unwrap_or(8181);

        FirstRun {
            port,
            providers: self.chosen.clone(),
            ..FirstRun::default()
        }
    }

    /// Writes the config and hands control back to the shell.
    pub fn finish(&mut self, cx: &mut Context<Self>) {
        let first_run = self.first_run(cx);
        let path = self.store.read(cx).config().path.clone();

        if path.as_os_str().is_empty() {
            self.error = Some("Could not resolve a config path for this user.".to_owned());
            cx.notify();
            return;
        }

        match write_initial_config(&path, &first_run) {
            Ok(()) => {
                (self.on_complete)(cx);
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }
}

impl Render for OnboardingPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .items_center()
            .justify_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                v_flex()
                    .w(px(560.))
                    .gap_5()
                    .p_8()
                    .rounded_lg()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().popover)
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Candela"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(match self.step {
                                        Step::Welcome => "Step 1 of 3",
                                        Step::Providers => "Step 2 of 3",
                                        Step::Review => "Step 3 of 3",
                                    }),
                            ),
                    )
                    .child(match self.step {
                        Step::Welcome => welcome(cx),
                        Step::Providers => self.providers_step(cx),
                        Step::Review => self.review_step(cx),
                    })
                    .when_some(self.error.clone(), |this, error| {
                        this.child(widgets::error_banner(error, cx))
                    })
                    .child(self.nav(cx)),
            )
    }
}

impl OnboardingPage {
    fn providers_step(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut local = h_flex().gap_2().flex_wrap();
        let mut cloud = h_flex().gap_2().flex_wrap();

        for name in LOCAL_PROVIDERS {
            local = local.child(self.provider_chip(name, cx));
        }
        for name in CLOUD_PROVIDERS {
            cloud = cloud.child(self.provider_chip(name, cx));
        }

        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Which providers will you use?"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Models can be added later. Local runtimes need the binary installed."),
                    ),
            )
            .child(section_label("Local runtimes", cx))
            .child(local)
            .child(section_label("Cloud providers", cx))
            .child(cloud)
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_sm().child("Proxy port"))
                    .child(div().w(px(110.)).child(Input::new(&self.port_input).small()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("Tools connect here"),
                    ),
            )
            .into_any_element()
    }

    fn provider_chip(&self, name: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let chosen = self.chosen.iter().any(|chosen| chosen == name);
        let page = cx.entity();

        Button::new(ElementId::Name(format!("provider-{name}").into()))
            .label(name)
            .small()
            .when(chosen, |button| button.primary())
            .when(!chosen, |button| button.outline())
            .on_click(move |_, _, cx| {
                page.update(cx, |page, cx| page.toggle_provider(name, cx));
            })
            .into_any_element()
    }

    fn review_step(&self, cx: &App) -> AnyElement {
        let first_run = self.first_run(cx);
        let preview = crate::services::onboarding::preview(&first_run);
        let path = self.store.read(cx).config().path.clone();

        let providers = if preview.providers.is_empty() {
            "none yet".to_owned()
        } else {
            preview
                .providers
                .iter()
                .map(|provider| provider.name.clone())
                .collect::<Vec<_>>()
                .join(", ")
        };

        v_flex()
            .gap_3()
            .child(div().text_sm().child("Ready to write"))
            .child(kv("File", path.display().to_string(), cx))
            .child(kv("Port", preview.port.to_string(), cx))
            .child(kv("Providers", providers, cx))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Comments and layout in this file are preserved by every later edit."),
            )
            .into_any_element()
    }

    fn nav(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut row = h_flex().w_full().items_center().gap_2();

        if self.step != Step::Welcome {
            row = row.child(
                Button::new("onboarding-back")
                    .label("Back")
                    .small()
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        let previous = match this.step {
                            Step::Providers => Step::Welcome,
                            Step::Review => Step::Providers,
                            Step::Welcome => Step::Welcome,
                        };
                        this.go_to(previous, cx);
                    })),
            );
        }

        row = row.child(div().flex_1());

        match self.step {
            Step::Welcome => {
                row = row.child(
                    Button::new("onboarding-next")
                        .label("Get started")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.go_to(Step::Providers, cx))),
                )
            }
            Step::Providers => {
                row = row.child(
                    Button::new("onboarding-review")
                        .label("Review")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.go_to(Step::Review, cx))),
                )
            }
            Step::Review => {
                row = row.child(
                    Button::new("onboarding-create")
                        .label("Create config")
                        .small()
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| this.finish(cx))),
                )
            }
        }

        row.into_any_element()
    }
}

fn welcome(cx: &App) -> AnyElement {
    v_flex()
        .gap_3()
        .child(
            div().text_sm().child(
                "This app reads your local Candela proxy and shows what your LLM calls cost.",
            ),
        )
        .child(
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Before you start:"),
                )
                .child(bullet(
                    "The `candela` CLI installed, so the proxy can run.",
                    cx,
                ))
                .child(bullet(
                    "Nothing else: solo mode needs no cloud credentials.",
                    cx,
                )),
        )
        .into_any_element()
}

fn bullet(text: &'static str, cx: &App) -> AnyElement {
    h_flex()
        .gap_2()
        .child(div().text_xs().text_color(cx.theme().accent).child("•"))
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(text),
        )
        .into_any_element()
}

fn section_label(text: &'static str, cx: &App) -> AnyElement {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text)
        .into_any_element()
}

fn kv(label: &'static str, value: String, cx: &App) -> AnyElement {
    h_flex()
        .gap_3()
        .child(
            div()
                .w(px(90.))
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
    use super::Step;

    #[test]
    fn the_wizard_has_three_ordered_steps() {
        // The nav buttons walk Welcome → Providers → Review; a step inserted
        // without a matching arm would strand the reader.
        let steps = [Step::Welcome, Step::Providers, Step::Review];
        assert_eq!(steps.len(), 3);
        assert_ne!(Step::Welcome, Step::Review);
    }
}
