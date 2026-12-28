//! Claude in the window: tasks and a chat on the left, what Claude proposes on the right.

use crate::app::{App, Outcome, View};
use crate::attach::Attachment;
use crate::claude::{self, Event, Question, Status};
use crate::dates::readable;
use crate::project::Person;
use crate::proposals::{self, Proposal, State};
use crate::research::{self, Reader, with_living};
use crate::settings::{self, Settings, local_dir};
use crate::tree::display_name;
use crate::usage::{self, Entry, Plan, Totals, Used};
use crate::{browser, skills, web};
use gpui_kit::TestSupportExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme, Disableable, Icon, Sizable, StyledExt, WindowExt};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, ExternalPaths, FontWeight, Image, ImageFormat, Img, InteractiveElement,
    IntoElement, ParentElement, PathPromptOptions, Pixels, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, img, prelude::FluentBuilder, px,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::{Arc, LazyLock};

/// What Claude can be asked with one click
#[derive(Clone, Copy, PartialEq)]
pub enum Task {
    Tree,
    Check,
    Verify,
    Relatives,
    Read,
}

pub const TASKS: [(Task, &str, &str); 5] = [
    (
        Task::Tree,
        "Verify and grow the tree",
        "Goes from person to person on its own, searches your resources for the records behind each, and proposes the \
         evidence and missing parents. Click yourself in the tree first, to begin with your own ancestors.",
    ),
    (
        Task::Check,
        "Check the tree",
        "Looks for impossible dates, people who are in the tree twice and facts without a source. Works without the \
         internet.",
    ),
    (
        Task::Verify,
        "Verify a person",
        "Searches your resources for the records behind their name, birth and parents, and proposes the evidence.",
    ),
    (
        Task::Relatives,
        "Find relatives",
        "Searches your resources for parents, brothers and sisters, partners and children who are not in the tree.",
    ),
    (
        Task::Read,
        "Read a document",
        "Reads photos or scans of records, also old handwriting, and proposes what they say.",
    ),
];

/// How many names of attached files a message has. A folder can have hundreds.
const LISTED: usize = 50;

/// The height of the text box with one line, and of the button beside it
const FIELD: Pixels = px(37.0);

const EXTENSION: &str = "https://claude.ai/chrome";
const SETUP: &str = "https://code.claude.com/docs/en/setup";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum By {
    User,
    Claude,
    /// A tool that Claude used
    Tool,
    Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Item {
    by: By,
    text: String,
    /// How often in a row a tool was used
    times: usize,
}

/// Kept outside the tree, so that it is there after a restart
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Chat {
    session: Option<String>,
    /// May Claude see the names of living people?
    living: bool,
    items: Vec<Item>,
    /// Whom Claude has worked on by itself, so that the next run goes on from there
    done: Vec<String>,
    /// What the conversation had cost after the last answer
    spent: Totals,
}

/// The question that Claude is working on
struct Asked {
    tree: PathBuf,
    question: usage::Question,
    used: Used,
}

/// Claude works through the tree by itself, with a new conversation for each person: a long one costs more and more
struct Run {
    /// The id of the person whose ancestors come first
    from: Option<String>,
    left: usize,
    /// Where it begins in the chat
    since: usize,
    people: usize,
    /// The user's plan is nearly used up
    low: bool,
}

impl Run {
    /// Who has neither been worked on nor waits for a decision
    fn next(&self, reader: &Reader, done: &[String], proposals: &[Proposal]) -> Option<String> {
        let people = &reader.project.people;
        let from = self.from.as_ref().and_then(|id| people.iter().position(|p| p.id == *id));
        let waits = |id: &String| proposals.iter().any(|p| p.state == State::Waiting && p.person == *id);
        let ids = reader.next(from).into_iter().map(|(i, _)| &people[i].id);
        ids.filter(|id| !done.contains(id) && !waits(id)).map(String::clone).next()
    }
}

/// What Claude left for the user, in the lines that it was told to mark
fn questions(items: &[Item]) -> Vec<&str> {
    let lines = items.iter().filter(|item| item.by == By::Claude).flat_map(|item| item.text.lines());
    let lines = lines.map(|line| line.trim_start_matches(|c: char| " -*>".contains(c)));
    lines.filter_map(|line| Some(line.strip_prefix("Question:")?.trim_start_matches('*').trim())).collect()
}

pub struct Agent {
    pub status: Status,
    chat: Chat,
    proposals: Vec<Proposal>,
    /// Who may be alive, but is shown to Claude
    shown: Vec<String>,
    /// How many are not
    hidden: usize,
    /// Is Claude in Chrome in one of the browsers here?
    extension: bool,
    /// A task had to wait because there is no place to search
    needs_resources: bool,
    /// Before the tree is verified: also relatives who may be alive?
    asks_living: bool,
    /// And then: how many people?
    asks_far: bool,
    run: Option<Run>,
    running: Option<Child>,
    asked: Option<Asked>,
    /// What was used for this tree, as it is in the file
    pub usage: Vec<Entry>,
    /// The latest of the user's plan, and when it was asked for
    pub plan: Option<Plan>,
    plan_asked: u64,
    /// How many days the view of the usage shows
    pub period: u64,
    /// Counts the questions, so that what a stopped one still says is not heard
    question: usize,
    input: Entity<TextareaState>,
    /// What goes with the next message
    attached: Vec<Attachment>,
    /// The files are being looked at or copied
    copying: bool,
    scroll: ScrollHandle,
    _subscription: Subscription,
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Agent {
    pub fn new(window: &mut Window, cx: &mut Context<App>) -> Self {
        let input = cx.new(|cx| {
            let input = TextareaState::new(window, cx).auto_grow(1, 8).submit_on_enter(true);
            input.placeholder("Ask Claude about the tree")
        });
        let subscription = cx.subscribe_in(&input, window, |app, _, event, window, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                app.send(window, cx);
            }
        });
        Agent {
            status: Status::Unknown,
            chat: Chat::default(),
            proposals: Vec::new(),
            shown: Vec::new(),
            hidden: 0,
            extension: false,
            needs_resources: false,
            asks_living: false,
            asks_far: false,
            run: None,
            running: None,
            asked: None,
            usage: Vec::new(),
            plan: None,
            plan_asked: 0,
            period: 7,
            question: 0,
            input,
            attached: Vec::new(),
            copying: false,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        }
    }

    /// The chat and the proposals of another tree
    pub fn open(&mut self, tree: &Path) {
        self.stop();
        self.run = None;
        (self.asks_living, self.asks_far) = (false, false);
        self.attached.clear();
        let text = local_dir(tree).ok().and_then(|dir| fs::read_to_string(dir.join("chat.json")).ok());
        self.chat = text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        self.shown = research::shown(tree);
        self.usage = usage::read(tree);
        let plans =
            self.usage.iter().filter_map(|entry| if let Entry::Plan(plan) = entry { Some(*plan) } else { None });
        self.plan = plans.chain(self.plan).max_by_key(|plan| plan.at); // the account is the same for every tree
        self.read_proposals(tree);
        self.scroll.scroll_to_bottom();
    }

    pub fn read_proposals(&mut self, tree: &Path) {
        self.proposals = proposals::list(tree);
    }

    /// Is there nothing that the user may have installed meanwhile?
    pub fn is_ready(&self) -> bool {
        self.status == Status::Ready && self.extension
    }

    pub fn count_hidden(&mut self, people: &[Person]) {
        let hidden = research::may_be_alive(people).into_iter().filter(|(p, _)| !self.shown.contains(&p.id));
        self.hidden = hidden.count();
    }

    fn keep(&self, tree: &Path) {
        // only a convenience, so it may fail
        if let (Ok(dir), Ok(text)) = (local_dir(tree), serde_json::to_string(&self.chat)) {
            fs::create_dir_all(&dir).ok();
            fs::write(dir.join("chat.json"), text).ok();
        }
    }

    fn stop(&mut self) {
        self.question += 1;
        if let Some(mut child) = self.running.take() {
            child.kill().ok();
            child.wait().ok();
        }
        if let Some(Asked { tree, mut question, mut used }) = self.asked.take() {
            used.settle(&self.chat.spent);
            if !used.totals.is_empty() {
                self.chat.spent = used.totals;
            }
            question.seconds = usage::now() - question.at;
            question.parts = used.parts;
            if !question.parts.is_empty() {
                let entry = Entry::Question(question);
                usage::add(&tree, &entry);
                self.usage.push(entry);
            }
        }
    }

    /// Counts from now on what a question uses
    pub fn begin(&mut self, tree: &Path, task: &str, shown: &str) {
        let name = shown.lines().next().unwrap_or_default().to_string();
        let question = usage::Question { at: usage::now(), task: task.into(), name, ..Default::default() };
        self.asked = Some(Asked { tree: tree.into(), question, used: Used::default() });
    }

    /// The question that is being answered, as far as it is
    pub fn current(&self) -> Option<usage::Question> {
        let asked = self.asked.as_ref()?;
        let seconds = usage::now() - asked.question.at;
        Some(usage::Question { seconds, parts: asked.used.parts.clone(), ..asked.question.clone() })
    }

    fn add(&mut self, by: By, text: &str) {
        let last = self.chat.items.last_mut().filter(|last| last.by == by);
        match (by, last) {
            (By::Claude, Some(last)) => last.text += text,
            (By::Tool, Some(last)) if last.text == text => last.times += 1,
            _ => self.chat.items.push(Item { by, text: text.into(), times: 1 }),
        }
        self.scroll.scroll_to_bottom();
    }
}

