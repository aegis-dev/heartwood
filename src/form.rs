//! Editing the file of a person or a source.

use crate::app::{App, Outcome};
use crate::project::{self, PEOPLE, Person, SOURCES, Source};
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Selectable, StyledExt, WindowExt};
use gpui_kit::{
    AnyElement, App as Cx, AppContext, Context, Entity, IntoElement, ParentElement, Styled, Window, div,
    prelude::FluentBuilder,
};
use std::collections::BTreeMap;

const SEXES: [(&str, &str); 4] = [("M", "Male"), ("F", "Female"), ("X", "Other"), ("U", "Unknown")];

/// What a property is called in the file and on the screen
type Field = (&'static str, &'static str);

#[derive(Clone, Default, PartialEq)]
struct Values {
    fields: Vec<(&'static str, String)>,
    sex: String,
    deceased: bool,
    body: String,
}

pub struct Form {
    /// `PEOPLE` or `SOURCES`
    folder: &'static str,
    /// None for a file that is still to be made
    id: Option<String>,
    before: Values,
    fields: Vec<(Field, Entity<InputState>)>,
    sex: String,
    deceased: bool,
    body: Entity<TextareaState>,
}

impl Form {
    fn new(folder: &'static str, id: Option<String>, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(10, 24).default_value(note.to_string()));
        let (before, sex) = Default::default();
        Form { folder, id, before, fields: Vec::new(), sex, deceased: false, body }
    }

    fn with(mut self, fields: &[(Field, &Option<String>)], window: &mut Window, cx: &mut Cx) -> Self {
        for (field, value) in fields {
            let value = Option::clone(value).unwrap_or_default();
            self.fields.push((*field, cx.new(|cx| InputState::new(window, cx).default_value(value))));
        }
        self.before = self.now(cx);
        self
    }

    pub fn person(p: &Person, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let mut form = Form::new(PEOPLE, Some(p.id.clone()), note, window, cx);
        (form.sex, form.deceased) = (p.sex.clone().unwrap_or_default(), p.deceased);
        let fields = [
            (("name", "Name"), &Some(p.name.clone())),
            (("married_name", "Married name"), &p.married_name),
            (("born", "Birth date"), &p.born),
            (("birthplace", "Birth place"), &p.birthplace),
            (("died", "Death date"), &p.died),
            (("deathplace", "Death place"), &p.deathplace),
        ];
        form.with(&fields, window, cx)
    }

    /// An empty id makes a new source
    pub fn source(s: &Source, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let id = Some(s.id.clone()).filter(|id| !id.is_empty());
        let fields = [
            (("title", "Title"), &Some(s.title.clone())),
            (("author", "Author"), &s.author),
            (("published", "Published"), &s.published),
            (("repository", "Kept at"), &s.repository),
            (("url", "Web address"), &s.url),
        ];
        let form = Form::new(SOURCES, id, note, window, cx).with(&fields, window, cx);
        form.fields[0].1.update(cx, |title, cx| title.focus(window, cx));
        form
    }

    fn now(&self, cx: &Cx) -> Values {
        let value = |((key, _), field): &(Field, Entity<InputState>)| (*key, field.read(cx).value().to_string());
        Values {
            fields: self.fields.iter().map(value).collect(),
            sex: self.sex.clone(),
            deceased: self.deceased,
            body: self.body.read(cx).value().to_string(),
        }
    }

    pub fn is_new(&self) -> bool {
        self.id.is_none()
    }

    pub fn edited(&self, cx: &Cx) -> bool {
        self.now(cx) != self.before
    }
}

/// Only what was edited, so that changes made to the file by others stay
fn changes(before: &Values, now: &Values) -> BTreeMap<String, Option<String>> {
    let mut changes = BTreeMap::new();
    for ((_, old), (key, new)) in before.fields.iter().zip(&now.fields) {
        // an empty name means "unknown"; without the property the file name would be shown
        let value = Some(new.trim().to_string()).filter(|v| !v.is_empty() || *key == "name");
        if old != new {
            changes.insert(key.to_string(), value);
        }
    }
    if now.sex != before.sex {
        changes.insert("sex".into(), Some(now.sex.clone()).filter(|sex| !sex.is_empty()));
    }
    if changes.contains_key("died") || now.deceased != before.deceased {
        let dated = now.fields.iter().any(|(key, value)| *key == "died" && !value.trim().is_empty()); // says enough
        changes.insert("deceased".into(), (now.deceased && !dated).then(|| "true".into()));
    }
    changes
}

impl App {
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let Some(form) = &self.form else { return Ok(()) };
        let now = form.now(cx);
        let id = match &form.id {
            Some(id) => id.clone(),
            None => {
                let title = now.fields[0].1.trim();
                if title.is_empty() {
                    return Err("Give the source a title first.".into());
                }
                let id = project::create(&self.dir(), form.folder, title)?;
                self.source = Some(id.clone());
                id
            }
        };
        let body = (now.body != form.before.body).then_some(now.body.as_str());
        project::save(&project::file(&self.dir(), form.folder, &id)?, &changes(&form.before, &now), body)?;
        self.form = None;
        self.focus.focus(window, cx);
        self.reload()
    }

    pub fn edit_form(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let row = |label: &'static str, field: AnyElement| {
            div().v_flex().gap_1().child(div().text_color(muted).child(label)).child(field)
        };
        let fields = form
            .fields
            .iter()
            .map(|((key, label), field)| row(label, Input::new(field).id(*key).aria_label(*label).into_any_element()));
        let sexes = ButtonGroup::new("sex")
            .children(SEXES.map(|(code, label)| Button::new(code).label(label).selected(form.sex == code)));
        let sexes = sexes.on_click(cx.listener(|app, chosen: &Vec<usize>, _, cx| {
            if let (Some(form), Some(i)) = (&mut app.form, chosen.first()) {
                let code = SEXES[*i].0;
                form.sex = if form.sex == code { String::new() } else { code.into() }; // a second click clears it
                cx.notify();
            }
        }));
        let deceased = Checkbox::new("deceased").label("Deceased").checked(form.deceased);
        let deceased = deceased.on_click(cx.listener(|app, checked, _, cx| {
            if let Some(form) = &mut app.form {
                form.deceased = *checked;
                cx.notify();
            }
        }));
        let save = Button::new("save").primary().label("Save").on_click(cx.listener(|app, _, window, cx| {
            let outcome = app.save(window, cx);
            if outcome.is_ok() {
                window.push_notification(Notification::success("Saved"), cx);
            }
            app.report(outcome, window, cx);
        }));
        let cancel = Button::new("cancel").label("Cancel").on_click(cx.listener(|app, _, window, cx| {
            app.form = None;
            app.focus.focus(window, cx);
            let outcome = app.reload(); // the files may have changed meanwhile
            app.report(outcome, window, cx);
        }));
        div()
            .v_flex()
            .gap_3()
            .children(fields)
            .when(form.folder == PEOPLE, |page| page.child(row("Sex", sexes.into_any_element())).child(deceased))
            .child(row("Notes (Markdown)", Textarea::new(&form.body).aria_label("Notes").into_any_element()))
            .child(div().h_flex().gap_2().pt_2().child(save).child(cancel))
    }
}
