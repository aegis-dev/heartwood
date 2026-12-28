//! The pieces that views are made of, so that they look the same everywhere.

use crate::app::App;
use crate::project;
use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{ActiveTheme, StyledExt};
use gpui_kit::{
    App as Cx, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};

/// At the top of a page or panel
pub fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(23.0)).line_height(px(29.0)).font_weight(FontWeight::BOLD).child(text.into())
}

/// Over a part of a page
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().text_size(px(17.0)).font_weight(FontWeight::BOLD).child(text.into())
}

/// An explanation in small, quiet letters
pub fn small(text: impl Into<SharedString>, cx: &Cx) -> Div {
    div().text_size(px(13.5)).text_color(cx.theme().muted_foreground).child(text.into())
}

/// A frame around what belongs together
pub fn card(cx: &Cx) -> Div {
    div().v_flex().gap_2().p_4().rounded_lg().border_1().border_color(cx.theme().border)
}

/// What can be set on the left, and the control for it on the right
pub fn row(label: &'static str, hint: &'static str, control: impl IntoElement, cx: &Cx) -> Div {
    div()
        .h_flex()
        .justify_between()
        .gap_4()
        .child(div().flex_1().min_w_0().child(label).child(small(hint, cx)))
        .child(div().flex_none().child(control))
}

/// "1 person", "2 people"
pub fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// A name with years on the right, as wide as there is room
pub fn person_row<I: Into<gpui_kit::ElementId>>(
    id: I,
    name: String,
    years: String,
    cx: &Cx,
) -> impl StatefulInteractiveElement + Styled + IntoElement + use<I> {
    let theme = cx.theme();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.clone())
        .test_support()
        .tab_index(0)
        .h_flex()
        .gap_2()
        .px_2()
        .py(px(3.0))
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(theme.accent))
        .focus_visible(|style| style.bg(theme.accent))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(div().flex_none().text_size(px(13.5)).text_color(theme.muted_foreground).child(years))
}

/// A label and what is known
pub fn fact(label: &'static str, content: impl IntoElement, cx: &Cx) -> Div {
    div()
        .flex()
        .child(div().flex_none().w(px(108.0)).text_color(cx.theme().muted_foreground).child(label))
        .child(div().flex_1().min_w_0().child(content))
}

impl App {
    /// Shows the file of a person, a source or a resource in its folder
    pub fn file_button(&self, folder: &'static str, id: &str, cx: &mut Context<Self>) -> Button {
        let id = id.to_string();
        let button = Button::new("file").ghost().label("Show file").tooltip(format!("{id}.md"));
        button.on_click(cx.listener(move |app, _, window, cx| match project::file(&app.dir(), folder, &id) {
            Ok(file) => cx.reveal_path(&file),
            Err(e) => app.report(Err(e), window, cx),
        }))
    }
}
