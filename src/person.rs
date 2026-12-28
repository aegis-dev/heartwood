//! The panel beside the tree: one person's file, or a text about the whole tree.

use crate::agent::mascot;
use crate::app::{App, Ask, Side, View};
use crate::form::Form;
use crate::project::{self, PEOPLE};
use crate::relatives::Relation;
use crate::tree::{display_name, years};
use crate::{dates, import, note};
use gpui_kit::TestSupportExt;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Sizable, StyledExt};
use gpui_kit::{
    App as Cx, Context, FontWeight, ImageSource, InteractiveElement, IntoElement, ObjectFit, ParentElement, Pixels,
    Role, SharedString, StatefulInteractiveElement, Styled, StyledImage, assets, div, img, prelude::FluentBuilder, px,
};
use std::path::PathBuf;

pub const PANEL_WIDTH: Pixels = px(400.0);

impl App {
    pub fn side_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let person = self.inspected().filter(|_| self.form.is_none() && matches!(self.panel, Side::Person));
        let bar = div()
            .h_flex()
            .justify_end()
            .gap_1()
            .px_3()
            .pt_3()
            .when_some(person, |bar, p| {
                let file = format!("{}.md", p.id);
                let ask = Button::new("ask-claude").ghost().size(px(30.0)).child(mascot(px(18.0)));
                let ask = ask.tooltip("Verify or find relatives with Claude");
                let ask = ask.on_click(cx.listener(|app, _, window, cx| app.show(View::Agent, window, cx)));
                bar.child(ask)
                    .child(Button::new("edit").ghost().label("Edit").on_click(cx.listener(|app, _, window, cx| {
                        let Some(p) = app.inspected().cloned() else { return };
                        app.form = Some(Form::person(&p, &app.note, window, cx));
                        cx.notify();
                    })))
                    .child(Button::new("file").ghost().label("Show file").tooltip(file).on_click(cx.listener(
                        |app, _, window, cx| {
                            let Some(p) = app.inspected() else { return };
                            match project::file(&app.dir(), PEOPLE, &p.id) {
                                Ok(file) => cx.reveal_path(&file),
                                Err(e) => app.report(Err(e), window, cx),
                            }
                        },
                    )))
            })
            .child(Button::new("close-panel").ghost().icon(IconName::Close).tooltip("Close").on_click(cx.listener(
                |app, _, window, cx| {
                    if !app.unsaved(window, cx) {
                        app.close_panel(window, cx);
                    }
                },
            )));
        let content = if let Some(form) = &self.form {
            let title = div().text_size(px(22.0)).font_weight(FontWeight::BOLD).child(match &self.panel {
                _ if !form.is_new() => "Edit person".to_string(),
                Side::Picker(picker) => format!("New {}", picker.relation.name()),
                _ => "New person".to_string(),
            });
            div().v_flex().gap_4().child(title).child(self.edit_form(form, cx)).into_any_element()
        } else if let (Side::Picker(picker), Some(p)) = (&self.panel, self.inspected()) {
            self.picker(picker, p, cx).into_any_element()
        } else if let Some(i) = self.tree.inspecting {
            self.person(i, cx).into_any_element()
        } else if let Side::About(text) = &self.panel {
            self.show_note("about".into(), text, cx).into_any_element()
        } else {
            let problems = self.project.iter().flat_map(|project| project.problems.clone());
            div()
                .v_flex()
                .gap_2()
                .child(div().text_size(px(22.0)).font_weight(FontWeight::BOLD).child("Files that need attention"))
                .children(problems.map(|problem| div().child(problem)))
                .into_any_element()
        };
        // each person starts at the top
        let place = SharedString::from(format!(
            "panel {:?} {} {}",
            self.tree.inspecting,
            self.form.is_some(),
            person.is_some()
        ));
        div().w(PANEL_WIDTH).flex_none().v_flex().border_l_1().border_color(cx.theme().border).child(bar).child(
            div()
                .flex_1()
                .min_h_0()
                .child(div().size_full().px_5().pb_6().pt_2().child(content).overflow_y_scrollbar().id(place)),
        )
    }

    /// The Markdown text of a file. Its pictures come from the folder and never from the internet.
    pub fn show_note(&self, id: String, text: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (dir, app) = (self.dir(), cx.weak_entity());
        let style = TextViewStyle::default()
            .heading_font_size(|level, _| px([21.0, 18.0, 16.0][usize::from(level.clamp(1, 3)) - 1]));
        TextView::markdown(SharedString::from(id), note::standard(text))
            .style(style)
            .selectable(true)
            .image_source(move |name| match project::attachment(&dir, &import::percent_decode(name)) {
                Some(path) => path.into(),
                None => ImageSource::from(PathBuf::new()),
            })
            .on_link_click(move |link, _, window, cx| {
                app.update(cx, |app, cx| app.follow(link, window, cx)).ok();
            })
    }

    fn person(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.people()[i];
        let theme = cx.theme();
        let muted = theme.muted_foreground;

        let initials: String = p.name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect();
        let initials = if initials.is_empty() { "?".into() } else { initials.to_uppercase() };
        let (tint, accent) = (theme.accent, theme.primary);
        let placeholder = move || {
            let letters = div().size_full().flex().items_center().justify_center().rounded_md().bg(tint);
            letters.text_size(px(30.0)).text_color(accent).child(initials.clone()).into_any_element()
        };
        let photo = p.photo.as_ref().and_then(|name| project::attachment(&self.dir(), &import::percent_decode(name)));
        let photo = match photo {
            Some(path) => img(path)
                .size_full()
                .rounded_md()
                .object_fit(ObjectFit::Cover)
                .with_fallback(placeholder)
                .into_any_element(),
            None => placeholder(),
        };
        let change = Button::new("photo").link().label(if p.photo.is_some() { "Change photo" } else { "Add photo" });
        let id = p.id.clone();
        let change = change.on_click(cx.listener(move |app, _, window, cx| {
            let id = id.clone();
            app.choose(Ask::File, window, cx, move |app, file, _, _| app.set_photo(&id, file));
        }));
        let top = div().h_flex().gap_4().child(div().flex_none().w(px(92.0)).h(px(112.0)).child(photo)).child(
            div()
                .flex_1()
                .min_w_0()
                .v_flex()
                .items_start()
                .gap_1()
                .child(
                    div()
                        .text_size(px(23.0))
                        .line_height(px(28.0))
                        .font_weight(FontWeight::BOLD)
                        .child(display_name(p).to_string()),
                )
                .children(p.verified.then(|| {
                    let icon = Icon::new(assets::IconName::BadgeCheck).text_color(theme.primary);
                    div().id("is-verified").test_support().h_flex().gap_1().child(icon).child("Verified")
                }))
                .child(change),
        );

        let line = |date: Option<String>, place: &Option<String>| {
            [date, place.clone()].into_iter().flatten().collect::<Vec<_>>().join(", ")
        };
        let death = p.died.as_deref().map(dates::readable).or_else(|| p.deceased.then(|| "date unknown".into()));
        let facts = [
            ("Married name", p.married_name.clone().unwrap_or_default()),
            ("Born", line(p.born.as_deref().map(dates::readable), &p.birthplace)),
            ("Died", line(death, &p.deathplace)),
        ];
        let facts = facts.into_iter().filter(|(_, text)| !text.is_empty());
        let facts: Vec<_> = facts.map(|(label, text)| fact(label, div().child(text), cx)).collect();

        let kin = self.tree.kin();
        let groups = [
            (Relation::Parent, "Parents", kin.parents(i).to_vec(), kin.parents(i).len() < 2),
            (Relation::Partner, "Partners", kin.partners(i), true),
            (Relation::Child, "Children", kin.children(i), true),
            (Relation::Sibling, "Siblings", kin.siblings(i), !kin.parents(i).is_empty()),
        ];
        let groups = groups.into_iter().filter(|(_, _, group, open)| *open || !group.is_empty());
        let groups = groups.map(|(relation, label, group, open)| {
            let name = relation.name();
            let add = Button::new(SharedString::from(format!("add {name}"))).ghost().small().icon(IconName::Plus);
            let add = add.tooltip(format!("Add a {name}")).on_click(cx.listener(move |app, _, window, cx| {
                app.pick(relation, window, cx);
            }));
            let head = div().h_flex().justify_between().h(px(26.0)).child(div().text_color(muted).child(label));
            let rows = group.into_iter().map(|relative| {
                let p = &self.people()[relative];
                let row = person_row((label, relative), display_name(p).to_string(), years(p), cx)
                    .flex_1()
                    .min_w_0()
                    .on_click(cx.listener(move |app, _, window, cx| app.click_person(relative, window, cx)));
                let unlink = relation.can_end(kin, i, relative).then(|| {
                    let button = Button::new(SharedString::from(format!("unlink {name} {relative}")));
                    let button = button.ghost().small().icon(IconName::Close).text_color(muted);
                    let button =
                        button.tooltip(format!("Not a {name}")).on_click(cx.listener(move |app, _, window, cx| {
                            let outcome = app.unrelate(relation, relative);
                            app.report(outcome, window, cx);
                        }));
                    // seen when it can be used
                    div().opacity(0.0).group_hover("relative", |style| style.opacity(1.0)).child(button)
                });
                div().group("relative").h_flex().child(row).child(div().flex_none().w(px(28.0)).children(unlink))
            });
            // names line up with the text around them
            div().child(head.children(open.then_some(add))).child(div().mx(px(-8.0)).children(rows))
        });
        let groups: Vec<_> = groups.collect();
        div()
            .v_flex()
            .gap_3()
            .child(top)
            .when(!facts.is_empty(), |page| page.child(div().v_flex().gap_1().children(facts)))
            .children(groups)
            .child(self.show_note(format!("note {}", p.id), &self.note, cx))
    }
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
pub fn fact(label: &'static str, content: impl IntoElement, cx: &Cx) -> gpui_kit::Div {
    div()
        .flex()
        .child(div().flex_none().w(px(108.0)).text_color(cx.theme().muted_foreground).child(label))
        .child(div().flex_1().min_w_0().child(content))
}
