//! The window: header, tree, and a panel with one person's file. Files are read again whenever
//! the window gets the focus, and nothing is kept that is not in them.

use crate::project::{self, Person, Project};
use crate::tree::{Go, Tree, display_name, years};
use crate::{dates, import, note, theme};
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::component::{ActiveTheme, Icon, IconName, Selectable, Sizable, StyledExt, WindowExt};
use gpui_kit::{
    AnyElement, App as Cx, AppContext, ClickEvent, Context, Entity, FocusHandle, FontWeight, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, PathPromptOptions, Pixels, Render, Role,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription, Window, deferred, div, img, point,
    prelude::FluentBuilder, px, size,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

const HEADER_HEIGHT: Pixels = px(56.0);
const PANEL_WIDTH: Pixels = px(400.0);

pub struct App {
    project: Option<Project>,
    pub tree: Tree,
    panel: Side,
    /// The text of the person in the panel
    note: String,
    form: Option<Form>,
    search: Entity<InputState>,
    /// The match that Enter opens
    active: usize,
    /// Once chosen, else as the system has it
    dark: Option<bool>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// What the panel shows besides the person being inspected
#[derive(PartialEq)]
enum Side {
    Person,
    About(String),
    Problems,
}

const FIELDS: [(&str, &str); 6] = [
    ("name", "Name"),
    ("married_name", "Married name"),
    ("born", "Birth date"),
    ("birthplace", "Birth place"),
    ("died", "Death date"),
    ("deathplace", "Death place"),
];
const SEXES: [(&str, &str); 4] = [("M", "Male"), ("F", "Female"), ("X", "Other"), ("U", "Unknown")];

#[derive(Clone, PartialEq)]
struct Values {
    fields: [String; FIELDS.len()],
    sex: String,
    deceased: bool,
    body: String,
}

struct Form {
    before: Values,
    fields: [Entity<InputState>; FIELDS.len()],
    sex: String,
    deceased: bool,
    body: Entity<TextareaState>,
}

impl Form {
    fn new(p: &Person, note: &str, window: &mut Window, cx: &mut Cx) -> Self {
        let values = [&Some(p.name.clone()), &p.married_name, &p.born, &p.birthplace, &p.died, &p.deathplace];
        let fields = values
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value.clone().unwrap_or_default())));
        let body = cx.new(|cx| TextareaState::new(window, cx).auto_grow(10, 24).default_value(note.to_string()));
        let sex = p.sex.clone().unwrap_or_default();
        let before = Values { fields: Default::default(), sex: sex.clone(), deceased: p.deceased, body: String::new() };
        let mut form = Form { before, fields, sex, deceased: p.deceased, body };
        form.before = form.now(cx);
        form
    }

    fn now(&self, cx: &Cx) -> Values {
        Values {
            fields: self.fields.each_ref().map(|field| field.read(cx).value().to_string()),
            sex: self.sex.clone(),
            deceased: self.deceased,
            body: self.body.read(cx).value().to_string(),
        }
    }
}

/// Only what was edited, so that changes made to the file by others stay
fn changes(before: &Values, now: &Values) -> BTreeMap<String, Option<String>> {
    let mut changes = BTreeMap::new();
    for (((key, _), old), new) in FIELDS.iter().zip(&before.fields).zip(&now.fields) {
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
        let dated = !now.fields[4].trim().is_empty(); // a date says enough
        changes.insert("deceased".into(), (now.deceased && !dated).then(|| "true".into()));
    }
    changes
}

type Outcome = Result<(), String>;

// ---------- what can be done ----------

