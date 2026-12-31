//! The window: a bar with the menu and the search on top, a bar that switches views on the left, and
//! the view. Files are read again whenever the window gets the focus, and nothing is kept that is not
//! in them.

use crate::form::Form;
use crate::overview::{self, Mark, Research, Tab};
use crate::parts::{count, person_row, title};
use crate::person::PANEL_WIDTH;
use crate::progress::Stage;
use crate::project::{self, ABOUT, IMAGE_TYPES, PEOPLE, Person, Project, found};
use crate::relatives::Picker;
use crate::settings::{self, Settings};
use crate::tree::{Go, Tree, display_name, years};
use crate::{import, preferences, theme};
use gpui_kit::component::badge::Badge;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::menu::{DropdownMenu, PopupMenu};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable, StyledExt, TitleBar, WindowExt,
};
use gpui_kit::{
    AnyElement, App as Cx, AppContext, ClickEvent, Context, Entity, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyBinding, KeyDownEvent, ParentElement, PathPromptOptions, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, Subscription, Window, actions, assets, deferred, div, point,
    prelude::FluentBuilder, px, size,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;

const TITLE_HEIGHT: Pixels = px(38.0);
const ACTIVITY_WIDTH: Pixels = px(46.0);

actions!(heartwood, [NewProject, OpenProject, NewPerson, ImportGedcom, Export, About, OpenPreferences, Find, Exit]);

pub struct App {
    pub project: Option<Project>,
    pub view: View,
    pub tree: Tree,
    pub panel: Side,
    /// The text of the person in the panel
    pub note: String,
    /// The id of the source or resource being read, and its text
    pub source: Option<String>,
    pub source_note: String,
    pub form: Option<Form>,
    pub research: Research,
    /// Whether the view of the tree had everyone in it, while the view Research is open
    pub everyone: Option<bool>,
    search: Entity<InputState>,
    /// The match that Enter opens
    active: usize,
    pub focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// What fills the window, chosen in the bar on the left
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Tree,
    Sources,
    Research,
}

const VIEWS: [(View, assets::IconName, &str); 3] = [
    (View::Tree, assets::IconName::Network, "Tree"),
    (View::Sources, assets::IconName::BookOpen, "Sources"),
    (View::Research, assets::IconName::Bot, "Research"),
];

/// What the panel beside the tree shows besides the person being inspected
pub enum Side {
    Person,
    /// Choosing a relative for that person
    Picker(Picker),
    About(String),
    Problems,
}

/// What the search finds: places in the lists of `Project`
#[derive(Clone, Copy)]
enum Match {
    Person(usize),
    Source(usize),
    Resource(usize),
}

#[derive(Clone, Copy)]
pub enum Ask {
    File,
    Folder,
    NewFolder,
}

pub type Outcome = Result<(), String>;

/// Before the window is opened
pub fn install(cx: &mut Cx) {
    settings::install(cx);
    theme::install(cx);
    macro_rules! key {
        ($key:literal) => {
            if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) }
        };
    }
    cx.bind_keys([
        KeyBinding::new(key!("n"), NewProject, None),
        KeyBinding::new(key!("o"), OpenProject, None),
        KeyBinding::new(key!("shift-n"), NewPerson, None),
        KeyBinding::new(key!(","), OpenPreferences, None),
        KeyBinding::new(key!("f"), Find, None),
        KeyBinding::new(key!("q"), Exit, None),
    ]);
}

// ---------- what can be done ----------

