//! The view Research, made to stand beside the user's AI app: the tree coloured by how far the research is, and a panel with
//! what waits for the user, what goes back and forth between the AI and Heartwood, one person, and where was searched.

use crate::activity::{self, Call, ago, doing};
use crate::app::{App, Outcome, View};
use crate::attach::Attachment;
use crate::feedback::{self, Item};
use crate::log::{self, Log, Question, Search};
use crate::parts::{card, count, heading, person_row, small, title};
use crate::person::PANEL_WIDTH;
use crate::progress::{self, Progress, Stage};
use crate::project::{self, Person, Project};
use crate::proposals::{self, Proposal, State};
use crate::settings;
use crate::tree::{Go, display_name, years};
use crate::{preferences, web};
use gpui_kit::TestSupportExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Selectable, Sizable, StyledExt, WindowExt};
use gpui_kit::{
    AnyElement, App as Cx, AppContext, ClipboardItem, Context, Div, Entity, ExternalPaths, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Pixels, Role, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px, relative,
};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Beside a chat there is no room for the tree and the panel side by side
const NARROW: Pixels = px(900.0);
/// How many requests are listed
const LISTED: usize = 200;
/// Someone whom the AI asked about this long ago is marked in the tree, in milliseconds
const BUSY: u64 = 90_000;

const STAGES: [(Stage, &str); 5] = [
    (Stage::Waiting, "Needs you"),
    (Stage::Verified, "Verified"),
    (Stage::Partly, "Partly proven"),
    (Stage::Searched, "Searched"),
    (Stage::New, "Not researched"),
];

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Todo,
    Activity,
    Person,
    Sources,
}

pub struct Research {
    pub tab: Tab,
    pub proposals: Vec<Proposal>,
    /// One for each person of the project
    pub progress: Vec<Progress>,
    calls: Vec<Call>,
    /// What the AI missed in Heartwood, and how often
    feedback: Vec<(Item, usize)>,
    /// The request that is shown in full
    open_call: Option<String>,
    /// The file and the question that is being answered
    answering: Option<(String, String)>,
    answer: Entity<InputState>,
    /// Files for the AI are being looked at or copied
    copying: bool,
    /// How the file with the requests was when it was read
    seen: Option<(SystemTime, u64)>,
    /// When this window was opened, as the requests have it
    since: u64,
    /// What waited for the user when it was last looked at. None right after a tree was opened.
    known: Option<HashSet<String>>,
    _subscription: Subscription,
}

/// A proposal or a question that waits for the user
pub struct Need {
    /// Tells it apart from the others
    key: String,
    title: String,
    /// The id of whom it is about, if they are in the tree
    person: Option<String>,
}

/// The notification about what is new: the next one takes its place
struct News;

pub fn need_you(number: usize) -> String {
    count(number, "thing needs you", "things need you")
}

pub fn color(stage: Stage, cx: &Cx) -> Hsla {
    let theme = cx.theme();
    match stage {
        Stage::Waiting => theme.warning,
        Stage::Verified => theme.success,
        Stage::Partly => theme.blue,
        Stage::Searched => theme.cyan,
        Stage::New => theme.muted_foreground.opacity(0.55),
    }
}

/// What a card of the tree shows in this view
#[derive(Clone)]
pub struct Mark {
    pub stage: Stage,
    pub caption: String,
    /// The AI works on this person now
    pub busy: bool,
}

impl Research {
    pub fn new(window: &mut Window, cx: &mut Context<App>) -> Self {
        let answer = cx.new(|cx| InputState::new(window, cx).placeholder("Your answer"));
        let subscription = cx.subscribe_in(&answer, window, |app, _, event, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                app.save_answer(None, window, cx);
            }
        });
        // the AI works while the user looks at both windows, and neither is clicked
        cx.spawn_in(window, async move |app, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if app.update_in(cx, |app, window, cx| app.watch(window, cx)).is_err() {
                    return; // the window was closed
                }
            }
        })
        .detach();
        Research {
            tab: Tab::Todo,
            proposals: Vec::new(),
            progress: Vec::new(),
            calls: Vec::new(),
            feedback: Vec::new(),
            open_call: None,
            answering: None,
            answer,
            copying: false,
            seen: None,
            since: activity::now(),
            known: None,
            _subscription: subscription,
        }
    }

    /// Another tree was opened
    pub fn open(&mut self, tree: &Path) {
        (self.tab, self.open_call, self.answering, self.seen) = (Tab::Todo, None, None, None);
        self.known = None;
        self.calls = activity::list(tree, LISTED);
        self.feedback = feedback::list(tree);
    }

    /// After the files were read
    pub fn measure(&mut self, project: &Project) {
        self.proposals = proposals::list(&project.path);
        self.progress = progress::all(project, &self.proposals);
    }

    pub fn marks(&self, people: &[Person]) -> Vec<Mark> {
        // the last one it asked about, also while it reads a page for them
        let asked = self.calls.iter().rev().take_while(|call| recent(call)).map(Call::subject);
        let busy = asked.into_iter().find(|id| people.iter().any(|p| p.id == *id));
        let mark = |(p, now): (&Person, &Progress)| Mark {
            stage: now.stage,
            caption: now.caption(),
            busy: busy.as_ref() == Some(&p.id),
        };
        people.iter().zip(&self.progress).map(mark).collect()
    }
}

fn recent(call: &Call) -> bool {
    call.is_running() || activity::now().saturating_sub(call.answer.as_ref().map_or(call.at, |answer| answer.at)) < BUSY
}

/// How a program calls itself, for people: "claude-ai" is the desktop app
fn app_name(by: &str) -> String {
    match by {
        "" => "AI".into(),
        "claude-ai" => "Claude".into(),
        "claude-code" => "Claude Code".into(),
        by if by.starts_with("local-agent-mode") => "Claude".into(), // the desktop app when it works on a task
        "codex-mcp-client" => "Codex".into(),
        by => by.into(),
    }
}

