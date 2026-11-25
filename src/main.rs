use gpui_kit::*;

use candela_desktop::services::instance::{self, Acquire};
use candela_desktop::services::paths::Paths;
use candela_desktop::services::tray::{self, TrayCommand};
use candela_desktop::ui::shell::Shell;

/// How often the tray and the instance socket are checked.
const POLL: std::time::Duration = std::time::Duration::from_millis(250);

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

/// Raises the window, or opens one when the user closed it.
///
/// Closing the window leaves the process running with a tray icon, so both the
/// tray and a second launch land here with no window to raise.
fn activate_or_open(cx: &mut App) {
    if let Some(handle) = cx.windows().first().copied() {
        let _ = handle.update(cx, |_, window, cx| {
            window.activate_window();
            cx.activate(true);
        });
        return;
    }

    match gpui_kit::open_window(window_options(), cx, |window, cx| {
        cx.new(|cx| Shell::new(window, cx))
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

    // Started before the GPUI loop on purpose: from inside it, the item's D-Bus
    // connection opened but never owned its name, so no panel could see the icon.
    let tray = tray::start().ok();
    if tray.is_none() {
        eprintln!("candela: no tray on this desktop");
    }

    // Closing the window must leave the app in the tray, so it cannot quit when
    // the last window goes. GPUI's Linux default is the opposite: quit on last
    // window closed. With no tray there would be no way back to a running app, so
    // in that case keep the default and let the close quit.
    let quit_mode = if tray.is_some() {
        QuitMode::Explicit
    } else {
        QuitMode::LastWindowClosed
    };

    // `AllAssets`, not `Assets`: the latter embeds a 106-icon default bundle and
    // answers `None` for everything else, which draws a blank space with no
    // warning. This app uses sidebar icons outside that bundle.
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .with_quit_mode(quit_mode)
        .run(move |cx| {
            gpui_kit::init(cx);
            candela_desktop::ui::shell::init(cx);

            if tray_only {
                eprintln!("candela: started without a window; the tray shows it");
            } else {
                gpui_kit::open_window(window_options(), cx, |window, cx| {
                    cx.new(|cx| Shell::new(window, cx))
                })
                .expect("failed to open window");
            }

            // App-scoped on purpose: this must outlive the window, because the
            // whole point is to reopen one after the user closed it.
            let mut tray = tray;
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(POLL).await;

                    let mut show = primary
                        .as_ref()
                        .is_some_and(|primary| primary.take_show_requests() > 0);

                    if let Some(tray) = tray.as_mut() {
                        while let Ok(command) = tray.commands.try_recv() {
                            match command {
                                TrayCommand::Show => show = true,
                                TrayCommand::Quit => {
                                    cx.update(|cx| cx.quit());
                                    return;
                                }
                            }
                        }
                    }

                    if show {
                        cx.update(activate_or_open);
                    }
                }
            })
            .detach();
        });
}
