//! Colours and fonts. `themes.json` colours the controls, and the tree's own colours are mixed from them.

use crate::settings::{Mode, Settings};
use gpui_kit::component::{ActiveTheme, Theme, ThemeConfig, ThemeMode};
use gpui_kit::{Anchor, App, Hsla, Rgba};
use std::borrow::Cow;
use std::rc::Rc;
use std::sync::LazyLock;

/// Light ones first, each kind with Heartwood's own at the start
pub static THEMES: LazyLock<Vec<ThemeConfig>> =
    LazyLock::new(|| serde_json::from_str(include_str!("themes.json")).expect("themes.json is valid"));

pub struct TreeColors {
    pub band: Rgba,
    pub border: Rgba,
    pub link: Rgba,
    pub male: Rgba,
    pub female: Rgba,
}

pub fn mix(ground: Hsla, color: Hsla, amount: f32) -> Rgba {
    let (a, b) = (Rgba::from(ground), Rgba::from(color));
    let part = |a: f32, b: f32| a + (b - a) * amount;
    Rgba { r: part(a.r, b.r), g: part(a.g, b.g), b: part(a.b, b.b), a: 1.0 }
}

pub fn tree_colors(cx: &App) -> TreeColors {
    let theme = cx.theme();
    let ground = theme.background;
    TreeColors {
        band: mix(ground, theme.foreground, 0.035),
        border: mix(ground, theme.foreground, 0.2),
        link: mix(ground, theme.foreground, 0.35),
        male: mix(ground, theme.blue, 0.12),
        female: mix(ground, theme.magenta, 0.12),
    }
}

pub fn install(cx: &mut App) {
    let fonts: [&'static [u8]; 2] =
        [include_bytes!("../fonts/SourceSans3-Regular.ttf"), include_bytes!("../fonts/SourceSans3-Bold.ttf")];
    cx.text_system().add_fonts(fonts.map(Cow::Borrowed).into()).expect("the fonts are valid");
    Theme::global_mut(cx).notification.placement = Anchor::BottomCenter; // away from the buttons
    apply(cx);
}

/// Shows what the settings say
pub fn apply(cx: &mut App) {
    let settings = cx.global::<Settings>().clone();
    let find = |mode: ThemeMode, name: &str| {
        let mut themes = THEMES.iter().filter(|theme| theme.mode == mode);
        let theme = themes.clone().find(|theme| theme.name == name).or_else(|| themes.next());
        let mut theme = theme.expect("there is one of each").clone();
        (theme.font_family, theme.font_size) = (Some(settings.font.clone().into()), Some(15.0));
        Rc::new(theme)
    };
    let (light, dark) = (find(ThemeMode::Light, &settings.light), find(ThemeMode::Dark, &settings.dark));
    let theme = Theme::global_mut(cx);
    (theme.light_theme, theme.dark_theme) = (light, dark);
    match settings.mode {
        Mode::System => Theme::sync_system_appearance(None, cx),
        Mode::Light => Theme::change(ThemeMode::Light, None, cx),
        Mode::Dark => Theme::change(ThemeMode::Dark, None, cx),
    }
}
