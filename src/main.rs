use gpui_kit::*;

use candela_desktop::ui::shell::Shell;

fn main() {
    // Started before the GPUI loop on purpose. Started from inside the loop, the
    // item's D-Bus connection opened but never owned its name, so no panel could
    // see the icon; before the loop it registers reliably. Measured, not assumed:
    // `busctl --user list` shows `org.kde.StatusNotifierItem-<pid>-1` in one case
    // and not the other.
    let tray = candela_desktop::services::tray::start().ok();

    // `AllAssets`, not `Assets`: the latter embeds a 106-icon default bundle and
    // answers `None` for everything else, which draws a blank space with no
    // warning. This app uses sidebar icons outside that bundle.
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            candela_desktop::ui::shell::init(cx);

            let options = WindowOptions {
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
            };

            let (_, shell) = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Shell::new(window, cx))
            })
            .expect("failed to open window");

            match tray {
                Some(tray) => shell.update(cx, |shell, cx| shell.attach_tray(tray, cx)),
                None => eprintln!("candela: no tray on this desktop"),
            }
        });
}