impl App {
    pub fn new(folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a person"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |app, _, event, window, cx| match event {
                InputEvent::Change => {
                    app.active = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(i) = app.matches(cx).and_then(|found| found.get(app.active).copied()) {
                        app.click_match(i, window, cx);
                    }
                }
                _ => {}
            }),
            // files change behind our back: a git pull, a sync, another editor
            cx.observe_window_activation(window, |app, window, cx| {
                if window.is_window_active() && app.form.is_none() {
                    let outcome = app.reload();
                    app.report(outcome, window, cx);
                }
            }),
            cx.observe_window_appearance(window, |app, _, cx| theme::apply(app.dark, cx)),
        ];
        let app = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            app.update(cx, |app, cx| !app.unsaved(window, cx)).unwrap_or(true)
        });

        let (last, dark) = settings();
        theme::apply(dark, cx);
        let mut app = App {
            project: None,
            tree: Tree::default(),
            panel: Side::Person,
            note: String::new(),
            form: None,
            search,
            active: 0,
            dark,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        app.focus.focus(window, cx);
        if let Some(folder) = folder.or(last) {
            let outcome = app.open(&folder);
            if let Err(text) = outcome {
                // the window can show it once it is there
                cx.defer_in(window, |app, window, cx| app.report(Err(text), window, cx));
            }
        }
        app
    }

    fn report(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(text) = outcome {
            window.push_notification(Notification::error(text), cx);
        }
        cx.notify();
    }

    fn open(&mut self, dir: &Path) -> Outcome {
        self.project = Some(project::open(dir)?);
        self.tree = Tree::default();
        self.tree.next = Some(Go::Open);
        self.panel = Side::Person;
        self.form = None;
        self.keep_settings();
        Ok(())
    }

    fn import(&mut self, file: &Path) -> Outcome {
        let dir = self.dir();
        import::import(&dir, file)?;
        self.open(&dir)
    }

    fn dir(&self) -> PathBuf {
        self.project.as_ref().map(|p| p.path.clone()).unwrap_or_default()
    }

    fn people(&self) -> &[Person] {
        self.project.as_ref().map_or(&[], |p| &p.people)
    }

    fn inspected(&self) -> Option<&Person> {
        self.people().get(self.tree.inspecting?)
    }

    /// Reads the folder again. Nothing moves unless a file has changed.
    fn reload(&mut self) -> Outcome {
        let Some(old) = &self.project else { return Ok(()) };
        let new = project::open(&old.path)?;
        if new != *old {
            if old.people.is_empty() || new.people.is_empty() {
                return self.open(&new.path);
            }
            let places: HashMap<&str, usize> = new.people.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
            self.tree.remap(|i| places.get(old.people[i].id.as_str()).copied());
            self.project = Some(new);
        }
        if let Some(p) = self.inspected() {
            self.note = project::note(&self.dir(), Some(&p.id))?;
        }
        Ok(())
    }

    fn select(&mut self, i: usize) -> Outcome {
        self.note = project::note(&self.dir(), Some(&self.people()[i].id))?;
        self.panel = Side::Person;
        self.form = None;
        self.tree.inspecting = Some(i);
        self.tree.next = Some(Go::Person(i));
        Ok(())
    }

    pub fn click_person(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            let outcome = self.select(i);
            self.focus.focus(window, cx); // what was clicked may be gone
            self.report(outcome, window, cx);
        }
    }

    fn click_match(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        self.click_person(i, window, cx);
    }

    fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel = Side::Person;
        self.form = None;
        if self.tree.inspecting.take().is_some() {
            self.tree.next = Some(Go::Close);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn show_side(&mut self, side: Side, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            self.close_panel(window, cx);
            self.panel = side;
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        if let (Some(form), Some(p)) = (&self.form, self.inspected()) {
            let now = form.now(cx);
            let body = (now.body != form.before.body).then_some(now.body.as_str());
            project::save(&self.dir(), &p.id, &changes(&form.before, &now), body)?;
            self.form = None;
            self.focus.focus(window, cx);
            self.reload()?;
        }
        Ok(())
    }

    fn set_photo(&mut self, id: &str, file: &Path) -> Outcome {
        let photo = import::add_picture(&self.dir(), id, file)?;
        project::save(&self.dir(), id, &BTreeMap::from([("photo".into(), Some(photo))]), None)?;
        self.reload()
    }

    /// Typed text is not thrown away by a click elsewhere
    fn unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.form.as_ref().is_some_and(|f| f.now(cx) != f.before);
        if unsaved {
            window.push_notification(Notification::warning("Save or cancel your changes first."), cx);
        }
        unsaved
    }

    fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        if ["http://", "https://", "mailto:"].iter().any(|scheme| link.to_lowercase().starts_with(scheme)) {
            cx.open_url(link);
            return;
        }
        let name = import::percent_decode(link);
        let wanted = project::key(project::link_target(&name));
        match self.people().iter().position(|p| project::key(&p.id) == wanted) {
            Some(i) => self.click_person(i, window, cx),
            None => self.report(Err(format!("There is no file for \"{name}\".")), window, cx),
        }
    }

    /// Asks for a file or a folder and does something with it
    fn choose(
        &mut self,
        prompt: &'static str,
        directories: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &Path) -> Outcome + 'static,
    ) {
        if self.unsaved(window, cx) {
            return;
        }
        let options =
            PathPromptOptions { files: !directories, directories, multiple: false, prompt: Some(prompt.into()) };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |app, cx| {
            let outcome = match answer.await {
                Ok(Ok(Some(paths))) => Ok(paths),
                Ok(Err(e)) => Err(e.to_string()),
                _ => return, // nothing chosen
            };
            let done = app.update_in(cx, |app, window, cx| {
                let outcome = outcome.and_then(|paths| paths.first().map_or(Ok(()), |path| then(app, path)));
                app.report(outcome, window, cx);
            });
            done.ok(); // the window was closed
        })
        .detach();
    }

    /// The people whose names contain every word that was typed; None if nothing was
    fn matches(&self, cx: &Cx) -> Option<Vec<usize>> {
        let words: Vec<String> = fold(&self.search.read(cx).value()).split_whitespace().map(String::from).collect();
        let found = |p: &Person| {
            let names = fold(&format!("{} {}", p.name, p.married_name.as_deref().unwrap_or_default()));
            words.iter().all(|w| names.contains(w))
        };
        let people = self.people();
        (!words.is_empty()).then(|| (0..people.len()).filter(|i| found(&people[*i])).take(10).collect())
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn keep_settings(&self) {
        let theme = self.dark.map_or("", |dark| if dark { "dark" } else { "light" });
        let text = format!("{}\n{theme}\n", self.dir().display());
        if let Some(file) = settings_file() {
            // only a convenience, so it may fail
            file.parent().map(std::fs::create_dir_all);
            std::fs::write(file, text).ok();
        }
    }
}

