use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::*;

use candela_desktop::services::instance::{self, Acquire};
use candela_desktop::services::paths::Paths;
use candela_desktop::services::tray::{self, Shared, State, TrayCommand};
use candela_desktop::services::update as update_service;
use candela_desktop::ui::process_store::ProcessStore;
use candela_desktop::ui::shell::Shell;
use candela_desktop::ui::store::DashboardStore;
use candela_desktop::ui::update_store::UpdateStore;

/// How often the tray and the instance socket are checked.
const POLL: Duration = Duration::from_millis(250);

/// How often the tray menu is rebuilt: every 10 seconds, as the Flutter tray did.
const TRAY_REFRESH_TICKS: u32 = 40;

fn window_options() -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some("Candela".into()),
            ..Default::default()
        }),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(120.0), px(120.0)),
            size(px(1280.0), px(820.0)),
        ))),
        window_min_size: Some(size(px(900.0), px(600.0))),
        ..Default::default()
    }
}

/// Raises the window, or opens one around the same app-scoped state.
///
/// Closing the window leaves the process running with a tray icon, so both the
/// tray and a second launch land here with no window to raise. The state is
/// shared, not rebuilt: a reopened window shows the poll that kept running, not a
/// cold start.
fn activate_or_open(
    cx: &mut App,
    store: &Entity<DashboardStore>,
    processes: &Entity<ProcessStore>,
    updates: &Entity<UpdateStore>,
) {
    if let Some(handle) = cx.windows().first().copied() {
        let _ = handle.update(cx, |_, window, cx| {
            window.activate_window();
            cx.activate(true);
        });
        return;
    }

    let store = store.clone();
    let processes = processes.clone();
    let updates = updates.clone();
    match gpui_kit::open_window(window_options(), cx, |window, cx| {
        cx.new(|cx| Shell::with_shared(window, store, processes, updates, cx))
    }) {
        Ok(_) => cx.activate(true),
        Err(error) => eprintln!("candela: could not reopen the window: {error}"),
    }
}

