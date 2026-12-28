//! Resources, where records can be searched, and sources, which say where something is known from: a list on the left,
//! one of them on the right.

use crate::app::{App, Ask, Outcome, View};
use crate::form::Form;
use crate::person::{fact, person_row};
use crate::project::{self, IMAGE_TYPES, RESOURCES, Resource, SOURCES, Source};
use crate::tree::{display_name, years};
use crate::{import, web};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{ActiveTheme, IconName, StyledExt};
use gpui_kit::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder, px, relative,
    uniform_list,
};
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

    pub fn resources(&self) -> &[Resource] {
        self.project.as_ref().map_or(&[], |p| &p.resources)
    }

    fn chosen_resource(&self) -> Option<&Resource> {
        self.resources().iter().find(|r| Some(&r.id) == self.source.as_ref())
    }

    /// The folder that has the file of a source or a resource
    pub fn folder_of(&self, id: &str) -> Option<&'static str> {
        if self.sources().iter().any(|s| s.id == id) {
            return Some(SOURCES);
        }
        self.resources().iter().any(|r| r.id == id).then_some(RESOURCES)
    }

    pub fn new_resource(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            self.view = View::Sources;
            self.form = Some(Form::resource(&Resource::default(), "", window, cx));
            cx.notify();
        }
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
        project::save(&path, &vec![("file", Some(attached))], None)?;
        self.reload()
    }

    pub fn sources_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let content = if let Some(form) = &self.form {
            let title = match (form.is_new(), form.is_resource()) {
                (true, false) => "New source",
                (true, true) => "New resource",
                (false, false) => "Edit source",
                (false, true) => "Edit resource",
            };
            let title = div().text_size(px(23.0)).font_weight(FontWeight::BOLD).child(title);
            div().v_flex().gap_4().child(title).child(self.edit_form(form, cx)).into_any_element()
        } else if let Some(source) = self.chosen_source() {
            self.source(source, cx).into_any_element()
        } else if let Some(resource) = self.chosen_resource() {
            self.resource(resource, cx).into_any_element()
        } else {
            let part = |title: &'static str, text: &'static str, button: Button| {
                let text = div().text_color(theme.muted_foreground).child(text);
                let title = div().text_size(px(19.0)).font_weight(FontWeight::BOLD).child(title);
                div().v_flex().items_start().gap_2().child(title).child(text).child(button)
            };
            let resource = Button::new("first-resource").label("New resource").icon(IconName::Plus);
            let source = Button::new("first-source").label("New source").icon(IconName::Plus);
            div()
                .v_flex()
                .gap_8()
                .child(part(
                    "Resources",
                    "Where to search for what is not known yet: indexes of births and marriages, death records, photos \
                     of graves, archives. Claude opens only the websites that are listed here.",
                    resource.on_click(cx.listener(|app, _, window, cx| app.new_resource(window, cx))),
                ))
                .child(part(
                    "Cited sources",
                    "What the tree already rests on: a register, a book, a letter. People's files link to them.",
                    source.on_click(cx.listener(|app, _, window, cx| app.new_source(window, cx))),
                ))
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
        let (muted, border) = (theme.muted_foreground, theme.border);
        let head = |title: String, add: Button| {
            let title = div().text_color(muted).child(title);
            div().flex_none().h_flex().justify_between().pl_4().pr_2().py_2().child(title).child(add)
        };
        let add_resource = Button::new("new-resource").ghost().icon(IconName::Plus).tooltip("New resource");
        let add_resource = add_resource.on_click(cx.listener(|app, _, window, cx| app.new_resource(window, cx)));
        let add_source = Button::new("new-source").ghost().icon(IconName::Plus).tooltip("New source");
        let add_source = add_source.on_click(cx.listener(|app, _, window, cx| app.new_source(window, cx)));
        let (resources, total) = (self.resources(), self.sources().len());
        let resource_rows = resources.iter().map(|r| {
            let about = r.covers.clone().unwrap_or_else(|| "not said what it has".into());
            self.row(r.id.clone(), r.title.clone(), about, cx)
        });
        let resource_rows: Vec<_> = resource_rows.collect();
        let rows = cx.processor(|app: &mut App, range: std::ops::Range<usize>, _, cx| {
            let row = |i: usize| {
                let s = &app.sources()[i];
                let about = [s.author.clone(), Some(count(s.cited_by.len(), "person", "people"))];
                let about = about.into_iter().flatten().collect::<Vec<_>>().join(" · ");
                app.row(s.id.clone(), s.title.clone(), about, cx)
            };
            range.map(row).collect::<Vec<_>>()
        });
        div()
            .w(px(290.0))
            .flex_none()
            .h_full()
            .v_flex()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(border)
            .child(head(count(resources.len(), "resource", "resources"), add_resource))
            .child(div().id("resources").flex_none().max_h(relative(0.45)).overflow_y_scroll().children(resource_rows))
            .child(div().mt_2().border_t_1().border_color(border))
            .child(head(count(total, "cited source", "cited sources"), add_source))
            .child(uniform_list("sources", total, rows).flex_1().min_h_0())
    }

    fn row(&self, id: String, title: String, about: String, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let accent = theme.accent;
        let row = div()
            .id(SharedString::from(format!("source {id}")))
            .role(Role::Button)
            .aria_label(title.clone())
            .tab_index(0)
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .hover(|style| style.bg(accent.opacity(0.6)))
            .focus_visible(|style| style.bg(accent))
            .when(self.source.as_ref() == Some(&id), |row| row.bg(accent))
            .child(div().truncate().child(title))
            .child(div().truncate().text_size(px(13.0)).text_color(theme.muted_foreground).child(about))
            .on_click(cx.listener(move |app, _, window, cx| app.click_source(&id, window, cx)));
        div().w_full().px_2().pb(px(2.0)).child(row).into_any_element()
    }

    fn resource(&self, resource: &Resource, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let edit = Button::new("edit").ghost().label("Edit").on_click(cx.listener(|app, _, window, cx| {
            let Some(resource) = app.chosen_resource().cloned() else { return };
            app.form = Some(Form::resource(&resource, &app.source_note, window, cx));
            cx.notify();
        }));
        let id = resource.id.clone();
        let file = Button::new("file").ghost().label("Show file").on_click(cx.listener(move |app, _, window, cx| {
            match project::file(&app.dir(), RESOURCES, &id) {
                Ok(file) => cx.reveal_path(&file),
                Err(e) => app.report(Err(e), window, cx),
            }
        }));
        let mut facts = Vec::new();
        if let Some(url) = &resource.url {
            facts.push(self.address(url.clone(), cx));
        }
        if let Some(covers) = &resource.covers {
            facts.push(fact("Covers", div().child(covers.clone()), cx));
        }
        let by_hand = resource.login || resource.url.as_deref().is_some_and(web::by_hand);
        let who = if by_hand {
            "Only you can open it. Claude will say what to look for there, and can read what you download."
        } else {
            "Claude can open its pages, slowly and as the site allows it."
        };
        facts.push(fact("Claude", div().child(who), cx));
        let title = div().text_size(px(25.0)).line_height(px(31.0)).font_weight(FontWeight::BOLD);
        div()
            .v_flex()
            .gap_4()
            .child(
                div()
                    .v_flex()
                    .gap_1()
                    .child(title.child(resource.title.clone()))
                    .child(div().h_flex().gap_1().ml(px(-10.0)).child(edit).child(file)),
            )
            .child(div().v_flex().gap_1().children(facts))
            .child(self.show_note(format!("resource note {}", resource.id), &self.source_note, cx))
    }

    fn address(&self, url: String, cx: &mut Context<Self>) -> gpui_kit::Div {
        let label = div().w_full().truncate().child(url.clone());
        let link = div().id("url").cursor_pointer().text_color(cx.theme().link).child(label);
        fact("Web address", link.on_click(cx.listener(move |app, _, window, cx| app.follow(&url, window, cx))), cx)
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
            facts.push(self.address(url, cx));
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