/// What the chat says about a tool that Claude used
pub fn doing(tool: &str, times: usize) -> String {
    let (one, many) = match tool {
        "find_people" => ("Searched for people", "Searched for people"),
        "read_person" => ("Read about one person", "Read about people"),
        "check_tree" => ("Checked the whole tree", "Checked the whole tree"),
        "list_sources" => ("Looked at the sources", "Looked at the sources"),
        "read_source" => ("Read a source", "Read sources"),
        "list_proposals" => ("Looked at the proposals", "Looked at the proposals"),
        "propose" => ("Made a proposal", "Made proposals"),
        "read_notes" => ("Read research notes", "Read research notes"),
        "list_resources" => ("Looked at the resources", "Looked at the resources"),
        "open_page" => ("Opened a page", "Opened pages"),
        "zoom" => ("Zoomed in on the writing", "Zoomed in on the writing"),
        "next_people" => ("Looked who comes next", "Looked who comes next"),
        "read_guide" => ("Read about the records of the region", "Read about the records of the region"),
        "list_documents" => ("Looked what is attached", "Looked what is attached"),
        "open_document" => ("Looked at a document", "Looked at documents"),
        "suggest_resource" => ("Suggested a place to search", "Suggested places to search"),
        "Agent" => ("Sent a helper to search", "Sent helpers to search"),
        "write_note" => ("Wrote a research note", "Wrote research notes"),
        browser if browser.starts_with("mcp__claude-in-chrome__") => ("Used your browser", "Used your browser"),
        other => (other, other),
    };
    if times > 1 { format!("{many} ({times})") } else { one.into() }
}

