//! Editing the file of a person, a source or a resource.

use crate::app::{App, Outcome};
use crate::dates::today;
use crate::gedcom::clean;
use crate::project::{self, Changes, EVIDENCE, PEOPLE, Person, RESOURCES, Resource, SOURCES, Source};
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Enter, Escape, Input, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Selectable, StyledExt, WindowExt};
use gpui_kit::{
    AnyElement, App as Cx, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, prelude::FluentBuilder,
};
use std::path::Path;

const SEXES: [(&str, &str); 4] = [("M", "Male"), ("F", "Female"), ("X", "Other"), ("U", "Unknown")];

/// What a resource can have
pub const COVERS: [(&str, &str); 6] = [
    ("births", "Births"),
    ("marriages", "Marriages"),
    ("deaths", "Deaths"),
    ("graves", "Graves"),
    ("lists", "Lists"),
    ("other", "Other"),
];

/// What a property is called in the file and on the screen
type Field = (&'static str, &'static str);

#[derive(Clone, Default, PartialEq)]
struct Values {
    fields: Vec<(&'static str, String)>,
    sex: String,
    deceased: bool,
    verified: bool,
    covers: String,
    login: bool,
    body: String,
}

pub struct Form {
    /// `PEOPLE`, `SOURCES` or `RESOURCES`
    folder: &'static str,
    /// None for a file that is still to be made
    id: Option<String>,
    before: Values,
    /// The text of the file when editing began
    note: String,
    fields: Vec<(Field, Entity<InputState>)>,
    sex: String,
    deceased: bool,
    verified: bool,
    covers: String,
    login: bool,
    pub body: Entity<TextareaState>,
}

impl Form {
    fn new(folder: &'static str, id: Option<String>, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 24).default_value(note.to_string()));
        let (before, sex, covers) = Default::default();
        let (deceased, verified, login) = Default::default();
        let (id, note, fields) = (id, note.to_string(), Vec::new());
        Form { folder, id, before, note, fields, sex, deceased, verified, covers, login, body }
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
        form.sex = p.sex.clone().unwrap_or_default();
        (form.deceased, form.verified) = (p.deceased, p.verified);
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

    pub fn new_person(name: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let mut form = Form::person(&Person::default(), "", window, cx);
        form.id = None;
        form.fields[0].1.update(cx, |field, cx| {
            field.set_value(name.to_string(), window, cx);
            field.focus(window, cx);
        });
        form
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

    /// An empty id makes a new resource
    pub fn resource(r: &Resource, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let id = Some(r.id.clone()).filter(|id| !id.is_empty());
        let fields = [(("title", "Title"), &Some(r.title.clone())), (("url", "Web address"), &r.url)];
        let mut form = Form::new(RESOURCES, id, note, window, cx);
        (form.covers, form.login) = (r.covers.clone().unwrap_or_default(), r.login);
        let form = form.with(&fields, window, cx);
        form.fields[0].1.update(cx, |title, cx| title.focus(window, cx));
        form
    }

    fn now(&self, cx: &Cx) -> Values {
        let value = |((key, _), field): &(Field, Entity<InputState>)| (*key, field.read(cx).value().to_string());
        Values {
            fields: self.fields.iter().map(value).collect(),
            sex: self.sex.clone(),
            deceased: self.deceased,
            verified: self.verified,
            covers: self.covers.clone(),
            login: self.login,
            body: self.body.read(cx).value().to_string(),
        }
    }

    /// What another program has written since editing began into properties that were edited here too. It is
    /// told once: from then on it counts as known, so saving again writes what was typed.
    fn conflicts(&mut self, path: &Path, now: &Values) -> Result<Vec<String>, String> {
        let mut conflicts = Vec::new();
        let labels = self.fields.iter().map(|((_, label), _)| *label).chain(["Sex"]);
        let before = self.before.fields.iter_mut().map(|(key, value)| (*key, value));
        let before = before.chain([("sex", &mut self.before.sex)]);
        let now = now.fields.iter().map(|(_, value)| value).chain([&now.sex]);
        for ((label, (key, old)), new) in labels.zip(before).zip(now) {
            if new == old {
                continue;
            }
            let theirs = project::value(path, key)?;
            // a text box has no line breaks
            if clean(&theirs) != clean(old) && clean(&theirs) != clean(new) {
                conflicts.push(match theirs.as_str() {
                    "" => format!("removed \"{label}\""),
                    _ => format!("changed \"{label}\" to \"{theirs}\""),
                });
                *old = theirs;
            }
        }
        Ok(conflicts)
    }

    pub fn is_resource(&self) -> bool {
        self.folder == RESOURCES
    }

    pub fn is_new(&self) -> bool {
        self.id.is_none()
    }

    pub fn edited(&self, cx: &Cx) -> bool {
        self.now(cx) != self.before
    }
}

/// Only what was edited, so that changes made to the file by others stay
fn changes(before: &Values, now: &Values) -> Changes {
    let mut changes = Changes::new();
    for ((_, old), (key, new)) in before.fields.iter().zip(&now.fields) {
        // an empty name means "unknown"; without the property the file name would be shown
        let value = Some(new.trim().to_string()).filter(|v| !v.is_empty() || *key == "name");
        if old != new {
            changes.push((key, value));
        }
    }
    if now.sex != before.sex {
        changes.push(("sex", Some(now.sex.clone()).filter(|sex| !sex.is_empty())));
    }
    if changes.iter().any(|(key, _)| *key == "died") || now.deceased != before.deceased {
        let dated = now.fields.iter().any(|(key, value)| *key == "died" && !value.trim().is_empty()); // says enough
        changes.push(("deceased", (now.deceased && !dated).then(|| "true".into())));
    }
    if now.verified != before.verified {
        changes.push(("verified", now.verified.then(today)));
    }
    if now.covers != before.covers {
        changes.push(("covers", Some(now.covers.clone()).filter(|covers| !covers.is_empty())));
    }
    if now.login != before.login {
        changes.push(("login", now.login.then(|| "true".into())));
    }
    changes
}

impl App {
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let dir = self.dir();
        let Some(form) = &mut self.form else { return Ok(()) };
        let now = form.now(cx);
        let sources = self.project.as_ref().map_or(&[][..], |project| &project.sources);
        if now.verified && !form.before.verified && !project::has_evidence(&now.body, sources) {
            return Err(format!(
                "A verified person needs evidence. Put a line \"{EVIDENCE}\" in the notes and under it a link to a \
                 source, such as [[Name of the source]]."
            ));
        }
        let id = match &form.id {
            Some(id) => id.clone(),
            None => {
                let title = now.fields[0].1.trim();
                match form.folder {
                    PEOPLE if title.is_empty() => return Err("Give the person a name first.".into()),
                    _ if title.is_empty() => return Err("Give it a title first.".into()),
                    _ => project::create(&dir, form.folder, title)?,
                }
            }
        };
        let body = (now.body != form.before.body).then_some(now.body.as_str());
        let path = project::file(&dir, form.folder, &id)?;
        if body.is_some() && project::note(&path)? != form.note {
            return Err("Another program has changed these notes since you began. Copy your text, cancel, and \
                        edit them again."
                .into());
        }
        let conflicts = if form.is_new() { Vec::new() } else { form.conflicts(&path, &now)? };
        if !conflicts.is_empty() {
            return Err(format!(
                "Another program has {} since you began. Save again to write yours instead.",
                conflicts.join(" and ")
            ));
        }
        project::save(&path, &changes(&form.before, &now), body)?;
        let (new, folder) = (form.is_new(), form.folder);
        self.form = None;
        self.focus.focus(window, cx);
        if new && folder != PEOPLE {
            self.source = Some(id.clone());
        }
        self.reload()?;
        if new && folder == PEOPLE { self.place_person(&id) } else { Ok(()) }
    }

    fn save_and_tell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_verified = self.inspected().is_some_and(|p| p.verified);
        let kept = self.form.as_ref().is_some_and(|form| form.verified);
        let outcome = self.save(window, cx);
        if outcome.is_ok() {
            let unverified = was_verified && kept && self.inspected().is_some_and(|p| !p.verified);
            let text =
                if unverified { "Saved. No longer verified, as the name or the birth changed." } else { "Saved" };
            window.push_notification(Notification::success(text), cx);
        }
        self.report(outcome, window, cx);
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.focus.focus(window, cx);
        let outcome = self.reload(); // the files may have changed meanwhile
        self.report(outcome, window, cx);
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
        let check = |id: &'static str, label: &'static str, on: bool, set: fn(&mut Form, bool)| {
            Checkbox::new(id).label(label).checked(on).on_click(cx.listener(move |app, checked, _, cx| {
                if let Some(form) = &mut app.form {
                    set(form, *checked);
                    cx.notify();
                }
            }))
        };
        let deceased = check("deceased", "Deceased", form.deceased, |form, on| form.deceased = on);
        let verified = check("verified", "Verified", form.verified, |form, on| form.verified = on);
        let login = check("login", "It needs my account", form.login, |form, on| form.login = on);
        let covers = ButtonGroup::new("covers").multiple(true).children(COVERS.map(|(name, label)| {
            Button::new(name).label(label).selected(form.covers.split(", ").any(|covered| covered == name))
        }));
        let covers = covers.on_click(cx.listener(|app, chosen: &Vec<usize>, _, cx| {
            if let Some(form) = &mut app.form {
                // what was written by hand stays
                let own = form.covers.split(", ").filter(|name| !COVERS.iter().any(|(known, _)| known == name));
                let own = own.filter(|name| !name.is_empty());
                let chosen = (0..COVERS.len()).filter(|i| chosen.contains(i));
                form.covers = chosen.map(|i| COVERS[i].0).chain(own).map(String::from).collect::<Vec<_>>().join(", ");
                cx.notify();
            }
        }));
        let notes =
            if form.folder == RESOURCES { "What it has and how to search it (Markdown)" } else { "Notes (Markdown)" };
        let save = Button::new("save").primary().label("Save");
        let save = save.on_click(cx.listener(|app, _, window, cx| app.save_and_tell(window, cx)));
        let cancel = Button::new("cancel")
            .label("Cancel")
            .on_click(cx.listener(|app, _, window, cx| app.stop_editing(window, cx)));
        let remove = form.id.clone().map(|id| {
            let folder = form.folder;
            let remove = Button::new("remove").ghost().label("Remove").text_color(cx.theme().danger);
            remove.on_click(cx.listener(move |app, _, window, cx| app.ask_to_remove(folder, &id, window, cx)))
        });
        div()
            .v_flex()
            .gap_2()
            // from a text box of one line, or with Ctrl
            .on_action(cx.listener(|app, _: &Enter, window, cx| app.save_and_tell(window, cx)))
            .capture_action(cx.listener(|app, _: &Escape, window, cx| {
                cx.stop_propagation(); // or it closes the panel too
                if !app.unsaved(window, cx) {
                    app.stop_editing(window, cx);
                }
            }))
            .children(fields)
            .when(form.folder == PEOPLE, |page| {
                page.child(row("Sex", sexes.into_any_element())).child(deceased).child(verified)
            })
            .when(form.folder == RESOURCES, |page| page.child(row("Covers", covers.into_any_element())).child(login))
            .child(row(notes, Textarea::new(&form.body).aria_label("Notes").into_any_element()))
            .child(div().h_flex().gap_2().pt_2().child(save).child(cancel).child(div().flex_1()).children(remove))
    }
}