impl App {
    pub fn new(folder: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscriptions = vec![
            cx.subscribe_in(&search, window, |app, _, event, window, cx| match event {
                InputEvent::Change => {
                    app.active = 0;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(found) = app.matches(cx).and_then(|found| found.get(app.active).copied()) {
                        app.click_match(found, window, cx);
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
            cx.observe_window_appearance(window, |_, _, cx| theme::apply(cx)),
        ];
        let app = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            app.update(cx, |app, cx| !app.unsaved(window, cx)).unwrap_or(true)
        });

        theme::apply(cx); // now the window knows if the system is dark
        let mut app = App {
            project: None,
            view: View::Tree,
            tree: Tree::default(),
            panel: Side::Person,
            note: String::new(),
            source: None,
            source_note: String::new(),
            form: None,
            research: Research::new(window, cx),
            everyone: None,
            search,
            active: 0,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        app.focus.focus(window, cx);
        if let Some(folder) = folder.or_else(|| cx.global::<Settings>().folder.clone()) {
            let outcome = app.open(&folder, window, cx);
            if let Err(text) = outcome {
                // the window can show it once it is there
                cx.defer_in(window, |app, window, cx| app.report(Err(text), window, cx));
            }
        }
        app
    }

    pub fn report(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(text) = outcome {
            window.push_notification(Notification::error(text), cx);
        }
        cx.notify();
    }

    fn open(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let project = project::open(dir)?;
        window.set_window_title(&format!("{} - Heartwood", project.name));
        let placeholder = format!("Search {}", project.name);
        self.search.update(cx, |search, cx| search.set_placeholder(placeholder, window, cx));
        self.project = Some(project);
        self.research.open(dir);
        self.measure();
        self.everyone = None;
        self.tree = Tree::default();
        self.tree.next = Some(Go::Open);
        self.view = View::Tree;
        self.panel = Side::Person;
        (self.source, self.form) = (None, None);
        settings::change(cx, |settings| settings.folder = Some(dir.to_path_buf()));
        Ok(())
    }

    fn import(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let dir = self.dir();
        import::import(&dir, file)?;
        self.open(&dir, window, cx)?;
        let app = cx.entity().downgrade();
        let next = Notification::success("The tree is imported. Next, an AI can verify it with you, person by person.");
        let next = next.autohide(false).action(move |_, _, cx| {
            let app = app.clone();
            Button::new("verify-next").primary().label("Show me").on_click(cx.listener(move |this, _, window, cx| {
                this.dismiss(window, cx);
                app.update(cx, |app, cx| app.show(View::Research, window, cx)).ok();
            }))
        });
        window.push_notification(next, cx);
        Ok(())
    }

    pub fn dir(&self) -> PathBuf {
        self.project.as_ref().map(|p| p.path.clone()).unwrap_or_default()
    }

    pub fn people(&self) -> &[Person] {
        self.project.as_ref().map_or(&[], |p| &p.people)
    }

    pub fn inspected(&self) -> Option<&Person> {
        self.people().get(self.tree.inspecting?)
    }

    fn measure(&mut self) {
        if let Some(project) = &self.project {
            self.research.measure(project);
        }
    }

    /// Reads the folder again. Nothing moves unless a file has changed.
    pub fn reload(&mut self) -> Outcome {
        let Some(old) = &self.project else { return Ok(()) };
        let new = project::open(&old.path)?;
        if new != *old {
            if old.people.is_empty() || new.people.is_empty() {
                self.tree = Tree::default();
                self.tree.next = Some(Go::Open);
            } else {
                let places: HashMap<&str, usize> =
                    new.people.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
                self.tree.remap(|i| places.get(old.people[i].id.as_str()).copied());
            }
            if self.tree.inspecting.is_none() && matches!(self.panel, Side::Picker(_)) {
                self.panel = Side::Person;
            }
            self.project = Some(new);
        }
        self.measure();
        if let Some(p) = self.inspected() {
            self.note = self.note_of(PEOPLE, &p.id)?;
        }
        match self.source.take() {
            Some(id) => self.read_source(&id),
            None => Ok(()),
        }
    }

    /// Opens a source or a resource, if it is there
    fn read_source(&mut self, id: &str) -> Outcome {
        if let Some(folder) = self.folder_of(id) {
            self.source_note = self.note_of(folder, id)?;
            self.source = Some(id.to_string());
        }
        Ok(())
    }

    fn note_of(&self, folder: &str, id: &str) -> Result<String, String> {
        project::note(&project::file(&self.dir(), folder, id)?)
    }

    pub fn select(&mut self, i: usize) -> Outcome {
        self.note = self.note_of(PEOPLE, &self.people()[i].id)?;
        if self.view == View::Research {
            self.research.tab = Tab::Person;
        } else {
            self.show_view(View::Tree);
        }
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

    pub fn click_source(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            let outcome = self.read_source(id);
            self.show_view(View::Sources);
            self.form = None;
            self.focus.focus(window, cx);
            self.report(outcome, window, cx);
        }
    }

    fn click_match(&mut self, found: Match, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        let project = self.project.as_ref().unwrap();
        let id = match found {
            Match::Person(i) => return self.click_person(i, window, cx),
            Match::Source(i) => project.sources[i].id.clone(),
            Match::Resource(i) => project.resources[i].id.clone(),
        };
        self.click_source(&id, window, cx);
    }

    pub fn show(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if !self.unsaved(window, cx) {
            self.show_view(view);
            self.form = None;
            self.focus.focus(window, cx);
            if view == View::Research {
                self.show_notice(window, cx);
            }
            cx.notify();
        }
    }

    fn show_view(&mut self, view: View) {
        self.switch_canvas(view);
        self.view = view;
    }

    pub fn close_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            self.show_view(View::Tree);
            self.panel = side;
        }
    }

    pub fn set_photo(&mut self, id: &str, file: &Path) -> Outcome {
        if !project::is_picture(file) {
            return Err(format!("A photo can be a {} file.", IMAGE_TYPES.join(", ")));
        }
        let photo = import::add_file(&self.dir(), id, file)?;
        let path = project::file(&self.dir(), PEOPLE, id)?;
        project::save(&path, &vec![("photo", Some(photo))], None)?;
        self.reload()
    }

    /// Typed text is not thrown away by a click elsewhere
    pub fn unsaved(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unsaved = self.form.as_ref().is_some_and(|form| form.edited(cx));
        if unsaved {
            window.push_notification(Notification::warning("Save or cancel your changes first."), cx);
        }
        unsaved
    }

    pub fn follow(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        if ["http://", "https://", "mailto:"].iter().any(|scheme| link.to_lowercase().starts_with(scheme)) {
            cx.open_url(link);
            return;
        }
        let name = import::percent_decode(link);
        let wanted = project::key(project::link_target(&name));
        let person = self.people().iter().position(|p| project::key(&p.id) == wanted);
        let ids =
            self.project.iter().flat_map(|p| p.sources.iter().map(|s| &s.id).chain(p.resources.iter().map(|r| &r.id)));
        let source = ids.into_iter().find(|id| project::key(id) == wanted).cloned();
        let file = project::attachment(&self.dir(), &name).filter(|file| file.is_file());
        match (person, source) {
            (Some(i), _) => self.click_person(i, window, cx),
            (_, Some(id)) => self.click_source(&id, window, cx),
            // shown in its folder and never started: files can come from other people
            _ if file.is_some() => cx.reveal_path(&file.unwrap()),
            _ => self.report(Err(format!("There is no file for \"{name}\".")), window, cx),
        }
    }

    /// Asks for a file or a folder and does something with it
    pub fn choose(
        &mut self,
        ask: Ask,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &Path, &mut Window, &mut Context<Self>) -> Outcome + 'static,
    ) {
        if self.unsaved(window, cx) {
            return;
        }
        type Answer = Pin<Box<dyn Future<Output = Option<Result<PathBuf, String>>>>>;
        let answer: Answer = if let Ask::NewFolder = ask {
            let beside = self.dir().parent().map(Path::to_path_buf);
            let beside = beside.or_else(std::env::home_dir).unwrap_or_default();
            let answer = cx.prompt_for_new_path(&beside, Some("My family"));
            Box::pin(async { answer.await.ok()?.map_err(|e| e.to_string()).transpose() })
        } else {
            let directories = matches!(ask, Ask::Folder);
            let options = PathPromptOptions { files: !directories, directories, multiple: false, prompt: None };
            let answer = cx.prompt_for_paths(options);
            Box::pin(async {
                let paths = answer.await.ok()?.map_err(|e| e.to_string());
                paths.map(|paths| paths.and_then(|paths| paths.into_iter().next())).transpose()
            })
        };
        cx.spawn_in(window, async move |app, cx| {
            let Some(path) = answer.await else { return }; // nothing chosen
            let done = app.update_in(cx, |app, window, cx| {
                let outcome = path.and_then(|path| then(app, &path, window, cx));
                app.report(outcome, window, cx);
            });
            done.ok(); // the window was closed
        })
        .detach();
    }

    fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(Ask::NewFolder, window, cx, |app, dir, window, cx| {
            std::fs::create_dir_all(dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
            app.open(dir, window, cx)
        });
    }

    fn open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(Ask::Folder, window, cx, |app, dir, window, cx| app.open(dir, window, cx));
    }

    fn import_gedcom(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose(Ask::File, window, cx, |app, file, window, cx| app.import(file, window, cx));
    }

    fn about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let about = project::note(&self.dir().join(ABOUT));
        let about = about.unwrap_or_else(|_| "There is no About.md in this folder.".into());
        self.show_side(Side::About(about), window, cx);
    }

    /// Someone not related to anyone yet
    fn new_person(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project.is_some() && !self.unsaved(window, cx) {
            self.show_view(View::Tree);
            self.panel = Side::Person;
            self.form = Some(Form::new_person("", window, cx));
            cx.notify();
        }
    }

    /// People, then sources and resources, that have every word that was typed; None if nothing was
    fn matches(&self, cx: &Cx) -> Option<Vec<Match>> {
        let typed = self.search.read(cx).value();
        let project = self.project.as_ref().filter(|_| !typed.trim().is_empty())?;
        let sources = project.sources.iter().enumerate().filter(|(_, s)| found(&typed, &s.title, &s.author));
        let sources = sources.map(|(i, _)| Match::Source(i)).take(4);
        let resources = project.resources.iter().enumerate().filter(|(_, r)| found(&typed, &r.title, &None));
        let resources = resources.map(|(i, _)| Match::Resource(i)).take(4);
        Some(self.people_named(&typed).map(Match::Person).take(8).chain(sources).chain(resources).collect())
    }

    pub fn people_named(&self, typed: &str) -> impl Iterator<Item = usize> {
        let people = self.people().iter().enumerate();
        people.filter(move |(_, p)| found(typed, &p.name, &p.married_name)).map(|(i, _)| i)
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_value("", window, cx));
        self.focus.focus(window, cx);
        cx.notify();
    }
}