// ---------- what can be done ----------

impl App {
    /// Looks once a second if the AI has asked or changed something
    fn watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // while a form is open nothing is read again, and nothing is in the way of typing
        if self.project.is_none() || self.form.is_some() {
            return;
        }
        let tree = self.dir();
        let about = activity::file(&tree).ok().and_then(|file| std::fs::metadata(file).ok());
        let seen = about.and_then(|about| Some((about.modified().ok()?, about.len())));
        if seen != self.research.seen {
            let answered = |calls: &[Call]| {
                let writes = ["propose", "suggest_resource", "log_research", "write_note"];
                let mut done =
                    calls.iter().filter(|call| call.answer.is_some() && writes.contains(&call.tool.as_str()));
                done.next_back().map(|call| call.id.clone())
            };
            let (first, before) = (self.research.known.is_none(), answered(&self.research.calls));
            self.research.calls = activity::list(&tree, LISTED);
            self.research.feedback = feedback::list(&tree);
            self.research.seen = seen;
            if !first && before != answered(&self.research.calls) {
                let outcome = self.reload();
                self.report(outcome, window, cx);
            }
            cx.notify();
        } else if self.view == View::Research && self.research.calls.iter().rev().take(8).any(recent) {
            cx.notify(); // the times go on
        }
        self.tell_news(window, cx);
    }

    /// Says what has come to wait for the user, all of it in one notification that goes by itself after 5 seconds
    fn tell_news(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let needs = self.needs();
        let total = needs.len();
        let known = self.research.known.replace(needs.iter().map(|need| need.key.clone()).collect());
        let Some(known) = known else { return }; // the badge has what waited before
        let mut new: Vec<Need> = needs.into_iter().filter(|need| !known.contains(&need.key)).collect();
        let (title, person) = match new.len() {
            0 => return,
            1 => {
                let Need { title, person, .. } = new.remove(0);
                (title, person)
            }
            n => (format!("{n} new proposals and questions"), None),
        };
        let app = cx.entity().downgrade();
        let icon = Icon::new(IconName::Bot).text_color(color(Stage::Waiting, cx));
        let news = Notification::new().id::<News>().icon(icon).title(title).message(need_you(total));
        let news = news.on_click(move |_, window, cx| {
            app.update(cx, |app, cx| app.show_need(person.as_deref(), window, cx)).ok();
        });
        window.push_notification(news, cx);
    }

    /// Opens what waits: beside whom it is about, or in the list
    fn show_need(&mut self, person: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.show(View::Research, window, cx);
        if self.view != View::Research {
            return; // something typed is not saved yet
        }
        match person.and_then(|id| self.place_of(id)) {
            Some(i) => self.click_person(i, window, cx),
            None => self.show_tab(Tab::Todo, cx),
        }
    }

    fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.research.tab = tab;
        cx.notify();
    }

    fn mark_verified(&mut self, id: &str) -> Outcome {
        let file = project::file(&self.dir(), project::PEOPLE, id)?;
        project::save(&file, &vec![("verified", Some(crate::dates::today()))], None)?;
        self.reload()
    }

    /// Without a text, what was typed is the answer
    fn save_answer(&mut self, text: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.research.answer.read(cx).value().trim().to_string();
        let text = text.map_or(typed, String::from);
        let Some((file, question)) = self.research.answering.clone().filter(|_| !text.is_empty()) else { return };
        let outcome = log::answer(&self.dir(), &file, &question, &text);
        if outcome.is_ok() {
            self.research.answering = None;
        }
        self.focus.focus(window, cx);
        let outcome = outcome.and_then(|()| self.reload());
        self.report(outcome, window, cx);
    }

    fn choose_attached(&mut self, directories: bool, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: !directories, directories, multiple: true, prompt: None };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |app, cx| {
            let Ok(answer) = answer.await else { return };
            let done = app.update_in(cx, |app, window, cx| match answer {
                Ok(paths) => app.attach_files(paths.unwrap_or_default(), window, cx),
                Err(e) => app.report(Err(e.to_string()), window, cx),
            });
            done.ok(); // the window was closed
        })
        .detach();
    }

    /// Copies files and folders to where the AI can read them
    fn attach_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.research.copying {
            return;
        }
        self.research.copying = true;
        let tree = self.dir();
        let copied = cx.background_spawn(async move {
            let copy = |path: &PathBuf| Attachment::new(path).and_then(|new| new.copy(&tree));
            paths.iter().map(copy).collect::<Vec<Result<Vec<String>, String>>>()
        });
        cx.spawn_in(window, async move |app, cx| {
            let copied = copied.await;
            let done = app.update_in(cx, |app, window, cx| {
                app.research.copying = false;
                let mut files = 0;
                for copied in copied {
                    match copied {
                        Ok(names) => files += names.len(),
                        Err(e) => app.report(Err(e), window, cx),
                    }
                }
                if files > 0 {
                    copy_words("Read the documents that I gave you in Heartwood.", window, cx);
                    let text = format!(
                        "{} for the AI. Now paste into your chat: the words are copied.",
                        count(files, "file is ready", "files are ready")
                    );
                    window.push_notification(Notification::success(text), cx);
                }
                cx.notify();
            });
            done.ok(); // the window was closed
        })
        .detach();
        cx.notify();
    }
}

fn copy_words(words: &str, _: &mut Window, cx: &mut Cx) {
    cx.write_to_clipboard(ClipboardItem::new_string(words.into()));
}

/// Heartwood can't write into the chat of another app, so the user pastes what to say
fn say(id: &'static str, label: impl Into<SharedString>, words: String) -> Button {
    let button = Button::new(id).label(label).icon(Icon::new(IconName::Copy)).tooltip(format!("Copies: {words}"));
    button.on_click(move |_, window, cx| {
        copy_words(&words, window, cx);
        window.push_notification(Notification::success("Copied. Paste it into the chat with your AI."), cx);
    })
}