/// "zurov" finds "Žurov"
fn fold(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase()
}

/// Two lines: the last folder, and "light" or "dark" once one was chosen
fn settings_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = var("APPDATA").or_else(|| var("XDG_CONFIG_HOME")).or_else(|| Some(var("HOME")?.join(".config")))?;
    Some(dir.join("heartwood").join("settings.txt"))
}

fn settings() -> (Option<PathBuf>, Option<bool>) {
    let text = settings_file().and_then(|file| std::fs::read_to_string(file).ok()).unwrap_or_default();
    let mut lines = text.lines();
    let folder = lines.next().filter(|line| !line.is_empty()).map(PathBuf::from);
    (folder, lines.next().filter(|line| !line.is_empty()).map(|theme| theme == "dark"))
}

// ---------- what is on the screen ----------

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .size_full()
            .v_flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| app.key(event, window, cx)));
        if self.people().is_empty() {
            return page.child(self.start_view(cx));
        }

        let side = self.tree.inspecting.is_some() || self.panel != Side::Person;
        let mut room = window.viewport_size();
        room.width -= if side { PANEL_WIDTH } else { px(0.0) };
        room.height -= HEADER_HEIGHT;
        let room = size(f32::from(room.width).max(1.0), f32::from(room.height).max(1.0));
        let project = self.project.as_ref().unwrap();
        let tree = self.tree.render(&project.people, point(px(0.0), HEADER_HEIGHT), room, window, cx);
        page.child(self.header(cx)).child(
            div()
                .flex_1()
                .min_h_0()
                .h_flex()
                .items_stretch()
                .child(div().relative().flex_1().overflow_hidden().child(tree).child(self.controls(cx)))
                .children(side.then(|| self.side_panel(cx))),
        )
    }
}