// ---------- what is on the screen ----------

impl Render for App {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = match self.view {
            View::Sources if self.project.is_some() => self.sources_view(cx).into_any_element(),
            View::Research if !self.people().is_empty() => self.research_view(window, cx).into_any_element(),
            _ if self.people().is_empty() => self.start_view(cx),
            _ => self.tree_view(window, cx).into_any_element(),
        };
        div()
            .size_full()
            .v_flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| app.key(event, window, cx)))
            .on_action(cx.listener(|app, _: &NewProject, window, cx| app.new_project(window, cx)))
            .on_action(cx.listener(|app, _: &OpenProject, window, cx| app.open_project(window, cx)))
            .on_action(cx.listener(|app, _: &NewPerson, window, cx| app.new_person(window, cx)))
            .on_action(cx.listener(|app, _: &ImportGedcom, window, cx| app.import_gedcom(window, cx)))
            .on_action(cx.listener(|app, _: &Export, window, cx| app.show_export(window, cx)))
            .on_action(cx.listener(|app, _: &About, window, cx| app.about(window, cx)))
            .on_action(cx.listener(|_, _: &OpenPreferences, window, cx| preferences::open(window, cx)))
            .on_action(cx.listener(|app, _: &Find, window, cx| {
                app.search.update(cx, |search, cx| search.focus(window, cx));
            }))
            .on_action(cx.listener(|app, _: &Exit, window, cx| {
                if !app.unsaved(window, cx) {
                    cx.quit();
                }
            }))
            .child(self.title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.activity_bar(cx))
                    .child(div().relative().flex_1().min_w_0().h_full().child(view)),
            )
    }
}