// ---------- what is on the screen ----------

impl App {
    pub fn research_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let room = self.room(window);
        let narrow = room.width < NARROW;
        let mut tree = room;
        if narrow {
            tree.height = room.height * 0.42;
        } else {
            tree.width -= PANEL_WIDTH;
        }
        let marks = self.research.marks(self.people());
        let canvas = self.canvas(marks, tree, window, cx);
        let border = cx.theme().border;
        let canvas = div()
            .relative()
            .flex_none()
            .w(tree.width)
            .h(tree.height)
            .overflow_hidden()
            .child(canvas)
            .child(self.legend(cx))
            .child(self.controls(cx));
        let panel = div().flex_1().min_w_0().min_h_0().v_flex().border_color(border);
        let panel = if narrow { panel.w_full().border_t_1() } else { panel.h_full().border_l_1() };
        let page = match self.research.tab {
            Tab::Todo => self.todo(cx).into_any_element(),
            Tab::Activity => self.requests(cx).into_any_element(),
            Tab::Person => match self.tree.inspecting {
                Some(i) => self.researched(i, cx).into_any_element(),
                None => self.todo(cx).into_any_element(),
            },
            Tab::Sources => self.searched_places(cx).into_any_element(),
        };
        // each tab and each person starts at the top
        let place = SharedString::from(format!("research {} {:?}", self.research.tab as usize, self.tree.inspecting));
        let over = cx.theme().drop_target;
        let page = div().size_full().px_4().pb_6().pt_1().child(page).overflow_y_scrollbar().id(place);
        let panel = panel
            .id("research-panel")
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over))
            .on_drop(cx.listener(|app, files: &ExternalPaths, window, cx| {
                app.attach_files(files.paths().to_vec(), window, cx);
            }))
            .child(self.tabs(cx))
            .child(div().flex_1().min_h_0().child(page))
            .children(self.now(cx));
        div().size_full().flex().when(narrow, |view| view.flex_col()).child(canvas).child(panel)
    }

    fn waiting(&self) -> impl Iterator<Item = &Proposal> {
        self.research.proposals.iter().filter(|p| p.state == State::Waiting)
    }

    fn open_questions(&self) -> impl Iterator<Item = (&Log, &Question)> {
        let logs = self.project.iter().flat_map(|project| &project.logs);
        logs.flat_map(|log| log.open_questions().map(move |question| (log, question)))
    }

    /// All that the user has to decide or answer
    pub fn needs(&self) -> Vec<Need> {
        let id = |i: usize| self.people()[i].id.clone();
        let questions = self.open_questions().map(|(log, question)| Need {
            key: format!("{} {}", log.id, question.text),
            title: format!("Question: {}", self.subject_of(log)),
            person: log.person.map(id),
        });
        let proposals = self.waiting().map(|p| Need {
            key: format!("#{}", p.number),
            title: format!("Proposal: {}", self.headline(p)),
            person: progress::about(p, self.people()).first().copied().map(id),
        });
        questions.chain(proposals).collect()
    }

    /// Whom a log is about
    fn subject_of(&self, log: &Log) -> String {
        match log.person {
            Some(i) => display_name(&self.people()[i]).to_string(),
            None if log.about.is_empty() => "The whole tree".into(),
            None => log.about.clone(),
        }
    }

    /// What the colours mean, over the tree
    fn legend(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let progress = &self.research.progress;
        let verified = self.people().iter().filter(|p| p.verified).count();
        let text = format!("{verified} of {} verified", count(progress.len(), "person", "people"));
        let items = STAGES.map(|(stage, name)| {
            let number = progress.iter().filter(|now| now.stage == stage).count();
            let dot = div().size(px(9.0)).rounded_sm().bg(color(stage, cx));
            (number > 0).then(|| div().h_flex().gap_1().child(dot).child(format!("{name} {number}")))
        });
        div()
            .absolute()
            .top_2()
            .left_2()
            .max_w(relative(0.96))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(cx.theme().background.opacity(0.9))
            .flex()
            .flex_wrap()
            .gap_x_3()
            .text_size(px(12.5))
            .text_color(cx.theme().muted_foreground)
            .child(div().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground).child(text))
            .children(items.into_iter().flatten())
    }

    fn tabs(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let todo = self.needs().len();
        let todo = if todo > 0 { format!("Needs you ({todo})") } else { "Needs you".into() };
        let person = self.inspected().map(|p| (Tab::Person, "tab-person", display_name(p).to_string()));
        let tabs = [
            Some((Tab::Todo, "tab-todo", todo)),
            Some((Tab::Activity, "tab-activity", "Activity".into())),
            Some((Tab::Sources, "tab-sources", "Searched".into())),
            person,
        ];
        let on = match self.research.tab {
            Tab::Person if self.tree.inspecting.is_none() => Tab::Todo,
            tab => tab,
        };
        let tabs = tabs.into_iter().flatten().map(|(tab, id, label)| {
            let button = Button::new(id).ghost().small().label(label).selected(tab == on);
            button.on_click(cx.listener(move |app, _, _, cx| app.show_tab(tab, cx)))
        });
        let tabs: Vec<_> = tabs.collect();
        div().flex_none().h_flex().flex_wrap().gap_1().px_3().py_2().children(tabs)
    }

    /// The last request, at the bottom of every tab
    fn now(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let call = self.research.calls.last().filter(|_| self.research.tab != Tab::Activity)?;
        let theme = cx.theme();
        let text = format!("{}: {} {}", app_name(&call.by), doing(&call.tool), self.subject(call));
        let line = div()
            .id("now")
            .role(Role::Button)
            .cursor_pointer()
            .flex_none()
            .h_flex()
            .gap_2()
            .px_4()
            .py_2()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.title_bar)
            .hover(|style| style.bg(theme.accent))
            .children(call.is_running().then(|| Spinner::new().small()))
            .child(div().flex_1().min_w_0().truncate().child(text))
            .child(small(ago(call.at), cx).flex_none());
        Some(line.on_click(cx.listener(|app, _, _, cx| app.show_tab(Tab::Activity, cx))))
    }

    // ---------- needs you ----------

    fn todo(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let logs = self.project.as_ref().map_or(&[][..], |project| &project.logs);
        let new = logs.is_empty() && self.research.calls.is_empty() && self.research.proposals.is_empty();
        let questions: Vec<_> =
            self.open_questions().map(|(log, question)| self.question(log, question, true, cx)).collect();
        let waiting: Vec<AnyElement> = self.waiting().map(|p| self.proposal(p, cx)).collect();
        let decided = self.research.proposals.iter().rev().filter(|p| p.state != State::Waiting).take(30);
        let decided: Vec<AnyElement> = decided.map(|p| self.proposal(p, cx)).collect();
        let nothing = !new && questions.is_empty() && waiting.is_empty();
        let nothing = nothing.then(|| small("Nothing to decide or answer.", cx));
        let part = |name: &'static str, cards: Vec<AnyElement>| {
            (!cards.is_empty()).then(|| div().v_flex().gap_2().child(heading(name)).children(cards))
        };
        let attach = [("attach-files", "Files", false), ("attach-folder", "A folder", true)];
        let attach = attach.map(|(id, label, folder)| {
            let button = Button::new(id).small().label(label).disabled(self.research.copying);
            button.on_click(cx.listener(move |app, _, window, cx| app.choose_attached(folder, window, cx)))
        });
        let text = small("Scans, books and pages for the AI to read. You can also drop them here.", cx);
        let attach = div().h_flex().gap_2().child(text.flex_1().min_w_0()).children(attach);
        div()
            .v_flex()
            .gap_4()
            .children(self.outdated(cx))
            .children(self.last_session(cx))
            .children(new.then(|| self.connect(cx)))
            .children(self.no_resources(cx))
            .children(nothing)
            .children(part("Questions", questions))
            .children(part("Proposals", waiting))
            .child(div().v_flex().gap_2().pt_2().border_t_1().border_color(cx.theme().border).child(attach))
            .children(part("Decided", decided))
    }

    /// Before an AI was there for the first time
    fn connect(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        let text = "Use Claude, ChatGPT or another AI app on this computer. It searches archives for the people of this \
                    tree and proposes what to add. You see here what it does, and nothing changes until you accept it.";
        let how = Button::new("connect").primary().label("Connect an app");
        let how = how.on_click(|_, window, cx| preferences::open_integrations(window, cx));
        card(cx)
            .border_color(cx.theme().primary)
            .child(div().font_weight(FontWeight::BOLD).child("Let an AI research your tree"))
            .child(div().text_color(muted).child(text))
            .child(div().flex().flex_wrap().gap_2().child(how).child(say(
                "say-start",
                "What to say then",
                "Go on with the research of my family tree in Heartwood.".into(),
            )))
    }

    fn no_resources(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        self.resources().is_empty().then(|| {
            let add = Button::new("add-resource").small().label("Add a resource");
            let add = add.on_click(cx.listener(|app, _, window, cx| app.new_resource(window, cx)));
            let suggest = "Suggest places where records of my family in Heartwood can be searched.";
            let text = "The AI begins with websites that you list: an index of marriages, death records, photos of graves, an \
                        archive. There are none yet.";
            card(cx)
                .child(div().font_weight(FontWeight::BOLD).child("Where may the AI search?"))
                .child(div().text_color(cx.theme().muted_foreground).child(text))
                .child(div().flex().flex_wrap().gap_2().child(add).child(
                    say("say-suggest", "Let the AI suggest some", suggest.into()).small(),
                ))
        })
    }

    /// The AI app started its Heartwood before the update, and keeps it until it is closed itself
    fn outdated(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let call = self.research.calls.last()?;
        (call.at >= self.research.since && call.built < settings::built()).then(|| {
            let app = app_name(&call.by);
            let text = format!(
                "Quit {app} completely and start it again. If this stays, connect it once more in Preferences, \"Integrations\"."
            );
            let open = Button::new("outdated").small().label("Integrations");
            let open = open.on_click(|_, window, cx| preferences::open_integrations(window, cx));
            card(cx)
                .border_color(cx.theme().warning)
                .child(div().font_weight(FontWeight::BOLD).child(format!("{app} still uses an older Heartwood")))
                .child(div().text_color(cx.theme().muted_foreground).child(text))
                .child(div().flex().child(open))
        })
    }

    /// Where the work was left, which is also what the AI reads first
    fn last_session(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let logs = &self.project.as_ref()?.logs;
        let day = progress::last_day(logs);
        let last: Vec<&Log> = logs.iter().filter(|log| !day.is_empty() && log.updated == day).collect();
        let by = app_name(&last.first()?.by);
        let rows = last.iter().take(5).map(|log| {
            let next = if log.next.is_empty() { "nothing left to search".into() } else { log.next.clone() };
            let text = div().v_flex().child(self.link_to(log, cx)).child(small(self.for_user(&next), cx));
            text.into_any_element()
        });
        let rows: Vec<_> = rows.collect();
        let more = last.len().saturating_sub(rows.len());
        let more = (more > 0).then(|| small(format!("and {}", count(more, "more person", "more people")), cx));
        let go = say("say-go-on", "Go on", "Go on with the research of my family tree in Heartwood.".into()).small();
        let head =
            div().flex_1().min_w_0().font_weight(FontWeight::BOLD).child(format!("Last worked on {day} by {by}"));
        Some(
            card(cx)
                .p_3()
                .bg(cx.theme().accent.opacity(0.35))
                .child(div().h_flex().gap_2().child(head).child(go))
                .children(rows)
                .children(more),
        )
    }

    /// The name of whom a log is about. A click shows them.
    fn link_to(&self, log: &Log, cx: &mut Context<Self>) -> AnyElement {
        let name = self.subject_of(log);
        let Some(i) = log.person else { return div().child(name).into_any_element() };
        div()
            .id(SharedString::from(format!("about {}", log.id)))
            .cursor_pointer()
            .text_color(cx.theme().link)
            .child(name)
            .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx)))
            .into_any_element()
    }

    /// A text of the AI's without the signs of links
    fn for_user(&self, text: &str) -> String {
        text.replace("[[", "").replace("]]", "")
    }

    fn question(&self, log: &Log, question: &Question, named: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = (log.id.clone(), question.text.clone());
        let id = |name: &str| SharedString::from(format!("{name} {} {}", key.0, key.1));
        let below = if self.research.answering.as_ref() == Some(&key) {
            let save = Button::new(id("save")).primary().small().label("Save");
            let save = save.on_click(cx.listener(|app, _, window, cx| app.save_answer(None, window, cx)));
            let field = Input::new(&self.research.answer).id("answer-text").small().aria_label("Your answer");
            div().h_flex().gap_2().child(div().flex_1().min_w_0().child(field)).child(save)
        } else {
            let (this, other) = (key.clone(), key.clone());
            let answer = Button::new(id("answer")).primary().small().label("Answer");
            let answer = answer.on_click(cx.listener(move |app, _, window, cx| {
                app.research.answering = Some(this.clone());
                app.research.answer.update(cx, |field, cx| {
                    field.set_value("", window, cx);
                    field.focus(window, cx);
                });
                cx.notify();
            }));
            let unknown = Button::new(id("unknown")).small().label("I don't know");
            let unknown = unknown.on_click(cx.listener(move |app, _, window, cx| {
                app.research.answering = Some(other.clone());
                app.save_answer(Some("The user does not know"), window, cx);
            }));
            div().h_flex().gap_2().child(answer).child(unknown)
        };
        card(cx)
            .p_3()
            .when(named, |card| card.child(self.link_to(log, cx)))
            .child(self.show_note(format!("question {} {}", key.0, key.1), &question.text, cx))
            .child(below)
            .into_any_element()
    }

    // ---------- back and forth ----------

    /// Whom or what a request is about, by the names that the user knows
    fn subject(&self, call: &Call) -> String {
        self.for_user(&call.subject())
    }

    /// The latest first
    fn requests(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let calls: Vec<AnyElement> = self.research.calls.iter().rev().map(|call| self.request(call, cx)).collect();
        let none = calls.is_empty().then(|| {
            let text = "Every request of the AI appears here the moment it is made, with what Heartwood answered.";
            div().v_flex().gap_4().child(small(text, cx)).child(self.connect(cx))
        });
        let clear = (!calls.is_empty()).then(|| {
            let clear = Button::new("clear-activity").ghost().small().label("Clear the list");
            let clear = clear.on_click(cx.listener(|app, _, window, cx| {
                let outcome = activity::clear(&app.dir());
                app.research.calls.clear();
                app.report(outcome, window, cx);
            }));
            div().flex().justify_end().child(clear)
        });
        div().v_flex().children(self.feedback(cx)).children(none).children(calls).children(clear)
    }

    /// What would make Heartwood better for the AI. The user passes it on, or not.
    fn feedback(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let items = &self.research.feedback;
        let report = feedback::report(items);
        let copy = Button::new("copy-feedback").small().label("Copy").icon(Icon::new(IconName::Copy));
        let copy = copy.on_click(move |_, window, cx| {
            copy_words(&report, window, cx);
            window.push_notification(Notification::success("Copied. Paste it to whoever works on Heartwood."), cx);
        });
        let clear = Button::new("clear-feedback").ghost().small().label("Clear");
        let clear = clear.on_click(cx.listener(|app, _, window, cx| {
            let outcome = feedback::clear(&app.dir());
            app.research.feedback = feedback::list(&app.dir());
            app.report(outcome, window, cx);
        }));
        let lines = items.iter().rev().take(5).map(|(item, times)| small(item.line(*times), cx).line_clamp(3));
        let lines: Vec<_> = lines.collect();
        let more = items.len().saturating_sub(lines.len());
        let more = (more > 0).then(|| small(format!("and {more} more"), cx));
        let text = "What the AI missed in Heartwood, and calls that failed. It stays on this computer. Names from your tree are \
                    taken out, but read it before you pass it on.";
        (!items.is_empty()).then(|| {
            let head = format!("Feedback about Heartwood ({})", items.len());
            let head = div().flex_1().min_w_0().font_weight(FontWeight::BOLD).child(head);
            card(cx)
                .p_3()
                .mb_3()
                .child(div().h_flex().gap_2().child(head).child(clear).child(copy))
                .child(small(text, cx))
                .children(lines)
                .children(more)
        })
    }

    fn request(&self, call: &Call, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, danger, accent, border) = (theme.muted_foreground, theme.danger, theme.accent, theme.border);
        let open = self.research.open_call.as_ref() == Some(&call.id);
        let failed = call.answer.as_ref().is_some_and(|answer| answer.failed);
        let state = match (&call.answer, call.is_running()) {
            (None, true) => Spinner::new().small().into_any_element(),
            (None, false) => small("no answer", cx).into_any_element(),
            _ => small(call.took().unwrap_or_default(), cx).into_any_element(),
        };
        let subject = Some(self.subject(call)).filter(|subject| !subject.is_empty());
        let head = div()
            .h_flex()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(doing(&call.tool).to_string()))
            .child(state)
            .child(small(ago(call.at), cx).flex_none());
        let first = call.answer.as_ref().map(|answer| {
            let line = answer.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
            let pictures = (answer.pictures > 0).then(|| count(answer.pictures, "picture", "pictures"));
            let line = pictures.into_iter().chain(Some(line.to_string()).filter(|line| !line.is_empty()));
            format!("← {}", self.for_user(&line.collect::<Vec<_>>().join(", ")))
        });
        let id = call.id.clone();
        let row = div()
            .id(SharedString::from(format!("call {id}")))
            .role(Role::Button)
            .aria_label(doing(&call.tool).to_string())
            .test_support()
            .tab_index(0)
            .cursor_pointer()
            .v_flex()
            .px_2()
            .py(px(6.0))
            .rounded_md()
            .hover(|style| style.bg(accent.opacity(0.6)))
            .child(head)
            .children(subject.map(|subject| small(format!("→ {subject}"), cx).truncate()))
            .children(
                first
                    .filter(|_| !open)
                    .map(|first| small(first, cx).truncate().when(failed, |line| line.text_color(danger))),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                let open = app.research.open_call.as_ref() == Some(&id);
                app.research.open_call = (!open).then(|| id.clone());
                cx.notify();
            }));
        let whole = open.then(|| {
            let block = |label: String, text: String| {
                let lines = text.lines().map(|line| div().min_h(px(16.0)).child(line.to_string())).collect::<Vec<_>>();
                div()
                    .v_flex()
                    .gap_1()
                    .child(div().text_color(muted).child(label))
                    .child(div().p_2().rounded_md().bg(accent.opacity(0.35)).text_size(px(12.5)).children(lines))
            };
            let asked = serde_json::to_string_pretty(&call.input).unwrap_or_default();
            let asked = block(format!("{} asked: {}", app_name(&call.by), call.tool), asked);
            let answer = call.answer.as_ref().map(|answer| {
                let pictures = match answer.pictures {
                    0 => String::new(),
                    n => format!(" with {}", count(n, "picture", "pictures")),
                };
                block(format!("Heartwood answered{pictures}"), answer.text.clone())
            });
            div().v_flex().gap_2().px_2().pb_3().child(asked).children(answer)
        });
        div().border_b_1().border_color(border).child(row).children(whole).into_any_element()
    }

    // ---------- one person ----------

    fn researched(&self, i: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = &self.people()[i];
        let now = self.research.progress.get(i).cloned().unwrap_or_default();
        let log = self.project.as_ref().and_then(|project| progress::log_of(project, i));
        let theme = cx.theme();
        let (muted, success) = (theme.muted_foreground, theme.success);
        let name = display_name(p).to_string();
        let facts = ["Name", "Birth", "Parents"].into_iter().zip(now.proven).map(|(fact, proven)| {
            let (text, ink) = if proven { ("proven", success) } else { ("no evidence yet", muted) };
            div().h_flex().justify_between().child(fact).child(div().text_color(ink).child(text))
        });
        let facts: Vec<_> = facts.collect();
        let open = Button::new("open-in-tree").small().label("Open in the tree");
        let open = open.on_click(cx.listener(|app, _, window, cx| app.show(View::Tree, window, cx)));
        let gaps = (now.proven == [true; 3] && !p.verified && !now.gaps.is_empty())
            .then(|| small(format!("Ready to verify, but: {}", now.gaps.join(", ")), cx));
        let words = if now.proven == [true; 3] {
            say("say-person", "Find relatives", format!("Find relatives of {} in my Heartwood tree.", p.id)).small()
        } else {
            say("say-person", "Verify", format!("Verify {} in my Heartwood tree.", p.id)).small()
        };
        let verify = (now.proven == [true; 3] && !p.verified).then(|| {
            let id = p.id.clone();
            let verify = Button::new("mark-verified").small().primary().label("Mark as verified");
            verify.on_click(cx.listener(move |app, _, window, cx| {
                let outcome = app.mark_verified(&id);
                app.report(outcome, window, cx);
            }))
        });
        let about = |p: &&Proposal| progress::about(p, self.people()).contains(&i);
        let (waiting, decided): (Vec<_>, Vec<_>) =
            self.research.proposals.iter().filter(about).partition(|p| p.state == State::Waiting);
        let waiting: Vec<_> = waiting.into_iter().map(|p| self.proposal(p, cx)).collect();
        let decided: Vec<_> = decided.into_iter().rev().map(|p| self.proposal(p, cx)).collect();
        let part = |name: &'static str, rows: Vec<AnyElement>| {
            (!rows.is_empty()).then(|| div().v_flex().gap_2().child(heading(name)).children(rows))
        };
        let mut parts = vec![part("Proposals", waiting)];
        if let Some(log) = log {
            let questions = log.questions.iter().map(|question| match &question.answer {
                None => self.question(log, question, false, cx),
                Some(answer) => {
                    let text = div().child(self.for_user(&question.text));
                    div().child(text).child(small(self.for_user(answer), cx)).into_any_element()
                }
            });
            parts.push(part("Questions", questions.collect()));
            let next = Some(self.for_user(&log.next)).filter(|next| !next.is_empty());
            parts.push(part("Next step", next.map(|next| div().child(next).into_any_element()).into_iter().collect()));
            let notes =
                log.notes.iter().enumerate().map(|(n, note)| {
                    self.show_note(format!("research note {} {n}", log.id), note, cx).into_any_element()
                });
            parts.push(part("Notes of the AI", notes.collect()));
            let searched = log.searched.iter().enumerate().map(|(n, s)| self.search(n, s, None, cx));
            parts.push(part("Searched", searched.collect()));
        }
        parts.push(part("Decided", decided));
        div()
            .v_flex()
            .gap_4()
            .child(div().v_flex().gap_1().child(title(name)).child(small(years(p), cx)))
            .child(div().flex().flex_wrap().gap_2().children(verify).child(words).child(open))
            .child(div().v_flex().gap_1().children(facts).children(gaps))
            .children(parts.into_iter().flatten())
    }

    /// One line about where was searched: with the place, or with the person under the heading of a place
    fn search(&self, n: usize, search: &Search, person: Option<usize>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let ink = match search.result.as_str() {
            "found" => theme.success,
            "nothing found" => theme.muted_foreground,
            _ => theme.warning,
        };
        let link = theme.link;
        let place = match person {
            Some(i) => div()
                .id(("searched for", i * 1000 + n))
                .cursor_pointer()
                .text_color(link)
                .child(display_name(&self.people()[i]).to_string())
                .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx))),
            None if search.url.is_empty() => div().id(("searched", n)).child(search.place.clone()),
            None => {
                let url = search.url.clone();
                let place = div().id(("searched", n)).cursor_pointer().text_color(link).child(search.place.clone());
                place.on_click(cx.listener(move |app, _, window, cx| app.follow(&url, window, cx)))
            }
        };
        let about = [&search.what, &search.note, &search.date].into_iter().filter(|text| !text.is_empty());
        let about = self.for_user(&about.cloned().collect::<Vec<_>>().join(". "));
        let result = div().flex_none().text_color(ink).child(search.result.clone());
        let head: Div = div().flex().justify_between().gap_2().child(place.min_w_0()).child(result);
        div().child(head).child(small(about, cx)).into_any_element()
    }

    // ---------- where was searched ----------

    fn searched_places(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let logs = self.project.as_ref().map_or(&[][..], |project| &project.logs);
        // by site, or by name where there is no address
        let mut places: BTreeMap<String, Vec<(&Log, &Search)>> = BTreeMap::new();
        for (log, search) in logs.iter().flat_map(|log| log.searched.iter().map(move |search| (log, search))) {
            let site = web::site_of(&search.url).unwrap_or_else(|| search.place.clone());
            places.entry(site).or_default().push((log, search));
        }
        let unused = self.resources().iter().filter(|r| {
            let site = r.url.as_deref().and_then(web::site_of);
            !places.keys().any(|place| *place == r.title || site.as_ref().is_some_and(|site| web::within(place, site)))
        });
        let unused = unused.map(|r| {
            let id = r.id.clone();
            let about = r.covers.clone().unwrap_or_default();
            person_row(SharedString::from(format!("unused {id}")), r.title.clone(), about, cx)
                .on_click(cx.listener(move |app, _, window, cx| app.click_source(&id, window, cx)))
        });
        let unused: Vec<_> = unused.collect();
        let mut number = 0;
        let mut parts = Vec::new();
        for (place, mut searches) in places {
            searches.sort_by(|a, b| b.1.date.cmp(&a.1.date));
            let found = searches.iter().filter(|(_, search)| search.result == "found").count();
            let about = format!("{}, {found} with a find", count(searches.len(), "search", "searches"));
            let rows = searches.into_iter().take(50).map(|(log, search)| {
                number += 1;
                let shown = Search { what: format!("{}. {}", search.place, search.what), ..search.clone() };
                match log.person {
                    Some(i) => self.search(number, &shown, Some(i), cx),
                    None => self.search(10_000 + number, search, None, cx),
                }
            });
            let rows: Vec<_> = rows.collect();
            let head = div().child(heading(place)).child(small(about, cx));
            parts.push(card(cx).p_3().child(head).children(rows));
        }
        let none = parts
            .is_empty()
            .then(|| small("Every place where the AI has searched is listed here, also where it found nothing.", cx));
        let unused = (!unused.is_empty()).then(|| {
            div().v_flex().gap_1().child(heading("Not searched yet")).child(div().mx(px(-8.0)).children(unused))
        });
        let files = log::notes(&self.dir()).into_iter().rev().take(30).map(|path| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            person_row(SharedString::from(format!("note {name}")), name, String::new(), cx)
                .on_click(move |_, _, cx| cx.reveal_path(&path))
        });
        let files: Vec<_> = files.collect();
        let files = (!files.is_empty())
            .then(|| div().v_flex().gap_1().child(heading("Free notes")).child(div().mx(px(-8.0)).children(files)));
        div().v_flex().gap_4().children(none).children(parts).children(unused).children(files)
    }
}

