#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod app;
mod dates;
mod describe;
mod gedcom;
mod import;
mod kin;
mod layout;
mod note;
mod project;
mod theme;
mod tree;

use gpui_kit::{AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

/// The folder to open can be given on the command line. Otherwise it is the last one.
fn main() {
    let folder = std::env::args_os().nth(1).and_then(|dir| std::path::absolute(dir).ok());
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        theme::install(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(720.0), px(420.0))),
            titlebar: Some(TitlebarOptions { title: Some("Heartwood".into()), ..Default::default() }),
            app_id: Some("heartwood".into()),
            ..Default::default()
        };
        let window = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::App::new(folder, window, cx)));
        cx.spawn(async move |_| window.await.map(drop).expect("could not open a window")).detach();
        cx.activate(true);
    });
}