impl App {
    /// Looks up if Claude can be used, without holding up the window
    pub fn look_for_claude(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let status = cx.background_spawn(async { (claude::status(), browser::has_extension()) });
        cx.spawn(async move |app, cx| {
            let status = status.await;
            app.update(cx, |app, cx| {
                (app.agent.status, app.agent.extension) = status;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Looks up how much of the user's plan is used, unless that was done in the last seconds
    pub fn read_plan(&mut self, seconds: u64, cx: &mut Context<Self>) {
        let (tree, now) = (self.dir(), usage::now());
        let Some(dir) = local_dir(&tree).ok().filter(|_| now >= self.agent.plan_asked + seconds) else { return };
        self.agent.plan_asked = now;
        let plan = cx.background_spawn(async move { claude::plan(&dir.join("claude")) });
        cx.spawn(async move |app, cx| {
            let Some(plan) = plan.await else { return };
            app.update(cx, |app, cx| {
                app.agent.plan = Some(plan);
                usage::add(&tree, &Entry::Plan(plan));
                if tree == app.dir() {
                    app.agent.usage.push(Entry::Plan(plan));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.agent.input.read(cx).value().trim().to_string();
        if self.agent.running.is_some() || self.agent.copying {
            return;
        }
        if !self.agent.attached.is_empty() {
            self.send_attached(text, window, cx);
        } else if !text.is_empty() {
            self.agent.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.ask(&text, "chat", &text, cx);
        }
    }

    /// Claude gets copies of the files, which can be cleared in Preferences
    fn send_attached(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.agent.copying = true;
        let (tree, attached) = (self.dir(), self.agent.attached.clone());
        let copied = cx.background_spawn(async move {
            let names: Result<Vec<_>, String> = attached.iter().map(|attachment| attachment.copy(&tree)).collect();
            names.map(|names| (tree, names.concat()))
        });
        cx.spawn_in(window, async move |app, cx| {
            let copied = copied.await;
            let done = app.update_in(cx, |app, window, cx| {
                app.agent.copying = false;
                let (tree, names) = match copied {
                    Ok(copied) => copied,
                    Err(e) => return app.report(Err(e), window, cx),
                };
                if tree != app.dir() {
                    return;
                }
                let labels: Vec<String> = app.agent.attached.drain(..).map(|attachment| attachment.label).collect();
                let labels = labels.join(", ");
                app.agent.input.update(cx, |input, cx| input.set_value("", window, cx));
                let mut list = names.iter().take(LISTED).cloned().collect::<Vec<_>>().join("\n");
                if names.len() > LISTED {
                    list += &format!("\nand {} more, which `list_documents` has", names.len() - LISTED);
                }
                if text.is_empty() {
                    app.ask_with(&format!("Read {labels}"), "read", &format!("The documents:\n{list}"), cx);
                } else {
                    let whole = format!("{text}\n\nThe user attached, for `open_document`:\n{list}");
                    app.ask(&format!("{text}\n\nAttached: {labels}"), "chat", &whole, cx);
                }
            });
            done.ok(); // the window was closed
        })
        .detach();
        cx.notify();
    }

    /// Asks for files or a folder: the system has no window for both
    fn choose_attached(&mut self, directories: bool, send: bool, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: !directories, directories, multiple: true, prompt: None };
        let answer = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |app, cx| {
            let Ok(answer) = answer.await else { return };
            let done = app.update_in(cx, |app, window, cx| match answer {
                Ok(paths) => app.attach_files(paths.unwrap_or_default(), send, window, cx),
                Err(e) => app.report(Err(e.to_string()), window, cx),
            });
            done.ok(); // the window was closed
        })
        .detach();
    }

    /// Puts files and folders with the next message, or sends them at once
    fn attach_files(&mut self, paths: Vec<PathBuf>, send: bool, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() || self.agent.copying {
            return;
        }
        self.agent.copying = true;
        let tree = self.dir();
        let found = cx.background_spawn(async move { paths.iter().map(|path| Attachment::new(path)).collect() });
        cx.spawn_in(window, async move |app, cx| {
            let found: Vec<Result<Attachment, String>> = found.await;
            let done = app.update_in(cx, |app, window, cx| {
                app.agent.copying = false;
                if tree != app.dir() {
                    return;
                }
                let mut whole = true;
                for found in found {
                    match found {
                        Ok(new) if app.agent.attached.contains(&new) => {}
                        Ok(new) => app.agent.attached.push(new),
                        Err(e) => {
                            whole = false;
                            app.report(Err(e), window, cx);
                        }
                    }
                }
                if send && whole {
                    app.send(window, cx);
                }
                cx.notify();
            });
            done.ok(); // the window was closed
        })
        .detach();
        cx.notify();
    }

    fn start_task(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) {
        let outcome = match task {
            Task::Tree => self.start_tree(),
            Task::Check => {
                self.ask_with("Check the tree", "check", "", cx);
                Ok(())
            }
            Task::Verify | Task::Relatives => self.start_search(task, window, cx),
            Task::Read => {
                self.choose_attached(false, true, window, cx);
                Ok(())
            }
        };
        self.report(outcome, window, cx);
    }

    fn start_tree(&mut self) -> Outcome {
        if self.project.as_ref().is_some_and(|p| p.resources.is_empty()) {
            self.agent.needs_resources = true;
        } else if Reader::open(&self.dir(), self.agent.chat.living)?.hides_someone() {
            self.agent.asks_living = true;
        } else {
            self.agent.asks_far = true;
        }
        Ok(())
    }

    pub fn includes_living(&self) -> bool {
        self.agent.chat.living
    }

    pub fn include_living(&mut self, living: bool, cx: &mut Context<Self>) {
        self.agent.chat.living = living;
        self.agent.keep(&self.dir());
        cx.notify();
    }

    pub fn is_shown(&self, id: &str) -> bool {
        self.agent.shown.iter().any(|shown| shown == id)
    }

    pub fn show_to_claude(&mut self, id: &str, show: bool) -> Outcome {
        self.agent.shown.retain(|shown| shown != id);
        if show {
            self.agent.shown.push(id.into());
        }
        research::set_shown(&self.dir(), &self.agent.shown)?;
        self.reload()
    }

    fn start_run(&mut self, left: usize, cx: &mut Context<Self>) -> Outcome {
        self.agent.asks_far = false;
        let from = self.inspected().map(|p| p.id.clone());
        let since = self.agent.chat.items.len();
        self.agent.run = Some(Run { from, left, since, people: 0, low: false });
        self.go_on(cx)
    }

    /// The next person of a run, or its end
    fn go_on(&mut self, cx: &mut Context<Self>) -> Outcome {
        let reader = Reader::open(&self.dir(), self.agent.chat.living)?;
        self.agent.read_proposals(&self.dir());
        let Some(run) = &mut self.agent.run else { return Ok(()) };
        let next = run.next(&reader, &self.agent.chat.done, &self.agent.proposals);
        let why = match &next {
            None => {
                // those who are still not verified get another chance, perhaps with new resources
                self.agent.chat.done.clear();
                "Claude has been through everyone who can be worked on now. Accept proposals, or add resources, and \
                 start again to go further."
            }
            Some(_) if run.low => "Your Claude plan is running low, so the rest waits. Start again to go on from here.",
            Some(_) if run.left == 0 => "Start again to go on from here.",
            Some(id) => {
                run.left -= 1;
                run.people += 1;
                let about = format!("The person: [[{id}]]");
                let person = reader.project.people.iter().find(|p| p.id == *id);
                let name = person.map_or(id.clone(), |p| display_name(p).to_string());
                self.agent.chat.done.push(id.clone());
                self.agent.chat.session = None;
                self.ask_with(&name, "person", &about, cx);
                return Ok(());
            }
        };
        self.end_run(why, cx);
        Ok(())
    }

    /// Says what a run leaves to the user
    fn end_run(&mut self, why: &str, cx: &mut Context<Self>) {
        let Some(run) = self.agent.run.take() else { return };
        let waiting = self.agent.proposals.iter().filter(|p| p.state == State::Waiting).count();
        let questions = questions(self.agent.chat.items.get(run.since..).unwrap_or_default());
        let mut text = format!("\n\n**People: {}. Proposals to decide: {waiting}.** {why}", run.people);
        if !questions.is_empty() {
            text += "\n\n**Only you can answer or open these:**\n";
            questions.iter().for_each(|question| text += &format!("\n- {question}"));
        }
        self.agent.add(By::Claude, &text);
        self.agent.keep(&self.dir());
        cx.notify();
    }

    /// Work with the web is for one person, and needs places to search
    fn start_search(&mut self, task: Task, window: &mut Window, cx: &mut Context<Self>) -> Outcome {
        let Some(person) = self.inspected().cloned() else {
            self.show(View::Tree, window, cx);
            window.push_notification("Click someone, then the acorn above their name.", cx);
            return Ok(());
        };
        if self.project.as_ref().is_some_and(|p| p.resources.is_empty()) {
            self.agent.needs_resources = true;
            return Ok(());
        }
        let reader = Reader::open(&self.dir(), self.agent.chat.living)?;
        if reader.find_open(&person.id).is_err() {
            let text = format!("{} may be alive and is hidden from Claude.", display_name(&person));
            window.push_notification(text, cx);
            self.show_hidden(Some(person.id), window, cx);
            return Ok(());
        }
        let (what, skill) = match task {
            Task::Verify => ("Verify", "verify"),
            _ => ("Find relatives of", "relatives"),
        };
        let about = format!("The person: [[{}]]", person.id);
        self.ask_with(&format!("{what} {}", display_name(&person)), skill, &about, cx);
        Ok(())
    }

    fn suggest_resources(&mut self, cx: &mut Context<Self>) {
        self.agent.needs_resources = false;
        self.ask_with("Suggest places to search", "suggest", "", cx);
    }

    /// Asks with everything that Claude has to know for a task. The chat shows only its name.
    fn ask_with(&mut self, name: &str, task: &str, about: &str, cx: &mut Context<Self>) {
        let mut text = skills::task(task, about).expect("the task is known");
        // Claude's tools will say what is wrong with a tree that can't be read
        if let Ok(reader) = Reader::open(&self.dir(), self.agent.chat.living) {
            text += &format!("\n\nThe tree: {}", reader.overview());
        }
        self.ask(name, task, &text, cx);
    }

    /// Sends a text to Claude and shows it, or the name of the task it stands for
    fn ask(&mut self, shown: &str, task: &str, text: &str, cx: &mut Context<Self>) {
        let tree = self.dir();
        self.agent.stop();
        self.agent.add(By::User, shown);
        let chat = &self.agent.chat;
        let started = local_dir(&tree).and_then(|dir| {
            let dir = dir.join("claude");
            claude::ask(&Question {
                tree: &tree,
                dir: &dir,
                text,
                session: chat.session.as_deref(),
                living: chat.living,
                browser: cx.global::<Settings>().browser == Some(true)
                    && self.project.iter().flat_map(|p| &p.resources).any(web::signs_in),
                model: None,
            })
        });
        match started {
            Ok((events, child)) => {
                self.agent.running = Some(child);
                self.agent.begin(&tree, task, shown);
                self.read_plan(60, cx);
                let question = self.agent.question;
                cx.spawn(async move |app, cx| {
                    let mut events = events;
                    loop {
                        let next = cx.background_spawn(async move { events.recv().map(|event| (event, events)) });
                        let Ok((event, rest)) = next.await else { return };
                        events = rest;
                        let heard = app.update(cx, |app, cx| {
                            let current = app.agent.question == question;
                            if current {
                                app.hear(event, cx);
                            }
                            current
                        });
                        if !heard.unwrap_or(false) {
                            return;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.agent.add(By::Error, &e);
                self.break_run(cx);
            }
        }
        self.agent.keep(&tree);
        cx.notify();
    }

    /// What was not finished is done again next time
    fn break_run(&mut self, cx: &mut Context<Self>) {
        if self.agent.run.is_some() {
            self.agent.chat.done.pop();
            self.end_run("The last one was not finished. Start again to go on from there.", cx);
        }
    }

    pub fn hear(&mut self, event: Event, cx: &mut Context<Self>) {
        let tree = self.dir();
        match event {
            Event::Session(id) => {
                if self.agent.chat.session.as_ref() != Some(&id) {
                    self.agent.chat.spent.clear();
                }
                self.agent.chat.session = Some(id);
            }
            Event::Used(used) => {
                if let Some(asked) = &mut self.agent.asked {
                    asked.used = used;
                }
                self.read_plan(120, cx);
            }
            Event::Text(text) => self.agent.add(By::Claude, &text),
            Event::Tool(tool) => {
                self.agent.add(By::Tool, &tool);
                self.agent.read_proposals(&tree);
            }
            Event::Low => {
                if let Some(run) = &mut self.agent.run {
                    run.low = true;
                }
            }
            Event::Done => {
                if let Some(asked) = &mut self.agent.asked {
                    asked.question.finished = true;
                }
                self.agent.stop();
                self.read_plan(0, cx);
                if let Err(e) = self.go_on(cx) {
                    self.agent.add(By::Error, &e);
                    self.agent.run = None;
                }
            }
            Event::Failed(text) => {
                self.agent.stop();
                self.read_plan(0, cx);
                self.agent.add(By::Error, &text);
                self.agent.read_proposals(&tree);
                self.break_run(cx);
                self.look_for_claude(cx); // perhaps it is signed out
            }
        }
        if self.agent.running.is_none() {
            self.agent.read_proposals(&tree);
            self.agent.keep(&tree);
        }
        cx.notify();
    }

    fn stop_claude(&mut self, cx: &mut Context<Self>) {
        self.agent.stop();
        self.read_plan(0, cx);
        self.break_run(cx);
        self.agent.keep(&self.dir());
        cx.notify();
    }

    fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.agent.stop();
        self.agent.run = None;
        self.agent.chat = Chat { done: std::mem::take(&mut self.agent.chat.done), ..Chat::default() };
        self.agent.keep(&self.dir());
        cx.notify();
    }

    /// Accepts, rejects or undoes a proposal
    fn decide(
        &mut self,
        number: usize,
        decision: fn(&Path, Proposal) -> Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tree = self.dir();
        // as it is now: another window may have decided
        let proposal = proposals::list(&tree).into_iter().find(|p| p.number == number);
        let known = self.agent.proposals.iter().find(|p| p.number == number).map(|p| p.state);
        let outcome = match proposal.filter(|p| Some(p.state) == known) {
            Some(proposal) => decision(&tree, proposal).and_then(|()| self.reload()),
            None => Err("This was decided somewhere else.".into()),
        };
        self.agent.read_proposals(&tree);
        self.report(outcome, window, cx);
    }

    pub fn agent_view(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let agent = &self.agent;
        let ready = agent.status == Status::Ready;
        let empty = agent.chat.items.is_empty();
        let page = div().w_full().max_w(px(760.0)).mx_auto().px_8().py_6().v_flex().gap_4();
        let page = if empty { page.child(self.agent_start(cx)) } else { page.children(self.chat_items(cx)) };
        let page = page.when(!empty, |page| page.children(self.questions(cx)));
        let page = page.when(!empty && !ready && agent.running.is_none(), |page| page.children(self.setup(cx)));
        let scroll = &agent.scroll;
        let chat = div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(div().id("chat").size_full().track_scroll(scroll).overflow_y_scroll().child(page));
        let over = cx.theme().drop_target;
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .id("conversation")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .v_flex()
                    .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(over))
                    .on_drop(cx.listener(|app, files: &ExternalPaths, window, cx| {
                        app.attach_files(files.paths().to_vec(), false, window, cx);
                    }))
                    .child(chat.vertical_scrollbar(scroll))
                    .when(ready || !empty, |column| column.child(self.composer(cx))),
            )
            .when(!agent.proposals.is_empty(), |view| view.child(self.proposal_panel(cx)))
    }

    /// What is there before the first question
    fn agent_start(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, border, accent) = (theme.muted_foreground, theme.border, theme.accent);
        let about = "Claude can go through the tree and propose changes. Nothing is changed until you accept it, and \
                     people who may be alive stay hidden from Claude until you say otherwise.";
        let tasks = (self.agent.status == Status::Ready).then(|| {
            let person = self.inspected().map(|p| display_name(p).to_string());
            // the first thing to do with a new tree
            let new = self.people().iter().all(|p| !p.verified);
            let tasks = TASKS.iter().enumerate().map(|(i, &(task, name, about))| {
                let searches = matches!(task, Task::Verify | Task::Relatives);
                let label = if searches && person.is_none() { "Choose" } else { "Start" };
                let button = Button::new(SharedString::from(format!("task {i}"))).label(label);
                let first = new && task == Task::Tree;
                let button = if first || !new { button.primary() } else { button };
                let button = button.on_click(cx.listener(move |app, _, window, cx| app.start_task(task, window, cx)));
                let name = match &person {
                    Some(person) if searches => format!("{name}: {person}"),
                    _ if first => format!("Start here: {}", name.to_lowercase()),
                    _ => name.to_string(),
                };
                div()
                    .h_flex()
                    .gap_4()
                    .p_4()
                    .rounded_lg()
                    .border_1()
                    .border_color(border)
                    .bg(accent.opacity(0.25))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::BOLD).child(name))
                            .child(div().text_color(muted).child(about)),
                    )
                    .child(button)
            });
            div().v_flex().gap_2().children(tasks)
        });
        div()
            .v_flex()
            .gap_4()
            .child(
                div().h_flex().gap_3().child(mascot(px(44.0))).child(
                    div()
                        .child(div().text_size(px(23.0)).font_weight(FontWeight::BOLD).child("Research"))
                        .child(div().text_sm().text_color(muted).child("Runs Claude Code")),
                ),
            )
            .child(div().text_color(muted).child(about))
            .children(self.setup(cx))
            .children(self.questions(cx))
            .children(tasks)
    }

    /// What has to be known before a task starts
    fn questions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let resources = self.resource_question(cx).map(IntoElement::into_any_element);
        let living = self.living_question(cx).map(IntoElement::into_any_element);
        let far = self.far_question(cx).map(IntoElement::into_any_element);
        let browser = self.browser_question(cx).map(IntoElement::into_any_element);
        [resources, living, far, browser].into_iter().flatten().collect()
    }

    /// Claude asks for places to search before it starts
    fn resource_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let none = self.project.as_ref().is_some_and(|p| p.resources.is_empty());
        if !self.agent.needs_resources || !none {
            return None;
        }
        let add = Button::new("add-resource").primary().label("Add a resource");
        let add = add.on_click(cx.listener(|app, _, window, cx| app.new_resource(window, cx)));
        let suggest = Button::new("suggest").label("Let Claude suggest some");
        let suggest = suggest.on_click(cx.listener(|app, _, _, cx| app.suggest_resources(cx)));
        let text = "Claude opens only websites that you list: an index of marriages, death records, a gallery of \
                    cemetery photos, an archive. Add at least one, then start again.";
        Some(question("Where may Claude search?", text.into(), add, suggest, cx))
    }

    /// Whom to verify is the user's choice
    fn living_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.agent.asks_living {
            return None;
        }
        let first = Reader::open(&self.dir(), false).map(|reader| {
            let next = reader.next(self.tree.inspecting).into_iter().take(2);
            next.map(|(i, _)| display_name(&reader.project.people[i]).to_string()).collect::<Vec<_>>().join(" and ")
        });
        let first = first.ok().filter(|names| !names.is_empty());
        let first = first.map(|names| format!(" The first would be {names}.")).unwrap_or_default();
        let who = match self.agent.hidden {
            _ if self.agent.chat.living => "All of them are shown to Claude in this chat.".into(),
            0 => "Nobody is hidden from Claude any more.".into(),
            1 => "One person is hidden from Claude, because nothing in the tree says that they have died.".into(),
            n => format!("{n} people are hidden from Claude, because nothing in the tree says that they have died."),
        };
        let text = format!(
            "{who} Look through the list first: someone may only lack the mark. Records of the last hundred years are \
             often closed, so it is best to start with the first parents or grandparents who have died.{first}"
        );
        let go = Button::new("only-dead").primary().label("Go on").on_click(cx.listener(|app, _, _, cx| {
            (app.agent.asks_living, app.agent.asks_far) = (false, true);
            cx.notify();
        }));
        let see = Button::new("see-hidden").label("See who may be alive");
        let see = see.on_click(cx.listener(|app, _, window, cx| app.show_hidden(None, window, cx)));
        Some(question("Has someone died who is not marked?", text, go, see, cx))
    }

    /// Sites with a login are for the user's own browser, if they allow it. Asked once.
    fn browser_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let sites = self.project.iter().flat_map(|p| &p.resources).filter(|r| web::signs_in(r));
        let sites = sites.map(|r| r.title.as_str()).collect::<Vec<_>>().join(", ");
        if sites.is_empty() || self.agent.status != Status::Ready || cx.global::<Settings>().browser.is_some() {
            return None;
        }
        let decide = |id: &'static str, label: &'static str, allow: bool| {
            Button::new(id).label(label).on_click(cx.listener(move |_, _, _, cx| {
                settings::change(cx, |settings| settings.browser = Some(allow));
                cx.notify();
            }))
        };
        let never = decide("no-browser", "No, I will do that", false);
        Some(if self.agent.extension {
            let text = format!(
                "Your resources need an account: {sites}. With Claude in Chrome, which is in your browser, Claude can \
                 search there while you are signed in. It works in tabs of its own that you can watch, and only reads. \
                 Your passwords stay with you. Keep the browser open. You can change this in Preferences."
            );
            let allow = decide("use-browser", "Let Claude use my browser", true).primary();
            question("May Claude use sites where you are signed in?", text, allow, never, cx)
        } else {
            let text = format!(
                "Your resources need an account: {sites}. Claude can search there in your own browser, where you are \
                 signed in, with Anthropic's extension Claude in Chrome. Add it to Chrome or Edge, sign in to it with \
                 the account that you use for Claude Code, restart the browser, and come back."
            );
            let get = Button::new("get-extension").primary().label("Set up Claude in Chrome");
            question(
                "Claude can't open sites with a login yet",
                text,
                get.on_click(|_, _, cx| cx.open_url(EXTENSION)),
                never,
                cx,
            )
        })
    }

    fn far_question(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.agent.asks_far {
            return None;
        }
        let text = "Claude works alone and asks nothing on the way. Its proposals and questions wait here for you. Each \
                    person takes some minutes and a part of what your Claude plan allows. You can stop it at any time, \
                    and it goes on from there when you start it again. Keep Heartwood open and the computer awake.";
        let answer = |id: &'static str, label: &'static str, people: usize| {
            Button::new(id).label(label).on_click(cx.listener(move |app, _, window, cx| {
                let outcome = app.start_run(people, cx);
                app.report(outcome, window, cx);
            }))
        };
        let (some, all) = (answer("some", "10 people", 10), answer("far", "Until my plan runs low", usize::MAX));
        Some(question("How far should Claude go?", text.into(), some.primary(), all, cx))
    }

    /// What is missing before Claude can be used
    fn setup(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (title, text) = match self.agent.status {
            Status::Ready => return None,
            Status::Unknown => ("Looking for Claude Code…", ""),
            Status::Missing => (
                "Install Claude Code",
                "Heartwood works with the Claude Code on this computer and with your own Claude account. Install it, \
                 sign in there once, and come back.",
            ),
            Status::SignedOut => (
                "Sign in to Claude Code",
                "Claude Code is installed, but nobody is signed in. Sign in there in the way you like. Heartwood never \
                 sees your account.",
            ),
        };
        let again = Button::new("look-again").label("Check again").on_click(cx.listener(|app, _, _, cx| {
            app.agent.status = Status::Unknown;
            app.look_for_claude(cx);
            cx.notify();
        }));
        let buttons = match self.agent.status {
            Status::Missing => {
                let install = Button::new("install").primary().label("How to install it");
                Some(div().child(install.on_click(|_, _, cx| cx.open_url(SETUP))).child(again))
            }
            Status::SignedOut => {
                let sign_in = Button::new("sign-in").primary().label("Open Claude Code");
                let sign_in = sign_in.on_click(cx.listener(|app, _, window, cx| {
                    app.report(claude::sign_in(), window, cx);
                }));
                Some(div().child(sign_in).child(again))
            }
            _ => None,
        };
        let theme = cx.theme();
        let card = div().v_flex().gap_2().p_4().rounded_lg().border_1().border_color(theme.border);
        Some(
            card.child(div().font_weight(FontWeight::BOLD).child(title))
                .when(!text.is_empty(), |card| card.child(div().text_color(theme.muted_foreground).child(text)))
                .children(buttons.map(|buttons| buttons.h_flex().gap_2().pt_1())),
        )
    }

    fn chat_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme();
        let (muted, danger, accent) = (theme.muted_foreground, theme.danger, theme.accent);
        let mut items: Vec<AnyElement> = Vec::new();
        for (i, item) in self.agent.chat.items.iter().enumerate() {
            items.push(match item.by {
                By::User => {
                    let text = div().max_w(px(560.0)).px_4().py_2().rounded_lg().bg(accent).child(item.text.clone());
                    div().flex().justify_end().child(text).into_any_element()
                }
                By::Claude => {
                    let text = with_living(&item.text, self.people());
                    self.show_note(format!("chat {i}"), &text, cx).into_any_element()
                }
                By::Tool => {
                    div().text_size(px(13.5)).text_color(muted).child(doing(&item.text, item.times)).into_any_element()
                }
                By::Error => div().text_color(danger).child(item.text.clone()).into_any_element(),
            });
        }
        if self.agent.running.is_some() {
            let working = format!("Working… {}", self.agent.used_text());
            let working = div().h_flex().gap_2().text_color(muted).child(Spinner::new().small()).child(working);
            items.push(working.into_any_element());
        }
        items
    }