/// The tree of this view has everyone in it, and the other one is as the user left it
impl App {
    pub fn switch_canvas(&mut self, view: View) {
        let wanted = match view {
            View::Research => {
                self.everyone.get_or_insert(self.tree.everyone);
                true
            }
            View::Tree => match self.everyone.take() {
                Some(everyone) => everyone,
                None => return,
            },
            View::Sources => return,
        };
        if self.tree.everyone != wanted {
            self.tree.next = Some(Go::Everyone);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Test;
    use crate::import;
    use crate::log::Entry;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{FileDropEvent, PlatformInput, TestAppContext};
    use serde_json::json;
    use std::fs;

    const FAMILY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");

    /// What the AI does in its own program appears without a click in the window
    #[gpui_kit::test]
    async fn see_the_ai_work_and_answer_it(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(FAMILY)).unwrap();
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, _| {
            window.find("connect");
            window.find("say-suggest");
        });
        assert!(app.read_with(&test.cx, |app, _| app.tree.everyone), "all of the tree");

        let file = activity::file(tree).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let old = json!({"id": "0", "at": activity::now() + 1, "by": "claude-ai", "tool": "check_tree"});
        fs::write(&file, format!("{old}\n")).unwrap(); // from before the requests said by which program
        test.settle();
        test.act(|window, _| window.find("outdated"));
        let call = activity::ask(tree, "claude-ai", "log_research", &json!({"person": "Edith Marsh"}));
        test.settle();
        test.act(|window, _| assert!(window.try_find("outdated").is_none()));
        test.act(|window, cx| window.click("tab-activity", cx));
        let row = SharedString::from(format!("call {}", call.id));
        test.act(|window, cx| window.click(row, cx));
        test.act(|window, _| assert!(window.try_find("copy-feedback").is_none()));
        feedback::failed(tree, project::open(tree).ok().as_ref(), "", "zoom", "Too small.");
        let busy = |app: &App| app.research.marks(app.people()).iter().filter(|mark| mark.busy).count();
        assert_eq!(app.read_with(&test.cx, |app, _| busy(app)), 1);
        let entry = Entry {
            questions: vec!["Is there a grave?".into(), "Who was Ada?".into()],
            searched: vec![Search { place: "Hull".into(), result: "found".into(), ..Default::default() }],
            next: "Look in York".into(),
            ..Default::default()
        };
        log::add(tree, &[], "Edith Marsh", &entry).unwrap();
        activity::answer(tree, &call, "Written down.", 0, false);
        test.settle();
        assert_eq!(app.read_with(&test.cx, |app, _| app.open_questions().count()), 2);

        test.act(|window, cx| window.click("copy-feedback", cx));
        let copied = test.cx.read_from_clipboard().and_then(|copied| copied.text()).unwrap();
        assert!(copied.contains("[failed call, zoom] Too small."), "{copied}");
        test.act(|window, cx| window.click("clear-feedback", cx));
        assert_eq!(feedback::list(tree), []);

        test.act(|window, cx| window.click("tab-todo", cx));
        test.act(|window, cx| window.click("answer Edith Marsh - research Is there a grave?", cx));
        test.act(|window, cx| window.input("Yes, in Hull", cx));
        test.act(|window, cx| window.press("enter", cx));
        test.act(|window, cx| window.click("unknown Edith Marsh - research Who was Ada?", cx));
        let text = fs::read_to_string(tree.join("research/Edith Marsh - research.md")).unwrap();
        assert!(text.contains("- [x] Is there a grave? · Yes, in Hull\n"), "{text}");
        assert!(text.contains("- [x] Who was Ada? · The user does not know\n"), "{text}");

        // someone in the tree of this view, and back to the other one as it was
        let card = test.card("Edith Marsh");
        test.act(|window, cx| window.click(card, cx));
        assert!(app.read_with(&test.cx, |app, _| app.view == View::Research && app.research.tab == Tab::Person));
        let edith = tree.join("people/Edith Marsh.md");
        let source = project::open(tree).unwrap().sources[0].id.clone();
        let proven = ["name", "born", "parents"].map(|fact| format!("- {fact}: [[{source}]]\n")).concat();
        project::save(&edith, &vec![], Some(&format!("## Evidence\n\n{proven}"))).unwrap();
        test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
        test.act(|window, cx| window.click("mark-verified", cx));
        assert!(fs::read_to_string(&edith).unwrap().contains("\nverified: "));
        test.act(|window, cx| window.click("tab-sources", cx));
        test.act(|window, cx| window.click("tab-person", cx));
        test.act(|window, cx| window.click("open-in-tree", cx));
        assert!(app.read_with(&test.cx, |app, _| app.view == View::Tree && !app.tree.everyone));
    }

