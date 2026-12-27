//! Colours and fonts. Neutral greys with one blue that marks the selected person and their line.
//! `theme.json` colours the controls, and what only the tree needs is here.

use gpui_kit::component::{ActiveTheme, Theme, ThemeConfig, ThemeMode};
use gpui_kit::{Anchor, App, Rgba, rgb};
use std::borrow::Cow;
use std::rc::Rc;

pub struct TreeColors {
    pub ground: Rgba,
    pub link: Rgba,
    pub male: Rgba,
    pub female: Rgba,
}

pub fn tree_colors(cx: &App) -> TreeColors {
    if cx.theme().is_dark() {
        TreeColors { ground: rgb(0x1b1d22), link: rgb(0x6a7180), male: rgb(0x2e3643), female: rgb(0x41323e) }
    } else {
        TreeColors { ground: rgb(0xeceef2), link: rgb(0x949eae), male: rgb(0xe1e7f0), female: rgb(0xf4e6ee) }
    }
}

pub fn install(cx: &mut App) {
    let fonts: [&'static [u8]; 2] =
        [include_bytes!("../fonts/SourceSans3-Regular.ttf"), include_bytes!("../fonts/SourceSans3-Bold.ttf")];
    cx.text_system().add_fonts(fonts.map(Cow::Borrowed).into()).expect("the fonts are valid");
    let [light, dark]: [ThemeConfig; 2] =
        serde_json::from_str(include_str!("theme.json")).expect("theme.json is valid");
    let theme = Theme::global_mut(cx);
    (theme.light_theme, theme.dark_theme) = (Rc::new(light), Rc::new(dark));
    theme.notification.placement = Anchor::BottomCenter; // away from the buttons
}

/// As chosen, else as the system has it
pub fn apply(dark: Option<bool>, cx: &mut App) {
    match dark {
        Some(dark) => Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx),
        None => Theme::sync_system_appearance(None, cx),
    }
}
