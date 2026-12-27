//! The Preferences popup. Everything that can be set belongs here, and takes effect at once.

use crate::settings::{self, Mode, Settings};
use crate::theme::{self, THEMES};
use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, IndexPath, Selectable, StyledExt, ThemeConfig, ThemeMode, WindowExt};
use gpui_kit::{
    AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Render, Rgba, Role,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px,
};

const MODES: [(Mode, &str); 3] = [(Mode::System, "System"), (Mode::Light, "Light"), (Mode::Dark, "Dark")];

pub struct Preferences {
    font: Entity<SelectState<SearchableVec<SharedString>>>,
    _subscription: Subscription,
}

/// Opens over the window, which waits until it is closed
pub fn open(window: &mut Window, cx: &mut gpui_kit::App) {
    if !window.has_active_dialog(cx) {
        let view = cx.new(|cx| Preferences::new(window, cx));
        window.open_dialog(cx, move |dialog, _, _| dialog.title("Preferences").w(px(800.0)).child(view.clone()));
    }
}

fn change(cx: &mut gpui_kit::App, change: impl FnOnce(&mut Settings)) {
    settings::change(cx, change);
    theme::apply(cx);
}

impl Preferences {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = Settings::default().font;
        // names that start with these are not for people
        let mut fonts = cx.text_system().all_font_names();
        fonts.retain(|name| !name.starts_with(['.', '@']) && *name != own);
        fonts.insert(0, own);
        let chosen = fonts.iter().position(|name| *name == cx.global::<Settings>().font);
        let fonts = SearchableVec::new(fonts.into_iter().map(SharedString::from).collect::<Vec<_>>());
        let font = cx.new(|cx| {
            SelectState::new(fonts, chosen.map(|i| IndexPath::default().row(i)), window, cx).searchable(true)
        });
        let subscription = cx.subscribe(&font, |_, _, event, cx| {
            let SelectEvent::Confirm(font) = event;
            if let Some(font) = font {
                change(cx, |settings| settings.font = font.to_string());
            }
        });
        Preferences { font, _subscription: subscription }
    }

    /// A picture of the theme and its name
    fn theme(&self, theme: &'static ThemeConfig, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let settings = cx.global::<Settings>();
        let chosen = theme.name == settings.light || theme.name == settings.dark;
        let colors = &theme.colors;
        let color = |value: &Option<SharedString>| {
            value.as_ref().and_then(|text| Rgba::try_from(text.as_ref()).ok()).unwrap_or_default()
        };
        let line = |width: f32, color: Rgba| div().h(px(5.0)).w(px(width)).rounded_full().bg(color);
        let picture = div()
            .h(px(64.0))
            .overflow_hidden()
            .rounded(px(7.0))
            .border_1()
            .border_color(color(&colors.border))
            .bg(color(&colors.background))
            .flex()
            .child(div().w(px(20.0)).h_full().bg(color(&colors.title_bar)))
            .child(
                div()
                    .flex_1()
                    .v_flex()
                    .justify_center()
                    .gap(px(7.0))
                    .px_3()
                    .child(line(64.0, color(&colors.foreground)))
                    .child(line(92.0, color(&colors.muted_foreground)))
                    .child(line(40.0, color(&colors.primary))),
            );
        let ring = cx.theme().primary;
        div()
            .id(theme.name.clone())
            .role(Role::Button)
            .aria_label(theme.name.clone())
            .test_support()
            .tab_index(0)
            .w(px(184.0))
            .cursor_pointer()
            .child(
                div()
                    .p(px(3.0))
                    .rounded(px(12.0))
                    .border_2()
                    .border_color(if chosen { ring } else { ring.opacity(0.0) })
                    .when(!chosen, |frame| frame.hover(|style| style.border_color(ring.opacity(0.35))))
                    .child(picture),
            )
            .child(
                div()
                    .px(px(7.0))
                    .text_size(px(13.5))
                    .when(!chosen, |name| name.text_color(cx.theme().muted_foreground))
                    .child(theme.name.clone()),
            )
            .on_click(cx.listener(|_, _, _, cx| {
                change(cx, |settings| {
                    let (mode, name) = match theme.mode {
                        ThemeMode::Light => (Mode::Light, &mut settings.light),
                        ThemeMode::Dark => (Mode::Dark, &mut settings.dark),
                    };
                    *name = theme.name.to_string();
                    if settings.mode != Mode::System {
                        settings.mode = mode; // show what was chosen
                    }
                });
            }))
    }
}

impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = cx.global::<Settings>().mode;
        let modes = ButtonGroup::new("mode")
            .children(MODES.map(|(value, label)| Button::new(label).label(label).selected(mode == value)))
            .on_click(cx.listener(|_, chosen: &Vec<usize>, _, cx| {
                if let Some(i) = chosen.first() {
                    change(cx, |settings| settings.mode = MODES[*i].0);
                }
            }));
        let muted = cx.theme().muted_foreground;
        let heading = |label: &'static str| div().font_weight(FontWeight::BOLD).child(label);
        let row = |label: &'static str, hint: &'static str| {
            let text = div().child(heading(label));
            let text = text.child(div().text_size(px(13.5)).text_color(muted).child(hint));
            div().h_flex().justify_between().gap_4().child(text)
        };
        let mut themes = |mode: ThemeMode| {
            let themes = THEMES.iter().filter(|theme| theme.mode == mode).map(|theme| self.theme(theme, cx));
            div().flex().flex_wrap().gap_x_2().gap_y_3().mx(px(-4.0)).children(themes.collect::<Vec<_>>())
        };
        let (light, dark) = (themes(ThemeMode::Light), themes(ThemeMode::Dark));
        let font = Select::new(&self.font).id("font").accessibility_label("Font").search_placeholder("Find a font");
        div()
            .v_flex()
            .gap_5()
            .pt_2()
            .child(row("Colours", "System follows your computer").child(modes))
            .child(row("Font", "For everything in the window").child(div().w(px(240.0)).child(font)))
            .child(div().v_flex().gap_2().child(heading("Light theme")).child(light))
            .child(div().v_flex().gap_2().child(heading("Dark theme")).child(dark))
    }
}