    /// Only what is new is told, in one notification, and a click on it leads there
    #[gpui_kit::test]
    async fn told_what_waits(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(FAMILY)).unwrap();
        let ask = |person: &str, questions: &[&str]| {
            let questions = questions.iter().map(|text| text.to_string()).collect();
            log::add(tree, &[], person, &Entry { questions, ..Default::default() }).unwrap();
        };
        let propose = |person: &str| {
            let call = activity::ask(tree, "claude-ai", "propose", &json!({"person": person}));
            proposals::add(tree, &Proposal { person: person.into(), ..Default::default() }).unwrap();
            activity::answer(tree, &call, "Proposed.", 0, false);
        };
        ask("Edith Marsh", &["Is there a grave?"]);
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        let told = |test: &mut Test| test.act(|window, cx| window.notifications(cx).len());
        assert_eq!(app.read_with(&test.cx, |app, _| app.needs().len()), 1);
        assert_eq!(told(&mut test), 0, "it waited before");

        propose("Edith Marsh");
        propose("Vera Holt");
        test.settle();
        assert_eq!(app.read_with(&test.cx, |app, _| app.needs().len()), 3);
        assert_eq!(told(&mut test), 1);
        for _ in 0..3 {
            test.settle();
        }
        assert_eq!(told(&mut test), 0, "it goes by itself");

