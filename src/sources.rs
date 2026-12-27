//! The sources of the tree: a list on the left, one of them on the right.

use crate::app::{App, Ask, Outcome};
use crate::form::Form;
use crate::import;
use crate::person::{fact, person_row};
use crate::project::{self, IMAGE_TYPES, SOURCES, Source};
use crate::tree::{display_name, years};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, IconName, StyledExt};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder, px, uniform_list,
};
use std::collections::BTreeMap;
use std::path::Path;

fn count(number: usize, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

impl App {
    fn sources(&self) -> &[Source] {
        self.project.as_ref().map_or(&[], |p| &p.sources)
    }

    fn chosen_source(&self) -> Option<&Source> {
        self.sources().iter().find(|s| Some(&s.id) == self.source.as_ref())
    }

    fn new_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            self.form = Some(Form::source(&Source::default(), "", window, cx));
            cx.notify();
        }
    }

    fn attach(&mut self, id: &str, file: &Path) -> Outcome {
        let attached = import::add_file(&self.dir(), id, file)?;
        let path = project::file(&self.dir(), SOURCES, id)?;
        project::save(&path, &BTreeMap::from([("file".into(), Some(attached))]), None)?;
        self.reload()
    }

    pub fn sources_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let content = if let Some(form) = &self.form {
            let title = if form.is_new() { "New source" } else { "Edit source" };
            let title = div().text_size(px(23.0)).font_weight(FontWeight::BOLD).child(title);
            div().v_flex().gap_4().child(title).child(self.edit_form(form, cx)).into_any_element()
        } else if let Some(source) = self.chosen_source() {
            self.source(source, cx).into_any_element()
        } else {
            let text = if self.sources().is_empty() {
                "Registers, books, letters and websites that say where something is known from. Each is a Markdown \
                 file in the folder \"sources\"."
            } else {
                "Choose a source to read it and to see whose files refer to it."
            };
            let text = div().text_color(theme.muted_foreground).child(text);
            div()
                .v_flex()
                .items_start()
                .gap_3()
                .child(div().text_size(px(23.0)).font_weight(FontWeight::BOLD).child("Sources"))
                .child(text)
                .child(
                    Button::new("first-source")
                        .label("New source")
                        .icon(IconName::Plus)
                        .on_click(cx.listener(|app, _, window, cx| app.new_source(window, cx))),
                )
                .into_any_element()
        };
        // each source starts at the top
        let place = SharedString::from(format!("source {:?} {}", self.source, self.form.is_some()));
        let page = div().w_full().max_w(px(760.0)).mx_auto().px_8().py_6().child(content);
        div().size_full().flex().child(self.source_list(cx)).child(
            div().flex_1().min_w_0().h_full().child(div().size_full().child(page).overflow_y_scrollbar().id(place)),
        )
    }

    fn source_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let add = Button::new("new-source").ghost().icon(IconName::Plus).tooltip("New source");
        let add = add.on_click(cx.listener(|app, _, window, cx| app.new_source(window, cx)));
        let total = self.sources().len();
        let rows = cx.processor(|app: &mut App, range: std::ops::Range<usize>, _, cx| {
            range.map(|i| app.source_row(&app.sources()[i], cx)).collect::<Vec<_>>()
        });
        div()
            .w(px(290.0))
            .flex_none()
            .h_full()
            .v_flex()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .pl_4()
                    .pr_2()
                    .py_2()
                    .child(div().text_color(theme.muted_foreground).child(count(total, "source", "sources")))
                    .child(add),
            )
            .child(uniform_list("sources", total, rows).flex_1().min_h_0())
    }

    fn source_row(&self, source: &Source, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (accent, id) = (theme.accent, source.id.clone());
        let about = [source.author.clone(), Some(count(source.cited_by.len(), "person", "people"))];
        let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let row = div()
            .id(SharedString::from(format!("source {id}")))
            .role(Role::Button)
            .aria_label(source.title.clone())
            .tab_index(0)
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|style| style.bg(accent.opacity(0.6)))
            .focus_visible(|style| style.bg(accent))
            .when(self.source.as_ref() == Some(&id), |row| row.bg(accent))
            .child(div().truncate().child(source.title.clone()))
            .child(div().truncate().text_size(px(13.0)).text_color(theme.muted_foreground).child(about))
            .on_click(cx.listener(move |app, _, window, cx| app.click_source(&id, window, cx)));
        div().w_full().px_2().pb(px(2.0)).child(row).into_any_element()
    }

    fn source(&self, source: &Source, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let id = source.id.clone();
        let buttons = div()
            .h_flex()
            .gap_1()
            .ml(px(-10.0))
            .child(Button::new("edit").ghost().label("Edit").on_click(cx.listener(|app, _, window, cx| {
                let Some(source) = app.chosen_source().cloned() else { return };
                app.form = Some(Form::source(&source, &app.source_note, window, cx));
                cx.notify();
            })))
            .child(
                Button::new("attach")
                    .ghost()
                    .label(if source.file.is_some() { "Replace attachment" } else { "Attach a file" })
                    .on_click(cx.listener(move |app, _, window, cx| {
                        let id = id.clone();
                        app.choose(Ask::File, window, cx, move |app, file, _, _| app.attach(&id, file));
                    })),
            );
        let id = source.id.clone();
        let buttons = buttons.child(Button::new("file").ghost().label("Show file").on_click(cx.listener(
            move |app, _, window, cx| match project::file(&app.dir(), SOURCES, &id) {
                Ok(file) => cx.reveal_path(&file),
                Err(e) => app.report(Err(e), window, cx),
            },
        )));

        let texts = [("Author", &source.author), ("Published", &source.published), ("Kept at", &source.repository)];
        let texts = texts.into_iter().filter_map(|(label, text)| Some(fact(label, div().child(text.clone()?), cx)));
        let mut facts: Vec<_> = texts.collect();
        if let Some(url) = source.url.clone() {
            let label = div().w_full().truncate().child(url.clone());
            let link = div().id("url").cursor_pointer().text_color(cx.theme().link).child(label);
            let link = link.on_click(cx.listener(move |app, _, window, cx| app.follow(&url, window, cx)));
            facts.push(fact("Web address", link, cx));
        }

        let attached = source.file.as_ref().and_then(|name| {
            let name = import::percent_decode(name);
            let path = project::attachment(&self.dir(), &name)?;
            let picture = path
                .extension()
                .is_some_and(|ext| IMAGE_TYPES.contains(&ext.to_string_lossy().to_lowercase().as_str()));
            // shown in its folder and never started: files can come from other people
            let show = path.clone();
            let link = div().id("attached").cursor_pointer().text_color(cx.theme().link).child(name);
            facts.push(fact("Attachment", link.on_click(move |_, _, cx| cx.reveal_path(&show)), cx));
            picture.then(|| img(path).max_w_full().max_h(px(420.0)).rounded_md().object_fit(ObjectFit::Contain))
        });

        let people = source.cited_by.iter().map(|&i| {
            let p = &self.people()[i];
            person_row(("cited", i), display_name(p).to_string(), years(p), cx)
                .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx)))
        });
        let people: Vec<_> = people.collect();
        let cited = if people.is_empty() {
            format!("No one's file refers to it yet. To cite it, write [[{}]] in a person's notes.", source.id)
        } else {
            "Cited by".into()
        };
        div()
            .v_flex()
            .gap_4()
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(25.0))
                            .line_height(px(31.0))
                            .font_weight(FontWeight::BOLD)
                            .child(source.title.clone()),
                    )
                    .child(buttons),
            )
            .when(!facts.is_empty(), |page| page.child(div().v_flex().gap_1().children(facts)))
            .children(attached)
            .child(self.show_note(format!("source note {}", source.id), &self.source_note, cx))
            .child(
                div()
                    .child(div().text_color(muted).child(cited))
                    .child(div().mx(px(-8.0)).max_w(px(420.0)).children(people)),
            )
    }
}
