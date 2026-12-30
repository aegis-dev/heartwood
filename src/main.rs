#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod activity;
mod app;
mod attach;
#[cfg(test)]
mod broken;
mod browser;
mod convert;
mod dates;
mod decide;
mod describe;
mod export;
mod export_window;
mod extension;
mod form;
mod gedcom;
mod import;
mod kin;
mod layout;
mod living;
mod log;
mod mcp;
mod note;
mod overview;
mod parts;
mod pdf;
mod person;
mod preferences;
mod progress;
mod project;
mod proposals;
mod relatives;
mod research;
mod settings;
mod skills;
mod sources;
mod theme;
mod tree;
mod web;

use gpui_kit::assets::{self, icon_assets};
use gpui_kit::component::TitleBar;
use gpui_kit::{AppContext, AssetSource, Bounds, SharedString, WindowBounds, WindowOptions, px, size};
use std::borrow::Cow;

icon_assets!(MoreIcons, [BadgeCheck, Blocks]);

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
/// window: the AI app starts the program like that to work with the tree, or with one that is not in Heartwood.
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    if first.as_ref().is_some_and(|first| first == "--mcp") {
        let mut options: Vec<_> = arguments.collect();
        let count = options.len();
        options.retain(|option| option != extension::NEWEST);
        if options.len() < count && extension::hand_over(&options) {
            return;
        }
        // a folder is a tree for good. "${" begins the name of a setting that was left empty.
        let tree = options.first().is_some_and(|first| !first.to_string_lossy().starts_with(['-', '$']));
        let tree = tree.then(|| options.remove(0).into());
        let has = |name: &str| options.iter().any(|option| option == name);
        // the extension writes what was chosen behind an equals sign
        let living = has("--living") || has("--living=true");
        // the AI works on a tree that is kept elsewhere
        if let Some(folder) = options.iter().find_map(|option| option.to_str()?.strip_prefix("--documents=")) {
            // a setting that was left empty comes as its name
            let folder = Some(folder).filter(|folder| !folder.is_empty() && !folder.starts_with("${"));
            return mcp::serve_elsewhere(folder.map(Into::into), living);
        }
        return mcp::serve(tree, living);
    }
    settings::note_program();
    let _open = settings::keep_open();
    let folder = first.and_then(|dir| std::path::absolute(dir).ok());
    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        app::install(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.0), px(800.0)), cx))),
            window_min_size: Some(size(px(560.0), px(420.0))),
            app_id: Some("heartwood".into()),
            ..TitleBar::window_options()
        };
        let window = gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::App::new(folder, window, cx)));
        cx.spawn(async move |_| window.await.map(drop).expect("could not open a window")).detach();
        cx.activate(true);
    });
}