        // not while something is typed, but after
        let card = test.card("Edith Marsh");
        test.act(|window, cx| window.click(card, cx));
        test.act(|window, cx| window.click("edit", cx));
        propose("Vera Holt");
        test.settle();
        assert_eq!(told(&mut test), 0);
        test.act(|window, cx| window.press("escape", cx));
        assert_eq!(told(&mut test), 1);
        test.act(|window, cx| window.click("notification", cx));
        assert_eq!(test.inspected().unwrap().id, "Vera Holt");
        assert!(app.read_with(&test.cx, |app, _| app.view == View::Research && app.research.tab == Tab::Person));
    }

    #[gpui_kit::test]
    async fn drop_files_for_the_ai(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        import::import(&tree, Path::new(FAMILY)).unwrap();
        let mut test = Test::start(&tree, cx).await;
        test.act(|window, cx| window.click("Research", cx));
        let files = ["Letter.txt", "Setup.exe"].map(|name| dir.path().join(name));
        files.iter().for_each(|file| fs::write(file, "x").unwrap());
        let position = test.act(|window, _| window.find("tab-todo").bounds().center());
        let paths = ExternalPaths(files.into_iter().collect());
        test.act(|window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
            window.render_frame(cx);
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position }), cx);
        });
        assert_eq!(crate::mcp::documents(&tree), ["Letter.txt"], "and not the program");
    }

    #[gpui_kit::test]
    async fn told_once_what_the_ai_sees(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let mut test = Test::start(dir.path(), cx).await;
        test.act(|_, cx| settings::change(cx, |settings| settings.told_about_ai = false));
        test.act(preferences::open_integrations);
        test.act(|window, _| assert!(window.try_find("save-extension").is_none(), "the notice comes first"));
        test.act(|window, cx| window.press("escape", cx));
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, cx| window.click("continue", cx));
        test.act(|window, cx| window.click("Tree", cx));
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, _| assert!(window.try_find("continue").is_none(), "only once"));
        test.act(preferences::open_integrations);
        test.act(|window, _| window.find("save-extension"));
    }
}