    fn composer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let agent = &self.agent;
        let living = match agent.hidden {
            _ if agent.chat.living => Some("People who may be alive are shown to Claude".into()),
            0 => None,
            1 => Some("1 person is hidden from Claude".into()),
            hidden => Some(format!("{hidden} people are hidden from Claude")),
        };
        let living = living.map(|label: String| {
            let button = Button::new("hidden").ghost().small().label(label).tooltip("See who and why");
            let button = button.disabled(agent.running.is_some());
            button.on_click(cx.listener(|app, _, window, cx| app.show_hidden(None, window, cx)))
        });
        let button = if agent.running.is_some() {
            let stop = Button::new("stop").size(FIELD).icon(Icon::new(IconName::Square)).tooltip("Stop");
            stop.on_click(cx.listener(|app, _, _, cx| app.stop_claude(cx)))
        } else {
            let send = Button::new("send").primary().size(FIELD).icon(Icon::new(IconName::ArrowUp)).tooltip("Send");
            let send = send.loading(agent.copying).disabled(agent.status != Status::Ready || agent.copying);
            send.on_click(cx.listener(|app, _, window, cx| app.send(window, cx)))
        };
        let fresh = (!agent.chat.items.is_empty()).then(|| {
            let fresh = Button::new("new-chat").ghost().small().label("New chat");
            fresh.on_click(cx.listener(|app, _, _, cx| app.new_chat(cx)))
        });
        let attach = [("attach-files", "Attach files", false), ("attach-folder", "Attach a folder", true)];
        let attach = attach.map(|(id, label, folder)| {
            let button = Button::new(id).ghost().small().label(label).disabled(agent.copying);
            button.on_click(cx.listener(move |app, _, window, cx| app.choose_attached(folder, false, window, cx)))
        });
        let attached = agent.attached.iter().enumerate().map(|(i, attachment)| {
            let button =
                Button::new(SharedString::from(format!("attached {i}"))).small().label(attachment.label.clone());
            let button = button.icon(Icon::new(IconName::Close)).tooltip("Do not attach this").disabled(agent.copying);
            button.on_click(cx.listener(move |app, _, _, cx| {
                app.agent.attached.remove(i);
                cx.notify();
            }))
        });
        let attached: Vec<_> = attached.collect();
        // the tasks stay at hand in a chat
        let idle = agent.running.is_none() && agent.status == Status::Ready && !agent.chat.items.is_empty();
        let person = self.inspected().is_some();
        let tasks = TASKS.iter().filter(|(task, _, _)| person || !matches!(task, Task::Verify | Task::Relatives));
        let tasks = tasks.map(|&(task, name, _)| {
            let name = match (task, self.inspected()) {
                (Task::Verify, Some(p)) => format!("Verify {}", display_name(p)),
                (Task::Relatives, Some(p)) => format!("Find relatives of {}", display_name(p)),
                _ => name.to_string(),
            };
            let button = Button::new(SharedString::from(format!("again {name}"))).small().label(name);
            button.on_click(cx.listener(move |app, _, window, cx| app.start_task(task, window, cx)))
        });
        let tasks: Vec<_> = if idle { tasks.collect() } else { Vec::new() };
        let field = Textarea::new(&agent.input).aria_label("Message to Claude");
        div()
            .w_full()
            .max_w(px(760.0))
            .mx_auto()
            .px_8()
            .pt_2()
            .pb_4()
            .v_flex()
            .gap_2()
            .when(!tasks.is_empty(), |column| column.child(div().flex().flex_wrap().gap_2().children(tasks)))
            .when(!attached.is_empty(), |column| column.child(div().flex().flex_wrap().gap_2().children(attached)))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(div().flex_1().min_w_0().id("message").child(field))
                    .child(button),
            )
            .child(div().h_flex().gap_2().children(living).child(div().flex_1()).children(attach).children(fresh))
    }

    fn proposal_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let proposals = &self.agent.proposals;
        let waiting = proposals.iter().filter(|p| p.state == State::Waiting);
        let decided = proposals.iter().rev().filter(|p| p.state != State::Waiting).take(30);
        let count = waiting.clone().count();
        let title = match count {
            0 => "Nothing to decide".into(),
            1 => "1 proposal".into(),
            _ => format!("{count} proposals"),
        };
        let cards: Vec<AnyElement> = waiting.chain(decided).map(|p| self.proposal(p, cx)).collect();
        let list = div().size_full().v_flex().gap_3().px_4().pb_6().children(cards);
        div()
            .w(px(400.0))
            .flex_none()
            .h_full()
            .v_flex()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(div().px_4().py_3().font_weight(FontWeight::BOLD).child(title))
            .child(div().flex_1().min_h_0().child(list.overflow_y_scrollbar().id("proposals")))
    }

    fn proposal(&self, p: &Proposal, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, border, link) = (theme.muted_foreground, theme.border, theme.link);
        let number = p.number;
        let id = |name: &str| SharedString::from(format!("{name} {number}"));
        let name = |id: &String| {
            let person = self.people().iter().find(|q| q.id == *id);
            let new = self.agent.proposals.iter().find(|q| format!("#{}", q.number) == *id);
            person.map(display_name).or(new.map(Proposal::new_name)).unwrap_or(id).to_string()
        };
        let new = p.new_name();
        let title = if let Some(resource) = &p.resource {
            format!("Search in: {}", resource.title)
        } else if p.person.is_empty() {
            format!("New person: {new}")
        } else {
            name(&p.person)
        };
        let place = self.people().iter().position(|q| q.id == p.person);
        let title = div().id(id("proposed")).test_support().font_weight(FontWeight::BOLD).child(title);
        let title = title.when_some(place, |title, i| {
            title
                .role(Role::Button)
                .tab_index(0)
                .cursor_pointer()
                .text_color(link)
                .on_click(cx.listener(move |app, _, window, cx| app.click_person(i, window, cx)))
        });
        let state = match p.state {
            State::Waiting => p.confidence.clone(),
            State::Accepted => "accepted".into(),
            State::Rejected => "rejected".into(),
            State::Undone => "undone".into(),
        };
        let row = |label: String, text: AnyElement| {
            let label = div().flex_none().w(px(92.0)).text_color(muted).child(label);
            div().flex().child(label).child(div().flex_1().min_w_0().child(text))
        };
        let mut rows = Vec::new();
        for fact in p.facts.iter().filter(|fact| !(p.person.is_empty() && fact.key == "name")) {
            let show =
                |text: &str| if matches!(&*fact.key, "born" | "died") { readable(text) } else { text.to_string() };
            let old = (!fact.old.is_empty()).then(|| div().line_through().text_color(muted).child(show(&fact.old)));
            let new = if fact.new.is_empty() { "nothing".into() } else { show(&fact.new) };
            let text = div().v_flex().children(old).child(new).into_any_element();
            rows.push(row(proposals::label(&fact.key).to_string(), text));
        }
        for (label, people) in [("Parent", &p.parents), ("Partner", &p.partners), ("Child", &p.children)] {
            rows.extend(
                people.iter().map(|id| row(format!("Add {}", label.to_lowercase()), name(id).into_any_element())),
            );
        }
        if let Some(resource) = &p.resource {
            let url = resource.url.clone();
            let address = div().id(id("address")).cursor_pointer().text_color(link).truncate().child(url.clone());
            let address = address.on_click(move |_, _, cx| cx.open_url(&url));
            rows.push(row("Address".into(), address.into_any_element()));
            rows.push(row("Covers".into(), resource.covers.clone().into_any_element()));
            if resource.login {
                rows.push(row("Access".into(), "Only you can open it".into_any_element()));
            }
        }
        let decided = p.state != State::Waiting;
        let evidence = p.evidence.iter().chain(&p.findings).enumerate().map(|(i, e)| {
            let source = self.project.iter().flat_map(|q| &q.sources).find(|s| s.id == e.source);
            let title = source.map_or_else(|| format!("{} (new source)", e.source), |s| s.title.clone());
            let place = if e.place.is_empty() { title } else { format!("{title}, {}", e.place) };
            let web = e.url.starts_with("http").then(|| {
                let url = e.url.clone();
                let open = div().id(SharedString::from(format!("evidence {number} {i}"))).cursor_pointer();
                open.text_color(link).child("Open the page").on_click(move |_, _, cx| cx.open_url(&url))
            });
            let quote = (!e.quote.is_empty()).then(|| div().italic().child(format!("“{}”", e.quote)));
            let about = match e.text.as_str() {
                "" => format!("{}: {place}", proposals::label(&e.fact)),
                text => format!("{}: {}. {place}", e.fact, text.trim_end_matches('.')),
            };
            div().pl_3().border_l_2().border_color(border).child(about).children(quote).children(web)
        });
        let evidence: Vec<_> = if decided { Vec::new() } else { evidence.collect() };
        let bare = !decided && p.evidence.is_empty() && !p.facts.is_empty();
        let verify = p.verify.then(|| {
            let icon = Icon::new(IconName::BadgeCheck).text_color(cx.theme().primary);
            div().h_flex().gap_1().child(icon).child("Adds the verified badge")
        });
        let buttons = match p.state {
            State::Waiting => {
                let accept = Button::new(id("accept")).primary().small().label("Accept");
                let reject = Button::new(id("reject")).small().label("Reject");
                Some(
                    div()
                        .child(accept.on_click(cx.listener(move |app, _, window, cx| {
                            app.decide(number, proposals::accept, window, cx);
                        })))
                        .child(reject.on_click(cx.listener(move |app, _, window, cx| {
                            app.decide(number, proposals::reject, window, cx);
                        }))),
                )
            }
            State::Accepted => {
                let undo = Button::new(id("undo")).small().ghost().label("Undo").icon(Icon::new(IconName::Undo2));
                Some(div().child(undo.on_click(cx.listener(move |app, _, window, cx| {
                    app.decide(number, proposals::undo, window, cx);
                }))))
            }
            _ => None,
        };
        let reason = with_living(&p.reason, self.people()).replace("[[", "").replace("]]", "");
        div()
            .v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .when(decided, |card| card.opacity(0.75))
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .gap_2()
                    .child(title.min_w_0())
                    .child(div().flex_none().text_size(px(13.0)).text_color(muted).child(state)),
            )
            .children(rows)
            .children(verify)
            .when(!decided, |card| card.child(div().text_color(muted).child(reason)))
            .children(evidence)
            .when(bare, |card| card.child(div().text_color(cx.theme().warning).child("No source is given for this.")))
            .children(buttons.map(|buttons| buttons.h_flex().gap_2()))
            .into_any_element()
    }
}

