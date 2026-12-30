//! What the user is told once on this computer, before an AI learns about the people in their trees.

use crate::app::App;
use crate::parts::heading;
use crate::settings::{self, Settings};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, StyledExt, WindowExt};
use gpui_kit::{Context, Div, ParentElement, Styled, Window, div, px};

const TEXTS: [&str; 2] = [
    "An AI app that you connect to Heartwood sees everyone in your trees, living people included, and may look up \
     personal information about them while it does research.",
    "What it reads is sent to the company that runs it. If you do not want that, do not connect one: Heartwood works \
     without it, and sends nothing by itself.",
];

pub fn notice(in_dialog: bool, cx: &gpui_kit::App) -> Div {
    let go_on = Button::new("continue").primary().label("Continue").on_click(move |_, window, cx| {
        settings::change(cx, |settings| settings.told_about_ai = true);
        if in_dialog {
            window.close_dialog(cx);
        }
        window.refresh();
    });
    let muted = cx.theme().muted_foreground;
    div()
        .v_flex()
        .gap_3()
        .child(heading("The AI sees personal information"))
        .children(TEXTS.map(|text| div().text_color(muted).child(text)))
        .child(div().flex().pt_1().child(go_on))
}

impl App {
    /// If the user has not seen it yet
    pub fn show_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() && !cx.global::<Settings>().told_about_ai && !window.has_active_dialog(cx) {
            window.open_dialog(cx, |dialog, _, cx| dialog.p_0().w(px(560.0)).child(notice(true, cx).px_6().py_5()));
        }
    }
}