impl App {
    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let tree = self.view != View::Sources && !self.people().is_empty();
        if !tree || window.has_focused_input(cx) || event.keystroke.modifiers.modified() {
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

    /// Windows and macOS take what is not covered here for dragging the window
    fn title_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (focus, project) = (self.focus.clone(), self.project.is_some());
        let empty = project && self.people().is_empty();
        let items = move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            menu.action_context(focus.clone())
                .min_w(px(230.0))
                .menu("New project…", Box::new(NewProject))
                .menu("Open project…", Box::new(OpenProject))
                .menu_with_disabled("Import GEDCOM…", Box::new(ImportGedcom), !empty)
                .menu_with_disabled("Export…", Box::new(Export), !project || empty)
                .separator()
                .menu_with_disabled("New person…", Box::new(NewPerson), !project)
                .menu_with_disabled("About this tree", Box::new(About), !project)
                .menu("Preferences…", Box::new(OpenPreferences))
                .separator()
                .menu("Exit", Box::new(Exit))
        };
        let menu = Button::new("menu").ghost().small().icon(IconName::Menu).tooltip("Menu").dropdown_menu(items);
        let room = window.viewport_size().width;
        let width = (room - px(300.0)).min(px(460.0));
        TitleBar::new().when(!cfg!(target_os = "macos"), |bar| bar.pl(px(9.0))).child(div().occlude().child(menu)).when(
            project,
            |bar| {
                let search = div().absolute().top(px(5.0)).left((room - width) / 2.0).w(width).occlude();
                bar.child(search.child(self.search_box(cx)))
            },
        )
    }

    /// The bar on the left. A new view gets a line in `VIEWS`.
    fn activity_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (primary, muted) = (theme.primary, theme.muted_foreground);
        let waiting = self.needs().len();
        let views = VIEWS.map(|(view, icon, name)| {
            let waiting = if view == View::Research { waiting } else { 0 };
            let hint = if waiting > 0 { format!("{name}: {}", overview::need_you(waiting)) } else { name.into() };
            let on = view == self.view;
            let mark = div().absolute().left(px(-7.0)).top(px(7.0)).w(px(3.0)).h(px(18.0)).rounded_full();
            let button = Button::new(name).ghost().icon(Icon::new(icon)).tooltip(hint).selected(on);
            let button = button.disabled(self.project.is_none());
            let button = button
                .when(!on, |button| button.text_color(muted))
                .on_click(cx.listener(move |app, _, window, cx| app.show(view, window, cx)));
            // in the colour that those who wait have in the tree
            let badge = Badge::new().count(waiting).color(overview::color(Stage::Waiting, cx));
            div().relative().when(on, |item| item.child(mark.bg(primary))).child(badge.child(button))
        });
        let problems = self.project.as_ref().map_or(0, |project| project.problems.len());
        let problems = (problems > 0).then(|| {
            Button::new("problems")
                .ghost()
                .icon(Icon::new(IconName::TriangleAlert).text_color(theme.danger))
                .tooltip(count(problems, "problem", "problems"))
                .on_click(cx.listener(|app, _, window, cx| app.show_side(Side::Problems, window, cx)))
        });
        let preferences = Button::new("preferences").ghost().icon(IconName::Settings).text_color(muted);
        div()
            .w(ACTIVITY_WIDTH)
            .flex_none()
            .h_full()
            .v_flex()
            .items_center()
            .gap_1()
            .py_2()
            .bg(theme.title_bar)
            .border_r_1()
            .border_color(theme.border)
            .children(views)
            .child(div().flex_1())
            .children(problems)
            .child(
                preferences.tooltip("Preferences").on_click(|_: &ClickEvent, window, cx| preferences::open(window, cx)),
            )
    }

    /// How large a view is
    pub fn room(&self, window: &Window) -> Size<Pixels> {
        let window = window.viewport_size();
        size(window.width - ACTIVITY_WIDTH, window.height - TITLE_HEIGHT)
    }

    /// The tree at the top left of a view, with what the research has to say on its cards
    pub fn canvas(
        &mut self,
        marks: Vec<Mark>,
        room: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let room = size(f32::from(room.width).max(1.0), f32::from(room.height).max(1.0));
        self.tree.marks = marks;
        let project = self.project.as_ref().unwrap();
        self.tree.render(&project.people, point(ACTIVITY_WIDTH, TITLE_HEIGHT), room, window, cx)
    }

    fn tree_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let side = self.tree.inspecting.is_some() || self.form.is_some() || !matches!(self.panel, Side::Person);
        let mut room = self.room(window);
        room.width -= if side { PANEL_WIDTH } else { px(0.0) };
        let tree = self.canvas(Vec::new(), room, window, cx);
        div()
            .size_full()
            .flex()
            .child(div().relative().flex_1().overflow_hidden().child(tree).child(self.controls(cx)))
            .children(side.then(|| self.side_panel(cx)))
    }

    fn start_view(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(form) = &self.form {
            let page = div().v_flex().gap_4().w_full().max_w(px(560.0)).mx_auto().px_8().py_6();
            let page = page.child(title("First person")).child(self.edit_form(form, cx));
            return div().size_full().child(page).overflow_y_scrollbar().into_any_element();
        }
        let (title, text) = match &self.project {
            Some(project) => (
                format!("No tree in \"{}\" yet", project.name),
                "Add the first person, or import a GEDCOM file. Each person becomes a Markdown file in this folder.",
            ),
            None => (
                "Open a family tree".into(),
                "A tree is a folder with one Markdown file per person. Open one, or make a new one.",
            ),
        };
        let open = Button::new("open")
            .large()
            .label("Open project")
            .icon(IconName::FolderOpen)
            .on_click(cx.listener(|app, _, window, cx| app.open_project(window, cx)));
        let buttons = if self.project.is_some() {
            let import = Button::new("import")
                .large()
                .primary()
                .label("Import GEDCOM")
                .on_click(cx.listener(|app, _, window, cx| app.import_gedcom(window, cx)));
            let first = Button::new("first-person")
                .large()
                .label("Add first person")
                .icon(IconName::Plus)
                .on_click(cx.listener(|app, _, window, cx| app.new_person(window, cx)));
            div().child(import).child(first).child(open)
        } else {
            let new = Button::new("new").large().label("New project").icon(IconName::Plus);
            let new = new.on_click(cx.listener(|app, _, window, cx| app.new_project(window, cx)));
            div().child(open.primary()).child(new)
        };
        let problems = self.project.iter().flat_map(|project| project.problems.clone());
        let problems = problems.map(|problem| div().text_color(cx.theme().danger).child(problem));
        let page = div().size_full().flex().items_center().justify_center().child(
            div()
                .w(px(500.0))
                .v_flex()
                .gap_3()
                .child(div().text_size(px(28.0)).font_weight(FontWeight::BOLD).child(title))
                .child(div().text_color(cx.theme().muted_foreground).child(text))
                .child(buttons.h_flex().gap_2().pt_2())
                .children(problems.take(5)),
        );
        page.into_any_element()
    }

    fn search_box(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, field) = (theme.muted_foreground, theme.background);
        let icon = Icon::new(IconName::Search).text_color(muted);
        let list = self.matches(cx).map(|found| {
            let project = self.project.as_ref().unwrap();
            let rows = found.iter().enumerate().map(|(at, &found)| {
                let row = match found {
                    Match::Person(i) => {
                        let p = &project.people[i];
                        let married = p.married_name.as_ref().map(|n| format!(" ({n})")).unwrap_or_default();
                        person_row(("match", i), format!("{}{married}", display_name(p)), years(p), cx)
                    }
                    Match::Source(i) => {
                        person_row(("source match", i), project.sources[i].title.clone(), "source".into(), cx)
                    }
                    Match::Resource(i) => {
                        person_row(("resource match", i), project.resources[i].title.clone(), "resource".into(), cx)
                    }
                };
                row.when(at == self.active, |row| row.bg(cx.theme().accent))
                    .on_click(cx.listener(move |app, _, window, cx| app.click_match(found, window, cx)))
            });
            let rows: Vec<_> = rows.collect();
            let list = div()
                .id("matches")
                .occlude()
                .absolute()
                .top(px(30.0))
                .left_0()
                .w_full()
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .shadow_lg()
                .when(rows.is_empty(), |list| list.child(div().px_2().py_1().text_color(muted).child("Nothing found.")))
                .children(rows)
                .on_mouse_down_out(cx.listener(|app, _, window, cx| app.clear_search(window, cx)));
            deferred(list)
        });
        div()
            .relative()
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
            .child(
                Input::new(&self.search)
                    .id("search")
                    .small()
                    .rounded(px(8.0))
                    .bg(field)
                    .aria_label(SharedString::from("Search"))
                    .prefix(icon),
            )
            .children(list)
    }

    /// The buttons over the tree
    pub fn controls(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{AnyWindowHandle, Bounds, TestAppContext, WindowBounds, WindowOptions};
    use std::fs;
    use std::time::Duration;

    const FAMILY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");

    pub struct Test {
        window: AnyWindowHandle,
        pub app: Entity<App>,
        pub cx: TestAppContext,
    }

    impl Test {
        pub async fn start(dir: &Path, cx: &mut TestAppContext) -> Self {
            let dir = dir.to_path_buf();
            let window = cx.update(|cx| {
                gpui_kit::init(cx);
                super::install(cx);
                settings::change(cx, |settings| settings.told_about_ai = true); // the notice would be in the way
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

        pub fn act<R>(&mut self, act: impl FnOnce(&mut Window, &mut Cx) -> R) -> R {
            let result = self.window.update(&mut self.cx, |_, window, cx| act(window, cx)).unwrap();
            self.settle();
            result
        }

        /// Until nothing moves any more
        pub fn settle(&mut self) {
            for _ in 0..3 {
                self.cx.run_until_parked();
                self.cx.executor().advance_clock(Duration::from_secs(1));
                self.window.update(&mut self.cx, |_, window, cx| window.render_frame(cx)).unwrap();
            }
        }

        pub fn inspected(&mut self) -> Option<Person> {
            self.app.read_with(&self.cx, |app, _| app.inspected().cloned())
        }

        pub fn card(&mut self, id: &str) -> (&'static str, usize) {
            let place = |app: &App, _: &Cx| app.place_of(id).unwrap();
            ("card", self.app.read_with(&self.cx, place))
        }
    }

    #[gpui_kit::test]
    async fn look_at_a_tree_and_edit_a_person(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        test.act(|window, _| window.find("import"));
        let app = test.app.clone();
        test.act(|window, cx| app.update(cx, |app, cx| app.import(Path::new(FAMILY), window, cx))).unwrap();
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
        test.act(|window, cx| window.click("close-panel", cx));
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
    async fn export_a_tree(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        let app = test.app.clone();
        test.act(|window, cx| app.update(cx, |app, cx| app.show_export(window, cx)));
        let to = tempfile::tempdir().unwrap();
        test.act(|window, cx| window.click("export-folder", cx));
        let folder = to.path().to_path_buf();
        test.cx.simulate_path_prompt_response(|_| Some(vec![folder]));
        test.settle();
        test.act(|window, cx| window.click(".gdz", cx));
        test.act(|window, cx| window.click("export", cx));
        test.cx.executor().allow_parking();
        test.settle();
        let made: Vec<_> = to.path().read_dir().unwrap().map(|file| file.unwrap().path()).collect();
        assert_eq!(made.len(), 1);
        assert_eq!(project::ending(&made[0]), "gdz");
        assert!(test.act(|window, _| window.try_find("export")).is_none(), "the window closes");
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

        fs::create_dir(dir.path().join("resources")).unwrap();
        fs::write(dir.path().join("resources/Šiauliai.md"), "").unwrap();
        let app = test.app.clone();
        test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
        test.act(|window, cx| window.click("search", cx));
        test.act(|window, cx| window.input("siau", cx));
        test.act(|window, cx| window.press("enter", cx));
        assert_eq!(test.app.read_with(&test.cx, |app, _| app.source.clone()).unwrap(), "Šiauliai");
    }

    #[gpui_kit::test]
    async fn keep_a_source_and_cite_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Sources", cx));
        test.act(|window, cx| window.click("new-source", cx));
        test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx))).unwrap_err();
        test.act(|window, cx| window.input("Letters: 1944/45", cx)); // the title has the focus
        test.act(|window, cx| window.click("Tree", cx));
        assert!(app.read_with(&test.cx, |app, _| app.form.is_some()), "typed text is not thrown away");
        test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx))).unwrap();
        let text = fs::read_to_string(dir.path().join("sources/Letters 1944 45.md")).unwrap();
        assert!(text.contains("title: \"Letters: 1944/45\"\n"), "{text}");

        let path = dir.path().join("people/Vera Holt.md");
        fs::write(&path, fs::read_to_string(&path).unwrap() + "\nSee [[Letters 1944 45]].\n").unwrap();
        test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
        let (_, vera) = test.card("Vera Holt");
        test.act(|window, cx| window.click(("cited", vera), cx));
        assert_eq!(test.inspected().unwrap().id, "Vera Holt");
        test.act(|window, cx| app.update(cx, |app, cx| app.follow("Letters 1944 45", window, cx)));
        assert_eq!(app.read_with(&test.cx, |app, _| app.source.clone()).unwrap(), "Letters 1944 45");

        test.act(|window, cx| window.click("edit", cx));
        test.act(|window, cx| window.press("escape", cx));
        test.act(|window, cx| window.click("edit", cx)); // closed, as nothing was typed
        test.act(|window, cx| window.click("remove", cx));
        test.act(|window, cx| window.click("ok", cx));
        assert!(dir.path().join(".trash/Letters 1944 45.md").exists());
        assert!(app.read_with(&test.cx, |app, _| app.source.is_none() && app.form.is_none()));
    }

    #[gpui_kit::test]
    async fn list_a_place_to_search(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(FAMILY)).unwrap();
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, cx| window.click("add-resource", cx));
        test.act(|window, cx| window.input("Graves", cx)); // the title has the focus
        test.act(|window, cx| window.click("url", cx));
        test.act(|window, cx| window.input("https://example.org", cx));
        for button in ["graves", "deaths", "login", "save"] {
            test.act(|window, cx| window.click(button, cx));
        }
        let file = tree.join("resources/Graves.md");
        let text = "---\ntitle: Graves\nurl: https://example.org\ncovers: deaths, graves\nlogin: true\n---\n";
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(app.read_with(&test.cx, |app, _| app.source.clone()).unwrap(), "Graves");
        // by hand
        fs::write(&file, text.replace("deaths,", "sermons,")).unwrap();
        test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
        for button in ["edit", "births", "login", "save"] {
            test.act(|window, cx| window.click(button, cx));
        }
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("covers: births, graves, sermons\n") && !text.contains("login"), "{text}");
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, _| assert!(window.try_find("add-resource").is_none()));
    }

    #[gpui_kit::test]
    async fn grow_a_tree_from_nothing(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        let app = test.app.clone();
        let file = |id: &str| fs::read_to_string(dir.path().join(format!("people/{id}.md"))).unwrap();
        test.act(|window, cx| window.click("first-person", cx));
        test.act(|window, cx| window.click("save", cx));
        assert!(app.read_with(&test.cx, |app, _| app.form.is_some()), "a name is needed");
        test.act(|window, cx| window.click("name", cx));
        test.act(|window, cx| window.input("Ann Reed", cx));
        test.act(|window, cx| window.click("save", cx));
        assert_eq!(file("Ann Reed"), "---\nname: Ann Reed\n---\n");
        assert_eq!(test.inspected().unwrap().id, "Ann Reed");

        // a new person takes the typed name along
        for (add, name) in [("add partner", "Bob Reed"), ("add child", "Aaron Reed"), ("add parent", "Zoe Holt")] {
            test.act(|window, cx| window.click(add, cx));
            test.act(|window, cx| window.input(name, cx));
            test.act(|window, cx| window.click("new-relative", cx));
            test.act(|window, cx| window.press("enter", cx));
            assert_eq!(test.inspected().unwrap().id, "Ann Reed", "stays with the person");
            let card = test.card(name);
            test.act(|window, _| window.find(card));
        }
        assert!(file("Ann Reed").contains("partners:\n  - \"[[Bob Reed]]\"\nparents:\n  - \"[[Zoe Holt]]\"\n"));
        let child = "---\nname: Aaron Reed\nparents:\n  - \"[[Ann Reed]]\"\n  - \"[[Bob Reed]]\"\n---\n";
        assert_eq!(file("Aaron Reed"), child, "the only partner is the other parent");

        // someone who is in the tree already, but not their own grandparent
        test.act(|window, cx| window.click("add parent", cx));
        test.act(|window, cx| window.input("aaron", cx));
        test.act(|window, cx| window.press("enter", cx));
        assert_eq!(test.inspected().unwrap().parents.len(), 1);
        test.act(|window, cx| window.press("escape", cx));
        assert!(app.read_with(&test.cx, |app, _| matches!(app.panel, Side::Person)));

        // a partner with a common child stays one
        let place = |test: &mut Test, id| test.card(id).1;
        let (aaron, bob) = (place(&mut test, "Aaron Reed"), place(&mut test, "Bob Reed"));
        test.act(|window, cx| window.hover(("Partners", bob), cx));
        assert!(test.act(|window, _| window.try_find(SharedString::from(format!("unlink partner {bob}")))).is_none());
        test.act(|window, cx| window.hover(("Children", aaron), cx));
        test.act(|window, cx| window.click(SharedString::from(format!("unlink child {aaron}")), cx));
        assert_eq!(file("Aaron Reed"), "---\nname: Aaron Reed\nparents:\n  - \"[[Bob Reed]]\"\n---\n");
        test.act(|window, cx| window.hover(("Partners", bob), cx));
        test.act(|window, cx| window.click(SharedString::from(format!("unlink partner {bob}")), cx));
        assert!(!file("Ann Reed").contains("partners"));
    }

    #[gpui_kit::test]
    async fn remove_people(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        let app = test.app.clone();
        let card = test.card("Edith Marsh");
        test.act(|window, cx| window.click(card, cx));
        test.act(|window, cx| window.click("edit", cx));
        test.act(|window, cx| window.click("remove", cx));
        assert!(dir.path().join("people/Edith Marsh.md").exists(), "asks first");
        test.act(|window, cx| window.click("ok", cx));
        assert!(dir.path().join(".trash/Edith Marsh.md").exists());
        assert!(test.inspected().is_none());

        // whoever is on the screen, down to the last one
        while let Some(id) = app.read_with(&test.cx, |app, _| app.people().first().map(|p| p.id.clone())) {
            test.act(|window, cx| app.update(cx, |app, cx| app.remove(PEOPLE, &id, window, cx))).unwrap();
        }
        test.act(|window, _| window.find("first-person"));
    }

    #[gpui_kit::test]
    async fn preferences_cover_the_window(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        test.act(|window, cx| window.press("secondary-,", cx));
        test.act(|window, cx| window.click("Dark", cx));
        test.act(|window, cx| window.click("Solarized Dark", cx));
        test.act(|_, cx| assert_eq!(cx.theme().theme_name(), "Solarized Dark"));
        test.act(|window, cx| window.click("Text", cx));
        assert!(test.act(|window, _| window.try_find("Solarized Dark")).is_none());
        test.act(|window, _| window.find("font"));
        test.act(|window, cx| window.press("secondary-f", cx)); // does not reach what is underneath
        test.act(|window, cx| window.input("zukas", cx));
        test.act(|window, cx| window.press("escape", cx));
        assert!(test.act(|window, _| window.try_find("font")).is_none());
        let app = test.app.clone();
        assert!(test.act(|_, cx| app.read(cx).matches(cx)).is_none());
    }
}