fn main() {
    let paths = Paths::from_env();

    // `--tray-only` starts with the icon and no window, which is what starting at
    // login should do. It also exercises the path a closed window leaves behind.
    let tray_only = std::env::args().any(|arg| arg == "--tray-only");

    // One instance per machine: a second launch raises the first instead of
    // opening a second window with a second tray icon and a second poll loop.
    let primary: Option<instance::Primary> = match instance::acquire(&paths) {
        Ok(Acquire::Primary(primary)) => Some(primary),
        Ok(Acquire::Secondary) => {
            if !instance::request_show(&paths).unwrap_or(false) {
                eprintln!("candela: another instance is running but did not answer");
            }
            return;
        }
        Err(error) => {
            // An unusable runtime directory must not stop the app from starting.
            eprintln!("candela: {error}");
            None
        }
    };

    // What the tray menu reports. Filled once the stores exist; an empty menu is a
    // valid menu until then.
    let state: Shared = Arc::new(Mutex::new(State::default()));

    // Started before the GPUI loop on purpose: from inside it, the item's D-Bus
    // connection opened but never owned its name, so no panel could see the icon.
    #[cfg(not(target_os = "macos"))]
    let tray = {
        let started = tray::start(state.clone()).ok();
        if started.is_none() {
            eprintln!("candela: no tray on this desktop");
        }
        started
    };

    // Closing the window must leave the app in the tray, so it cannot quit when
    // the last window goes. GPUI's Linux default is the opposite: quit on last
    // window closed. With no tray there would be no way back to a running app, so
    // in that case keep the default and let the close quit.
    //
    // macOS needs its status item after the app loop starts, so whether the tray
    // exists is not known here; macOS also defaults to Explicit, which is what a
    // menu-bar app wants.
    #[cfg(not(target_os = "macos"))]
    let quit_mode = if tray.is_some() {
        QuitMode::Explicit
    } else {
        QuitMode::LastWindowClosed
    };
    #[cfg(target_os = "macos")]
    let quit_mode = QuitMode::Explicit;

    // `AllAssets`, not `Assets`: the latter embeds a 106-icon default bundle and
    // answers `None` for everything else, which draws a blank space with no
    // warning. This app uses sidebar icons outside that bundle.
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .with_quit_mode(quit_mode)
        .run(move |cx| {
            gpui_kit::init(cx);
            candela_desktop::ui::shell::init(cx);

            // On macOS the status item has to be created on the main thread once
            // the app loop is up, which is here.
            #[cfg(target_os = "macos")]
            let mut tray = match tray::start(state.clone()) {
                Ok(tray) => Some(tray),
                Err(error) => {
                    eprintln!("candela: {error}");
                    None
                }
            };
            #[cfg(not(target_os = "macos"))]
            let mut tray = tray;

            // Application scope on purpose: the tray has to report and control
            // these runtimes after its window is closed.
            let store = cx.new(DashboardStore::new);
            store.update(cx, |store, cx| store.start(cx));

            let processes = Shell::process_store(&store, cx);
            processes.update(cx, |processes, cx| {
                processes.detect(cx);
                processes.start_polling(cx);
            });

            // The check runs once at startup, as Flutter's did, so the tray can
            // offer an update without the Settings page being opened first.
            let updates = cx.new(UpdateStore::new);
            updates.update(cx, |updates, cx| updates.check(cx));

            // A tray-only start with no tray would leave nothing to click, so the
            // window opens instead of hiding the whole app.
            if tray_only && tray.is_some() {
                eprintln!("candela: started without a window; the tray shows it");
            } else {
                activate_or_open(cx, &store, &processes, &updates);
            }

            // App-scoped on purpose: this must outlive the window, because the
            // whole point is to reopen one after the user closed it.
            let polled_store = store.clone();
            let polled_processes = processes.clone();
            let polled_updates = updates.clone();
            cx.spawn(async move |cx| {
                // Fill the menu before the first tick so a tray-only start is not
                // blank for ten seconds.
                if let Some(tray) = tray.as_ref() {
                    let state =
                        cx.update(|cx| tray_state(&polled_processes, &polled_updates, cx));
                    tray.set_state(state);
                }

                let mut ticks: u32 = 0;

                loop {
                    cx.background_executor().timer(POLL).await;
                    ticks = ticks.wrapping_add(1);

                    let mut show = primary
                        .as_ref()
                        .is_some_and(|primary| primary.take_show_requests() > 0);

                    if let Some(tray) = tray.as_mut() {
                        while let Ok(command) = tray.commands.try_recv() {
                            match command {
                                TrayCommand::Show => show = true,
                                TrayCommand::StartAll => {
                                    polled_processes
                                        .update(cx, |processes, cx| processes.start_all(cx));
                                }
                                TrayCommand::StopAll => {
                                    polled_processes
                                        .update(cx, |processes, cx| processes.stop_all(cx));
                                }
                                TrayCommand::Update => {
                                    // The Flutter tray only upgraded a Homebrew
                                    // install; every other channel gets the words
                                    // its own channel uses.
                                    if update_service::install_channel().can_self_upgrade() {
                                        polled_processes.update(cx, |processes, cx| {
                                            processes.stop_all(cx)
                                        });
                                        cx.spawn(async move |cx| {
                                            // Let the runtimes shut down before brew
                                            // replaces the files they run from.
                                            cx.background_executor()
                                                .timer(Duration::from_millis(600))
                                                .await;
                                            let paths = Paths::from_env();
                                            let outcome = cx
                                                .background_executor()
                                                .spawn(async move {
                                                    update_service::upgrade_cask(&paths)
                                                })
                                                .await;
                                            match outcome {
                                                Ok(()) => eprintln!(
                                                    "candela: upgraded; restart to run the new version"
                                                ),
                                                Err(error) => eprintln!(
                                                    "candela: update failed: {error}"
                                                ),
                                            }
                                        })
                                        .detach();
                                    } else {
                                        eprintln!(
                                            "candela: an update is available. {}",
                                            update_service::install_channel().instructions()
                                        );
                                    }
                                }
                                TrayCommand::Quit => {
                                    // Stop the runtimes before leaving, as the
                                    // Flutter tray did: a proxy left running
                                    // would outlive the window that shows it.
                                    polled_processes
                                        .update(cx, |processes, cx| processes.stop_all(cx));
                                    cx.spawn(async move |cx| {
                                        cx.background_executor()
                                            .timer(Duration::from_millis(600))
                                            .await;
                                        cx.update(|cx| cx.quit());
                                    })
                                    .detach();
                                    return;
                                }
                            }
                        }
                    }

                    if ticks.is_multiple_of(TRAY_REFRESH_TICKS)
                        && let Some(tray) = tray.as_ref()
                    {
                        let state = cx.update(|cx| {
                            tray_state(&polled_processes, &polled_updates, cx)
                        });
                        tray.set_state(state);
                    }

                    if show {
                        cx.update(|cx| {
                            activate_or_open(
                                cx,
                                &polled_store,
                                &polled_processes,
                                &polled_updates,
                            )
                        });
                    }
                }
            })
            .detach();
        });
}

/// The state the tray menu draws: runtime rows and, when one exists, the version
/// the release check found.
fn tray_state(processes: &Entity<ProcessStore>, updates: &Entity<UpdateStore>, cx: &App) -> State {
    State {
        rows: processes.read(cx).rows().into_iter().cloned().collect(),
        update: updates.read(cx).available().map(str::to_owned),
    }
}