impl App {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.people().is_empty() || window.has_focused_input(cx) || event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "+" | "=" => self.tree.next = Some(Go::Zoom(1.3)),
            "-" => self.tree.next = Some(Go::Zoom(1.0 / 1.3)),
            "escape" if !self.unsaved(window, cx) => self.close_panel(window, cx),
            _ => return,
        }
        cx.notify();
    }

    fn start_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (title, text) = match &self.project {
            Some(project) => (
                format!("No tree in \"{}\" yet", project.name),
                "Import a GEDCOM file to fill this folder with one Markdown file per person.",
            ),
            None => (
                "Open a family tree".into(),
                "A tree is a folder with one Markdown file per person. To start a new one, open an empty folder.",
            ),
        };
        let open =
            Button::new("open").large().label("Open folder").icon(IconName::FolderOpen).on_click(
                cx.listener(|app, _, window, cx| app.choose("Open", true, window, cx, |app, dir| app.open(dir))),
            );
        let buttons = if self.project.is_some() {
            let import = Button::new("import").large().primary().label("Import GEDCOM").on_click(
                cx.listener(|app, _, window, cx| app.choose("Import", false, window, cx, |app, file| app.import(file))),
            );
            div().child(import).child(open)
        } else {
            div().child(open.primary())
        };
        div().flex_1().flex().items_center().justify_center().bg(theme::tree_colors(cx).ground).child(
            div()
                .w(px(440.0))
                .v_flex()
                .gap_3()
                .child(div().text_size(px(28.0)).font_weight(FontWeight::BOLD).child(title))
                .child(div().text_color(cx.theme().muted_foreground).child(text))
                .child(buttons.h_flex().gap_2().pt_2()),
        )
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let project = self.project.as_ref().unwrap();
        let (count, problems) = (project.people.len(), project.problems.len());
        let text = format!("{problems} {}", if problems == 1 { "problem" } else { "problems" });
        let dark = cx.theme().is_dark();
        div()
            .h(HEADER_HEIGHT)
            .flex_none()
            .h_flex()
            .gap_2()
            .px_4()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(21.0))
                    .font_weight(FontWeight::BOLD)
                    .child(project.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("{count} {}", if count == 1 { "person" } else { "people" })),
            )
            .child(Button::new("about").ghost().label("About this tree").on_click(cx.listener(|app, _, window, cx| {
                let about = project::note(&app.dir(), None);
                let about = about.unwrap_or_else(|_| "There is no About.md in this folder.".into());
                app.show_side(Side::About(about), window, cx);
            })))
            .when(problems > 0, |header| {
                let button = Button::new("problems").ghost().icon(IconName::TriangleAlert).label(text);
                header.child(
                    button
                        .text_color(cx.theme().danger)
                        .on_click(cx.listener(|app, _, window, cx| app.show_side(Side::Problems, window, cx))),
                )
            })
            .child(div().flex_1())
            .child(self.search_box(cx))
            .child(Button::new("open").icon(IconName::FolderOpen).label("Open folder").on_click(
                cx.listener(|app, _, window, cx| app.choose("Open", true, window, cx, |app, dir| app.open(dir))),
            ))
            .child(
                Button::new("theme")
                    .icon(if dark { IconName::Sun } else { IconName::Moon })
                    .tooltip(if dark { "Light colours" } else { "Dark colours" })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.dark = Some(!dark);
                        theme::apply(app.dark, cx);
                        app.keep_settings();
                    })),
            )
    }

    fn search_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let icon = Icon::new(IconName::Search).text_color(cx.theme().muted_foreground);
        let list = self.matches(cx).map(|found| {
            let rows = found.iter().enumerate().map(|(at, &i)| {
                let p = &self.people()[i];
                let married = p.married_name.as_ref().map(|n| format!(" ({n})")).unwrap_or_default();
                let name = format!("{}{married}", display_name(p));
                person_row(("match", i), name, years(p), cx)
                    .when(at == self.active, |row| row.bg(cx.theme().accent))
                    .on_click(cx.listener(move |app, _, window, cx| app.click_match(i, window, cx)))
            });
            let rows: Vec<_> = rows.collect();
            let list = div()
                .id("matches")
                .occlude()
                .absolute()
                .top(px(38.0))
                .left_0()
                .w_full()
                .p_1()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().popover)
                .shadow_lg()
                .when(rows.is_empty(), |list| {
                    list.child(
                        div().px_2().py_1().text_color(cx.theme().muted_foreground).child("No one by that name."),
                    )
                })
                .children(rows)
                .on_mouse_down_out(cx.listener(|app, _, window, cx| app.clear_search(window, cx)));
            deferred(list)
        });
        div()
            .relative()
            .w(px(300.0))
            .capture_action(cx.listener(|app, _: &MoveDown, _, cx| {
                let last = app.matches(cx).map_or(0, |found| found.len().saturating_sub(1));
                app.active = (app.active + 1).min(last);
                cx.notify();
            }))
            .capture_action(cx.listener(|app, _: &MoveUp, _, cx| {
                app.active = app.active.saturating_sub(1);
                cx.notify();
            }))
            .capture_action(cx.listener(|app, _: &Escape, window, cx| app.clear_search(window, cx)))
            .child(Input::new(&self.search).id("search").aria_label("Find a person").prefix(icon))
            .children(list)
    }

    /// The buttons over the tree
    fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let go = |go: Go| {
            cx.listener(move |app: &mut App, _: &ClickEvent, _, cx| {
                app.tree.next = Some(go);
                cx.notify();
            })
        };
        let everyone = if self.tree.everyone { "Show main line" } else { "Show everyone" };
        let zoom_out = Button::new("zoom-out").icon(IconName::Minus).tooltip("Zoom out");
        let zoom_in = Button::new("zoom-in").icon(IconName::Plus).tooltip("Zoom in");
        let fit = Button::new("fit").icon(IconName::Maximize).tooltip("Show the whole tree");
        let buttons = [
            zoom_out.on_click(go(Go::Zoom(1.0 / 1.3))),
            zoom_in.on_click(go(Go::Zoom(1.3))),
            fit.on_click(go(Go::Fit)),
            Button::new("everyone").label(everyone).on_click(go(Go::Everyone)),
        ];
        div().absolute().left_4().bottom_4().h_flex().gap_2().children(
            // the buttons are see-through in dark colours
            buttons.map(|button| div().occlude().rounded(cx.theme().radius).bg(cx.theme().background).child(button)),
        )
    }

    fn side_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let person = self.inspected().filter(|_| self.form.is_none());
        let bar = div()
            .h_flex()
            .justify_end()
            .gap_1()
            .px_3()
            .pt_3()
            .when_some(person, |bar, p| {
                let file = format!("{}.md", p.id);
                bar.child(Button::new("edit").ghost().label("Edit").on_click(cx.listener(|app, _, window, cx| {
                    let Some(p) = app.inspected().cloned() else { return };
                    app.form = Some(Form::new(&p, &app.note, window, cx));
                    cx.notify();
                })))
                .child(Button::new("file").ghost().label("Show file").tooltip(file).on_click(
                    cx.listener(|app, _, window, cx| {
                        let Some(p) = app.inspected() else { return };
                        match project::person_file(&app.dir(), &p.id) {
                            Ok(file) => cx.reveal_path(&file),
                            Err(e) => app.report(Err(e), window, cx),
                        }
                    }),
                ))
            })
            .child(Button::new("close").ghost().icon(IconName::Close).tooltip("Close").on_click(cx.listener(
                |app, _, window, cx| {
                    if !app.unsaved(window, cx) {
                        app.close_panel(window, cx);
                    }
                },
            )));
        let content = if let Some(form) = &self.form {
            self.edit_form(form, cx).into_any_element()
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
        let place = SharedString::from(format!("panel {:?} {}", self.tree.inspecting, self.form.is_some()));
        div().w(PANEL_WIDTH).flex_none().v_flex().border_l_1().border_color(cx.theme().border).child(bar).child(
            div()
                .flex_1()
                .min_h_0()
                .child(div().size_full().px_5().pb_6().pt_2().child(content).overflow_y_scrollbar().id(place)),
        )
    }

    /// The Markdown text of a file. Its pictures come from the folder and never from the internet.
    fn show_note(&self, id: String, text: &str, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (dir, app) = (self.dir(), cx.weak_entity());
        let style = TextViewStyle::default()
            .heading_font_size(|level, _| px([21.0, 18.0, 16.0][usize::from(level.clamp(1, 3)) - 1]));
        TextView::markdown(SharedString::from(id), note::standard(text))
            .style(style)
            .selectable(true)
            .image_source(move |name| match project::picture(&dir, &import::percent_decode(name)) {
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
        let photo = p.photo.as_ref().and_then(|name| project::picture(&self.dir(), &import::percent_decode(name)));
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
            app.choose("Choose", false, window, cx, move |app, file| app.set_photo(&id, file));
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
        let facts = facts.into_iter().filter(|(_, text)| !text.is_empty()).map(|(label, text)| {
            div()
                .flex()
                .child(div().flex_none().w(px(108.0)).text_color(muted).child(label))
                .child(div().flex_1().min_w_0().child(text))
        });
        let facts: Vec<_> = facts.collect();

        let kin = self.tree.kin();
        let groups = [
            ("Parent", "Parents", kin.parents(i).to_vec()),
            ("Partner", "Partners", kin.partners(i)),
            ("Child", "Children", kin.children(i)),
            ("Sibling", "Siblings", kin.siblings(i)),
        ];
        let groups = groups.into_iter().filter(|group| !group.2.is_empty()).map(|(one, many, group)| {
            let label = if group.len() == 1 { one } else { many };
            let rows = group.into_iter().map(|relative| {
                let p = &self.people()[relative];
                person_row((label, relative), display_name(p).to_string(), years(p), cx)
                    .on_click(cx.listener(move |app, _, window, cx| app.click_person(relative, window, cx)))
            });
            // names line up with the text around them
            div().child(div().text_color(muted).child(label)).child(div().mx(px(-8.0)).children(rows))
        });
        let groups: Vec<_> = groups.collect();
        div()
            .v_flex()
            .gap_4()
            .child(top)
            .when(!facts.is_empty(), |page| page.child(div().v_flex().gap_1().children(facts)))
            .children(groups)
            .child(self.show_note(format!("note {}", p.id), &self.note, cx))
    }

    fn edit_form(&self, form: &Form, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let row = |label: &'static str, field: AnyElement| {
            div().v_flex().gap_1().child(div().text_color(muted).child(label)).child(field)
        };
        let fields = FIELDS
            .iter()
            .zip(&form.fields)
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
            .child(row("Sex", sexes.into_any_element()))
            .child(deceased)
            .child(row("Notes (Markdown)", Textarea::new(&form.body).aria_label("Notes").into_any_element()))
            .child(div().h_flex().gap_2().pt_2().child(save).child(cancel))
    }
}

