use gpui_kit::*;

struct Candela;

impl Render for Candela {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x0a0a0f))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(0xe6e6ef))
            .child("Candela")
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);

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

        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Candela))
            .expect("failed to open window");
    });
}
