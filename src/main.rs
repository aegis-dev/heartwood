#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod agent;
mod app;
mod attach;
#[cfg(test)]
mod broken;
mod browser;
mod claude;
mod dates;
mod describe;
mod extension;
mod form;
mod gedcom;
mod import;
mod kin;
mod layout;
mod living;
mod mcp;
mod note;
mod person;
mod preferences;
mod project;
mod proposals;
mod relatives;
mod research;
mod settings;
mod skills;
mod sources;
mod stats;
mod theme;
mod tree;
mod usage;
mod web;

use gpui_kit::assets::{self, icon_assets};
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext, AssetSource, Bounds, SharedString, WindowBounds, WindowOptions, px, size};
use std::borrow::Cow;

icon_assets!(MoreIcons, [BadgeCheck, ChartNoAxesColumn]);

/// The icons of the controls, and those that they lack
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        MoreIcons.load(path).and_then(|found| found.map_or_else(|| assets::Assets.load(path), |icon| Ok(Some(icon))))
    }
    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        assets::Assets.list(path)
    }
}

/// The folder to open can be given on the command line. Otherwise it is the last one. With `--mcp` there is no
/// window: Claude starts the program like that to work with the tree.
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    if first.as_ref().is_some_and(|first| first == "--mcp") {
        let tree = arguments.next().unwrap_or_default().into();
        let options: Vec<_> = arguments.collect();
        let has = |name: &str| options.iter().any(|option| option == name);
        // the extension writes what was chosen behind an equals sign
        return mcp::serve(tree, has("--living") || has("--living=true"), has("--guide"), has("--browser"));
    }
    let folder = first.and_then(|dir| std::path::absolute(dir).ok());
    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        app::install(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(720.0), px(420.0))),
            app_id: Some("heartwood".into()),
            ..TitleBar::window_options()
        };
        let window = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::App::new(folder, window, cx)));
        cx.spawn(async move |_| window.await.map(drop).expect("could not open a window")).detach();
        cx.activate(true);
    });
}