/// A name with years on the right, as wide as there is room
fn person_row(
    id: impl Into<gpui_kit::ElementId>,
    name: String,
    years: String,
    cx: &Cx,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(name.clone())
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions};
    use std::fs;
    use std::time::Duration;

    const FAMILY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");

    struct Test {
        window: AnyWindowHandle,
        app: Entity<App>,
        cx: TestAppContext,
    }

    impl Test {
        async fn start(dir: &Path, cx: &mut TestAppContext) -> Self {
            let dir = dir.to_path_buf();
            let window = cx.update(|cx| {
                gpui_kit::init(cx);
                theme::install(cx);
                let bounds = Bounds { origin: Default::default(), size: size(px(1280.0), px(800.0)) };
                let options =
                    WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
                gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| App::new(Some(dir), window, cx)))
            });
            let (window, app) = window.await.unwrap();
            let mut test = Test { window, app, cx: cx.clone() };
            test.settle();
            test
        }

        fn act<R>(&mut self, act: impl FnOnce(&mut Window, &mut Cx) -> R) -> R {
            let result = self.window.update(&mut self.cx, |_, window, cx| act(window, cx)).unwrap();
            self.settle();
            result
        }

        /// Until nothing moves any more
        fn settle(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.executor().advance_clock(Duration::from_secs(1));
                self.window.update(&mut self.cx, |_, window, cx| window.render_frame(cx)).unwrap();
            }
        }

        fn inspected(&mut self) -> Option<Person> {
            self.app.read_with(&self.cx, |app, _| app.inspected().cloned())
        }

        fn card(&mut self, id: &str) -> (&'static str, usize) {
            let place = |app: &App, _: &Cx| app.people().iter().position(|p| p.id == id).unwrap();
            ("card", self.app.read_with(&self.cx, place))
        }
    }

    #[gpui_kit::test]
    async fn look_at_a_tree_and_edit_a_person(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        test.act(|window, _| window.find("import"));
        let app = test.app.clone();
        test.act(|_, cx| app.update(cx, |app, _| app.import(Path::new(FAMILY)))).unwrap();
        let hidden = test.card("Vera Holt");
        assert!(test.act(|window, _| window.try_find(hidden)).is_none(), "not on the main line");

        // click a card: the panel opens
        let card = test.card("Edith Marsh");
        test.act(|window, cx| window.click(card, cx));
        assert_eq!(test.inspected().unwrap().id, "Edith Marsh");

        // a file changed by another program is read again
        let path = dir.path().join("people/Edith Marsh.md");
        fs::write(&path, fs::read_to_string(&path).unwrap().replace("born: 1925", "born: 1926\ntags: [x]")).unwrap();
        test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
        assert_eq!(test.inspected().unwrap().born.as_deref(), Some("1926"));

        // edit: only what changed is written
        test.act(|window, cx| window.click("edit", cx));
        test.act(|window, cx| window.click("birthplace", cx));
        test.act(|window, cx| window.input("Hull", cx));
        test.act(|window, cx| window.click("close", cx));
        assert!(app.read_with(&test.cx, |app, _| app.form.is_some()), "typed text is not thrown away");
        test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx))).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("born: 1926\ntags: [x]\n") && text.contains("birthplace: Hull\n"), "{text}");

        test.act(|window, cx| app.update(cx, |app, cx| app.follow("Vera%20Holt", window, cx)));
        assert_eq!(test.inspected().unwrap().id, "Vera Holt");
        test.act(|window, cx| window.press("escape", cx));
        assert!(test.inspected().is_none());
    }

    #[gpui_kit::test]
    async fn search_finds_names_without_accents(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        test.act(|window, cx| window.click("search", cx));
        test.act(|window, cx| window.input("zukas", cx));
        test.act(|window, cx| window.press("enter", cx));
        assert_eq!(test.inspected().unwrap().id, "Peter Žukas");
    }
}