/// Something that Claude needs to know first, with two answers
/// Heartwood's own: an acorn, from which a tree grows
pub fn mascot(size: Pixels) -> Img {
    static MASCOT: LazyLock<Arc<Image>> =
        LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../icons/mascot.svg").to_vec())));
    img(MASCOT.clone()).size(size).flex_none()
}

fn question(
    title: &'static str,
    text: String,
    first: Button,
    second: Button,
    cx: &Context<App>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    div()
        .v_flex()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(theme.primary)
        .child(div().font_weight(FontWeight::BOLD).child(title))
        .child(div().text_color(theme.muted_foreground).child(text))
        .child(div().h_flex().gap_2().pt_1().child(first).child(second))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::Test;
    use crate::import;
    use crate::proposals::{Evidence, Fact};
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{FileDropEvent, PlatformInput, TestAppContext};

    #[gpui_kit::test]
    async fn decide_about_a_proposal(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let path = tree.join("people/Thomas Oakley (1921).md");
        let before = fs::read_to_string(&path).unwrap();
        let source = crate::project::open(tree).unwrap().sources[0].id.clone();
        let evidence = Evidence { fact: "born".into(), source, quote: "3 Feb".into(), ..Default::default() };
        let fact = Fact { key: "born".into(), old: "2 FEB 1921".into(), new: "3 FEB 1921".into() };
        let proposal = Proposal {
            person: "Thomas Oakley (1921)".into(),
            facts: vec![fact],
            evidence: vec![evidence],
            verify: true,
            ..Default::default()
        };
        for _ in 0..2 {
            proposals::add(tree, &proposal).unwrap();
        }
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, _| assert!(window.try_find("task 0").is_none(), "not signed in"));
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                app.agent.status = Status::Ready;
                cx.notify();
            })
        });
        test.act(|window, _| window.find("task 0"));
        test.act(|window, cx| window.click("accept 1", cx));
        let verified = |test: &mut Test| {
            test.app
                .read_with(&test.cx, |app, _| app.people().iter().any(|p| p.id == "Thomas Oakley (1921)" && p.verified))
        };
        assert!(verified(&mut test));
        assert!(fs::read_to_string(&path).unwrap().contains("born: 3 FEB 1921\n"));
        test.act(|window, cx| window.click("accept 2", cx)); // out of date by now
        test.act(|window, cx| window.click("reject 2", cx));
        test.act(|window, _| assert!(window.try_find("reject 2").is_none()));

        test.act(|window, cx| window.click("proposed 1", cx));
        test.act(|window, _| window.find("is-verified"));
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, cx| window.click("undo 1", cx));
        assert!(!verified(&mut test));
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
    }

    /// The answer of a stopped question is not heard, and the chat is there after a restart
    #[gpui_kit::test]
    async fn chat(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|window, cx| window.click("Research", cx));
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                app.agent.add(By::User, "Hello");
                for event in [
                    Event::Session("s".into()),
                    Event::Tool("read_person".into()),
                    Event::Tool("read_person".into()),
                    Event::Text("Two ".into()),
                    Event::Text("words about [[Rose Oakley]]".into()),
                    Event::Done,
                ] {
                    app.hear(event, cx);
                }
            })
        });
        let items = |test: &mut Test| {
            test.app.read_with(&test.cx, |app, _| {
                app.agent.chat.items.iter().map(|item| (item.text.clone(), item.times)).collect::<Vec<_>>()
            })
        };
        let said = [("Hello", 1), ("read_person", 2), ("Two words about [[Rose Oakley]]", 1)];
        assert_eq!(items(&mut test), said.map(|(text, times)| (text.to_string(), times)));
        test.act(|_, cx| app.update(cx, |app, _| app.agent.open(tree)));
        assert_eq!(items(&mut test).len(), 3);
        test.act(|window, cx| window.click("new-chat", cx));
        assert!(items(&mut test).is_empty());
    }

    #[gpui_kit::test]
    async fn a_search_needs_a_person_and_a_resource(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        import::import(tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let mut test = Test::start(tree, cx).await;
        let app = test.app.clone();
        test.act(|_, cx| app.update(cx, |app, _| app.agent.status = Status::Ready));
        test.act(|window, cx| window.click("Research", cx));
        test.act(|window, cx| window.click("task 2", cx)); // nobody is chosen: back to the tree
        let card = test.card("Edith Marsh");
        test.act(|window, cx| window.click(card, cx));
        test.act(|window, cx| window.click("ask-claude", cx));
        test.act(|window, cx| window.click("task 2", cx));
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
        // living relatives are the user's decision
        test.act(|window, cx| window.click("task 0", cx));
        test.act(|window, _| {
            window.find("only-dead");
            window.find("see-hidden");
        });
        // someone who only lacks the mark
        test.act(|window, cx| app.update(cx, |app, cx| app.show_hidden(Some("Rose Oakley".into()), window, cx)));
        let before = app.read_with(&test.cx, |app, _| app.agent.hidden);
        test.act(|window, cx| window.click("show Rose Oakley", cx));
        assert_eq!(app.read_with(&test.cx, |app, _| app.agent.hidden), before - 1);
        assert_eq!(research::shown(tree), ["Rose Oakley"]);
        let rose = tree.join("people/Rose Oakley.md");
        let text = fs::read_to_string(&rose).unwrap();
        test.act(|window, cx| window.click("died Rose Oakley", cx));
        assert!(fs::read_to_string(&rose).unwrap().contains("deceased: true\n"));
        test.act(|window, cx| window.click("died Rose Oakley", cx)); // undo
        assert_eq!(fs::read_to_string(&rose).unwrap(), text);
        test.act(|window, cx| window.close_dialog(cx));

        // then it goes on by itself, from person to person
        test.act(|window, cx| window.click("only-dead", cx));
        test.act(|window, _| assert!(window.try_find("only-dead").is_none()));
        test.act(|window, cx| window.click("some", cx)); // no Claude in tests
        test.act(|_, cx| {
            app.update(cx, |app, cx| {
                assert!(app.agent.run.is_none() && app.agent.chat.done.is_empty(), "what failed is not done");
                let reader = Reader::open(&app.dir(), false).unwrap();
                let since = app.agent.chat.items.len();
                let run = Run { from: None, left: 5, since, people: 1, low: false };
                let first = run.next(&reader, &[], &[]).unwrap();
                let second = run.next(&reader, std::slice::from_ref(&first), &[]).unwrap();
                assert_ne!(first, second);
                let waits = Proposal { person: first.clone(), ..Default::default() };
                assert_eq!(run.next(&reader, &[], &[waits]).unwrap(), second);

                app.agent.run = Some(Run { low: true, ..run });
                app.agent.chat.done = vec![first];
                app.agent.add(By::User, "Someone");
                app.hear(Event::Text("Confirmed.\n- **Question:** Is there a grave in Hull?".into()), cx);
                app.hear(Event::Done, cx);
                let last = &app.agent.chat.items.last().unwrap().text;
                assert!(last.contains("running low") && last.ends_with("\n- Is there a grave in Hull?"), "{last}");
                assert!(app.agent.run.is_none() && app.agent.chat.done.len() == 1);
            })
        });
    }

    #[gpui_kit::test]
    async fn drop_files_on_the_chat(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        import::import(&tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let mut test = Test::start(&tree, cx).await;
        let app = test.app.clone();
        test.act(|_, cx| app.update(cx, |app, _| app.agent.status = Status::Ready));
        test.act(|window, cx| window.click("Research", cx));
        let files = ["Grave.jpg", "Letter.txt", "Setup.exe"].map(|name| dir.path().join(name));
        for file in &files {
            fs::write(file, "x").unwrap();
        }
        let position = test.act(|window, _| window.find("attach-files").bounds().center());
        let paths = ExternalPaths(files.into_iter().collect());
        test.act(|window, cx| {
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Entered { position, paths }), cx);
            window.render_frame(cx);
            window.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Submit { position }), cx);
        });
        test.act(|window, _| assert!(window.try_find("attached 2").is_none(), "not a program"));
        test.act(|window, cx| window.click("attached 0", cx));
        let documents = crate::web::documents_dir(&tree).unwrap();
        assert!(!documents.exists(), "copied only when it is sent");
        test.act(|window, cx| window.click("send", cx)); // no Claude in tests
        test.act(|window, _| assert!(window.try_find("attached 0").is_none()));
        assert_eq!(crate::mcp::documents(&tree), ["Letter.txt"]);
        let asked = app.read_with(&test.cx, |app, _| app.agent.chat.items[0].text.clone());
        assert_eq!(asked, "Read Letter.txt");
    }
}
