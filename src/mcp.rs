//! What the agent can do, as a server for the Model Context Protocol: the user's AI app starts this program with
//! `--mcp folder` and they exchange lines of JSON. It reads the tree, proposes changes and keeps notes in research/. It
//! writes no other file of the tree.

use crate::log::{self, Entry, RESULTS, Search};
use crate::proposals::{self, Evidence, FACTS, Fact, NewResource, Proposal, State};
use crate::research::{Reader, hash};
use crate::skills::{self, About};
use crate::web::{self, Look, Shown, Zoom};
use crate::{activity, attach, extension, feedback, gedcom::clean, import, project, settings};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

pub struct Server {
    /// The one that the last request was about, or empty before the first
    tree: RefCell<PathBuf>,
    /// Does it work on the tree that is open in Heartwood, whichever that is?
    follows: bool,
    /// What the AI app calls itself
    client: RefCell<String>,
    /// For a tree that is not in Heartwood. `tree` is an empty folder then.
    elsewhere: Option<Elsewhere>,
}

struct Elsewhere {
    /// Where the user puts documents and exported trees
    documents: Option<PathBuf>,
}

/// Answers until the app closes the connection. Without a tree it is about the one that is open in Heartwood.
pub fn serve(tree: Option<PathBuf>) {
    let follows = tree.is_none();
    let tree = RefCell::new(tree.unwrap_or_default());
    Server { tree, follows, client: Default::default(), elsewhere: None }.run();
}

/// Which tree the next request is about. `used` was the last one, `open` is the one in Heartwood, `window` says if the
/// user sees it, and `begins` if the request tells the AI which tree it is.
fn choose(used: &Path, open: Option<PathBuf>, window: bool, begins: bool) -> Result<PathBuf, String> {
    let name = |tree: &Path| tree.file_name().unwrap_or(tree.as_os_str()).to_string_lossy().into_owned();
    let Some(open) = open.filter(|tree| tree.is_dir()) else {
        return Err(
            "No tree is open in Heartwood. Ask the user to start Heartwood and to open their tree there, or to make \
                    a new one. Then try again."
                .into(),
        );
    };
    if used == open {
        return Ok(open); // also when the window was closed meanwhile
    }
    if !window {
        return Err(format!(
            "Heartwood is not running. Ask the user to start it and to open the tree they want to work on. The last one \
             was \"{}\", which opens by itself. Then try again.",
            name(&open)
        ));
    }
    if !used.as_os_str().is_empty() && !begins {
        return Err(format!(
            "Nothing was done: the user has opened another tree in Heartwood, \"{}\" instead of \"{}\". If this \
             conversation was about \"{1}\", ask the user whether to go on with \"{0}\" or to open \"{1}\" again. To work on \
             the one that is open now, call `read_progress` first.",
            name(&open),
            name(used)
        ));
    }
    Ok(open)
}

/// The same without a tree in Heartwood
pub fn serve_elsewhere(documents: Option<PathBuf>) {
    // the user chose the folder of their tree in the extension for trees that are kept elsewhere
    if let Some(tree) = documents.as_ref().filter(|folder| folder.join(project::PEOPLE).is_dir()) {
        return serve(Some(tree.clone()));
    }
    match settings::no_tree() {
        Ok(tree) => {
            let elsewhere = Some(Elsewhere { documents });
            let tree = RefCell::new(tree);
            Server { tree, follows: false, client: Default::default(), elsewhere }.run()
        }
        Err(e) => eprintln!("{e}"),
    }
}

/// These need a tree in Heartwood
const ONLY_IN_HEARTWOOD: [&str; 9] = [
    "read_activity",
    "list_resources",
    "suggest_resource",
    "list_proposals",
    "propose",
    "read_notes",
    "write_note",
    "read_progress",
    "log_research",
];
/// These write something down, so they say for which tree: the user can open another one during a conversation
const WRITE: [&str; 4] = ["propose", "suggest_resource", "write_note", "log_research"];
/// These read a tree, which can also be a GEDCOM file
const READ_TREE: [&str; 8] = [
    "search_tree",
    "tree_origins",
    "find_people",
    "read_person",
    "check_tree",
    "next_people",
    "list_sources",
    "read_source",
];
/// What is said differently without a tree
const ELSEWHERE: [(&str, &str); 3] = [
    ("name_variants", "How a surname can be written in records of other languages, for men and women."),
    (
        "list_documents",
        "The files in the folder that the user chose for documents and exported trees. With words, only those that have \
         all of them in their path.",
    ),
    (
        "open_document",
        "Open a file from the user's folder of documents: a picture, a book (PDF, DjVu, TIFF), a Word file, a \
         spreadsheet, a saved web page or a text. Texts come as Markdown, scans as pictures. A tree (.ged, .gdz) is read with the tools that take a `tree`.",
    ),
];
/// How many files are looked at in the folder of documents, and how many are listed at once
const MOST_FILES: usize = 10_000;
const LISTED: usize = 300;
/// How many scans are shown at once
const SCANS: usize = 6;

impl Server {
    fn run(&self) {
        let mut out = std::io::stdout().lock();
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            if let Some(answer) = self.answer(&line)
                && writeln!(out, "{answer}").and_then(|()| out.flush()).is_err()
            {
                return;
            }
        }
    }
}

const START_ELSEWHERE: &str = "\
- When the user wants to check their tree, verify someone, find relatives, read a document or get places to search, call
  `start_task` first: it says how to do it.";

const START: &str = "\
- You work on the tree that is open in Heartwood. `start_task` and `read_progress` tell its name: say it to the user in your
  first sentence, and go on without waiting for an answer. If the user seems to mean another tree, ask them to open that
  one in Heartwood. If none is open, ask them to open one.
- The user has the program Heartwood open beside this conversation. There they see what you do, decide about your
  proposals and answer your questions.
- Earlier conversations, perhaps with another AI, have worked on this tree. When the user wants to go on, or to develop or
  verify the tree, call `start_task` with the task `tree`: it says how, and where the research stands. For anything else
  about the tree, call `read_progress` first, and `start_task` for a task that it knows.
- A document that is attached to the chat itself is read there and not with `open_document`.";

fn start_task() -> Value {
    let names: Vec<&str> = skills::TASKS.iter().map(|(name, _, _)| *name).collect();
    let about: Vec<String> = skills::TASKS.iter().map(|(name, about, _)| format!("{name}: {about}")).collect();
    json!({
        "name": "start_task",
        "description": format!("How to do a task with the tree. Call it before anything else. {}.", about.join(". ")),
        "inputSchema": {"type": "object", "required": ["task"], "properties": {
            "task": {"type": "string", "enum": names},
            "person": {"type": "string", "description": "Whom it is about, or for tree whom to start from"},
        }},
        "annotations": {"readOnlyHint": true, "destructiveHint": false, "openWorldHint": false},
    })
}

/// Which tree it is, at the beginning of a conversation
fn named(reader: &Reader) -> String {
    let name = &reader.project.name;
    format!(
        "You work on the tree \"{name}\". Tell the user so, and give this name as `tree` to the tools that write.\n\n"
    )
}

fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    input[key].as_str().unwrap_or_default()
}

fn tools() -> Value {
    let id = json!({"type": "string", "description": "The exact id of a person, as other tools return it"});
    let ids = json!({"type": "array", "items": {"type": "string"}, "description":
        "Ids. For someone new whom you have proposed already, the number of that proposal, such as #5"});
    let facts: serde_json::Map<String, Value> =
        FACTS.iter().map(|(key, _)| (key.to_string(), json!({"type": "string"}))).collect();
    let found = |required: &[&str], properties: Value| {
        let mut all = json!({
        "source": {"type": "string", "description": "The id of a source in the tree. For a new source its title, with a url"},
        "place": {"type": "string", "description": "Where in the source: page, entry, number"},
        "quote": {"type": "string", "description": "The original words"},
        "url": {"type": "string", "description": "The page, picture or PDF where it can be seen"},
        "file": {"type": "string", "description": "The name of the attached document, if it is from one"},
        "part": {"type": "integer", "minimum": 1, "description": "The page, if the url or file is a PDF, DjVu or TIFF"},
        });
        all.as_object_mut().unwrap().extend(properties.as_object().unwrap().clone());
        json!({"type": "array", "items": {"type": "object", "required": required, "properties": all}})
    };
    let evidence = found(
        &["fact", "source"],
        json!({"fact": {"type": "string", "description": "What it shows: name, born, parents, or another property. One entry for each"}}),
    );
    let findings = found(
        &["kind", "text", "source"],
        json!({
            "kind": {"type": "string", "description": "Such as Occupation, Residence, Estate, Property, Education, \
                Military service, Religion, Hobby, Story, Photo, Grave"},
            "text": {"type": "string", "description": "What was found, with the year or years"},
            "photo": {"type": "boolean", "description": "The url or file is a picture worth seeing in the person's file: \
                the person, their grave or house, not a page of a register"},
        }),
    );
    let tool = |name: &str, description: &str, required: &[&str], mut properties: Value| {
        let mut required = required.to_vec();
        if WRITE.contains(&name) {
            properties["tree"] = json!({"type": "string", "description": "The name of the tree that this is for, as \
                `start_task` and `read_progress` tell it"});
            required.push("tree");
        }
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": properties, "required": required},
            // proposing leaves the tree as it is too
            "annotations": {"readOnlyHint": !WRITE.contains(&name) && name != "give_feedback",
                "destructiveHint": false, "openWorldHint": name == "open_scan"},
        })
    };
    let area = json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description":
        "Left, top, right and bottom in percent of the whole picture, as it is after `turn`. The left page of a double one is [0, 0, 50, 100]"});
    let guides: Vec<String> = skills::GUIDES.iter().map(|(name, about, _)| format!("{name}: {about}")).collect();
    let part = json!({"type": "integer", "minimum": 1, "description": "Which part of a long text, or page of a book"});
    let until =
        json!({"type": "integer", "minimum": 1, "description": "Show the scans from `part` up to this one, at most 6"});
    let turn = json!({"type": "integer", "enum": [0, 90, 180, 270], "description": "Turn it clockwise, in degrees"});
    let contrast = json!({"type": "boolean", "description": "For faded ink, stains and shadows: evens out the paper"});
    let kinds: Vec<String> = feedback::KINDS.iter().map(|(kind, about)| format!("{kind}: {about}")).collect();
    let find = json!({"type": "string", "description": "Only show where these words are, with their page. Beginnings of \
        words fit too, and accents do not matter. Much cheaper than reading a long text or book"});
    json!([
        tool(
            "search_tree",
            "Find words anywhere in the tree: people with their notes, sources, resources, research notes and what was \
            searched. Shows the lines with the words. Beginnings of words fit, accents do not matter, and names are found in \
            other spellings too. Use it before you search the web, and instead of guessing a title.",
            &["words"],
            json!({"words": {"type": "string", "description": "All of them have to be in the same file"}})
        ),
        tool(
            "tree_origins",
            "Where and when the families lived: places, periods and surnames, with how many people. Use it to choose \
            places to search that fit.",
            &[],
            json!({})
        ),
        tool(
            "name_variants",
            "How a surname is written in the tree, and how it can be written in records of other languages, for men and \
            women. Use it before you search an index, above all when a name was not found.",
            &["name"],
            json!({"name": {"type": "string", "description": "One surname"}})
        ),
        tool(
            "find_people",
            "People whose names have all of these words, with their years, and then those with a similar name in another \
            spelling. No words list everyone.",
            &[],
            json!({"words": {"type": "string"}})
        ),
        tool(
            "read_person",
            "One person with all that is known: facts, relatives, the notes in the file, proposals, and what was researched.",
            &["id"],
            json!({"id": id, "generations": {"type": "integer", "minimum": 1, "maximum": 10, "description": "Also list the \
                wider family: ancestors and descendants this many generations away, and from 2 on uncles, aunts and cousins"}})
        ),
        tool(
            "check_tree",
            "What looks wrong in the whole tree: impossible dates and ages, people who may be in it \
            twice, damaged files, people without a source.",
            &[],
            json!({})
        ),
        tool(
            "next_people",
            "Who to verify next, with what was done and what is missing: the ancestors generation by generation, then the \
            others. Leaves out who is verified.",
            &[],
            json!({"from": {"type": "string", "description": "The id of the one whose ancestors come first"}})
        ),
        tool(
            "read_guide",
            &format!("What to know about the records of a region. There are: {}.", guides.join("; ")),
            &["name"],
            json!({"name": {"type": "string"}})
        ),
        tool("list_sources", "The sources that the tree cites.", &[], json!({})),
        tool(
            "read_source",
            "One source with its text and who refers to it.",
            &["id"],
            json!({"id": {"type": "string"}})
        ),
        tool(
            "list_resources",
            "The places to search that the user knows, with what they cover and how to use them.",
            &[],
            json!({})
        ),
        tool(
            "open_scan",
            "Open a picture of a document or a book (PDF, DjVu, TIFF or an IIIF manifest) by its address on a website. A web \
            page that shows many scans as small previews works too: first it lists them, then `part` opens one in full size. \
            Other web pages you open with your own tools. If Heartwood cannot fetch it, try the address with your own \
            fetch tool or a browser before asking the user. Scans are kept, so opening one again costs nothing.",
            &["url"],
            json!({"url": {"type": "string"}, "part": part, "until": until, "find": find,
                "turn": turn, "contrast": contrast,
                "again": {"type": "boolean", "description": "Fetch it anew instead of taking the kept one"}})
        ),
        tool(
            "list_documents",
            "The names of the files that the user attached, now or earlier. With words, only those that have all of them.",
            &[],
            json!({"words": {"type": "string"}})
        ),
        tool(
            "open_document",
            "Open what the user attached, or the file of a source: a picture, a book (PDF, DjVu, TIFF), a Word file, a \
            spreadsheet, a saved web page or a text. Texts come as Markdown, scans as pictures.",
            &["name"],
            json!({"name": {"type": "string"}, "part": part, "until": until, "find": find, "turn": turn, "contrast": contrast})
        ),
        tool(
            "zoom",
            "Read handwriting or small print: cuts an area of a picture or a page of a book into enlarged slices that overlap.",
            &["area"],
            json!({"url": {"type": "string", "description": "A picture or book, as for open_scan"},
                "name": {"type": "string", "description": "Or a document, as for open_document"},
                "part": part, "area": area, "turn": turn, "contrast": contrast,
                "times": {"type": "number", "minimum": 3, "maximum": 10, "description": "How much larger, 3 if left out"},
                "from": {"type": "integer", "minimum": 1, "description": "The first slice, when there are more than fit"}})
        ),
        tool(
            "suggest_resource",
            "Propose another place to search, for this and later conversations. Use it by yourself whenever a website turns \
            out to be useful for this family, in the middle of other work too. The user decides if it is kept.",
            &["title", "url", "reason"],
            json!({"title": {"type": "string"}, "url": {"type": "string"},
                "covers": {"type": "string", "description": "Any of births, marriages, deaths, graves, lists, other"},
                "login": {"type": "boolean", "description": "Only for people with an account"},
                "reason": {"type": "string", "description": "What it is good for and how to search it"}})
        ),
        tool("list_proposals", "Your proposals so far and what the user decided.", &[], json!({})),
        tool(
            "propose",
            "Propose a change to one person, or a new person. The user sees it in Heartwood and decides. \
            Give only what changes.",
            &["reason", "confidence"],
            json!({
                "person": {"type": "string", "description": "The id of the person. Leave it out for someone new, who needs a name"},
                "facts": {"type": "object", "description": "Properties with their new values", "properties": facts,
                    "additionalProperties": false},
                "add_parents": ids, "add_partners": ids, "add_children": ids,
                "evidence": evidence,
                "findings": findings,
                "verify": {"type": "boolean", "description": "Also give the verified badge, or keep it. Needs evidence with a source. Required if the person is verified and the name, the birth date or a parent changes"},
                "confidence": {"type": "string", "enum": ["certain", "likely", "unsure"]},
                "reason": {"type": "string", "description": "Why, in one or two sentences for the user"},
            })
        ),
        tool(
            "read_progress",
            "Where the research of the whole tree stands: what was done last, answers and open questions of the user, \
            proposals, and whom to work on next. Read it at the beginning of a conversation.",
            &[],
            json!({})
        ),
        tool(
            "log_research",
            "Write down what you did about a person, so that the user sees it and the next conversation goes on from \
            there. Call it whenever you finish or leave a person, and after each long search. `read_person` shows it.",
            &["next"],
            json!({
                "person": {"type": "string", "description": "The id. Leave it out for what concerns the whole tree"},
                "searched": {"type": "array", "description": "Each place that you looked at since the last entry, above all \
                    where nothing was found", "items": {"type": "object", "required": ["where", "what", "result"], "properties": {
                    "where": {"type": "string", "description": "The register, index or site"},
                    "url": {"type": "string"},
                    "what": {"type": "string", "description": "Names in all spellings that you tried, years, pages"},
                    "result": {"type": "string", "enum": RESULTS.map(|(word, _)| word), "description": "closed: could not be opened"},
                    "note": {"type": "string"},
                }}},
                "note": {"type": "string", "description": "What to know about the person that is no fact for the tree: who was \
                    ruled out and why, doubts, ideas"},
                "questions": {"type": "array", "items": {"type": "string"}, "description": "What only the user can answer \
                    or open. Each complete by itself, with site, place, year and name"},
                "answers": {"type": "array", "description": "Open questions that were settled in this conversation",
                    "items": {"type": "object", "required": ["question", "answer"], "properties": {
                        "question": {"type": "string", "description": "In its exact words"}, "answer": {"type": "string"}}}},
                "next": {"type": "string", "description": "The next step for this person. Empty if nothing is left to search"},
            })
        ),
        tool(
            "read_activity",
            "The requests to Heartwood in this and earlier conversations, with their answers: what was opened, searched and \
            proposed, and what failed. For what was found and left open, `read_progress` and `read_person` are shorter.",
            &[],
            json!({
                "words": {"type": "string", "description": "Only requests that have all of these words, in the request or the answer"},
                "id": {"type": "string", "description": "One request with the beginning of its answer"},
                "from": {"type": "integer", "minimum": 1, "description": "The first to list, when there are more than fit"},
            })
        ),
        tool(
            "give_feedback",
            &format!(
                "Tell the makers of Heartwood what would have made this work easier. {}. It stays on this computer until the \
                 user passes it on.",
                kinds.join(". ")
            ),
            &["kind", "text"],
            json!({
                "kind": {"type": "string", "enum": feedback::KINDS.map(|(kind, _)| kind)},
                "tool": {"type": "string", "description": "Which tool it is about, or what a new one could be called"},
                "text": {"type": "string", "description": "What you wanted to do, what happened, what you did instead, and what \
                    would help. No names, places or other facts from the tree"},
            })
        ),
        tool(
            "read_notes",
            "Free notes about places, registers or families. Without a title, the titles.",
            &[],
            json!({"title": {"type": "string"}})
        ),
        tool(
            "write_note",
            "Keep a free note in the folder \"research\" of the tree about something that helps with many people, such as \
            how a register works. What concerns one person goes into log_research.",
            &["title", "text"],
            json!({
            "title": {"type": "string"}, "text": {"type": "string", "description": "Markdown"}})
        ),
    ])
}

impl Server {
    /// One message in, at most one out: notifications get no answer
    fn answer(&self, line: &str) -> Option<Value> {
        let failed = |id: Value, code: i32, message: &str| {
            Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
        };
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return failed(Value::Null, -32700, "This is not JSON");
        };
        let id = message.get("id")?.clone();
        let params = &message["params"];
        let result = match text(&message, "method") {
            "initialize" => {
                let asked = text(params, "protocolVersion");
                let version = VERSIONS.iter().find(|version| **version == asked).unwrap_or(&VERSIONS[0]);
                let icon = format!("data:image/png;base64,{}", STANDARD.encode(extension::ICON));
                let icon = json!({"src": icon, "mimeType": "image/png", "sizes": ["512x512"]});
                let mut hello = json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}, "prompts": {}},
                    "serverInfo": {"name": "heartwood", "title": "Heartwood", "version": env!("CARGO_PKG_VERSION"), "icons": [icon]},
                });
                hello["instructions"] = json!(match self.elsewhere {
                    Some(_) => format!("{}\n{START_ELSEWHERE}", skills::ELSEWHERE),
                    None => format!("{}\n{START}", skills::RULES),
                });
                *self.client.borrow_mut() = clean(text(&params["clientInfo"], "name"));
                hello
            }
            "ping" => json!({}),
            "tools/list" => {
                let mut tools = if self.elsewhere.is_some() { tools_elsewhere() } else { tools() };
                if let Some(tools) = tools.as_array_mut() {
                    tools.insert(0, start_task());
                }
                json!({"tools": tools})
            }
            "prompts/list" => {
                let prompts = skills::TASKS.iter().map(|(name, about, whom)| {
                    let required = *whom == About::Someone;
                    let person = json!([{"name": "person", "description": "Name of the person", "required": required}]);
                    let arguments = if *whom == About::Everyone { json!([]) } else { person };
                    json!({"name": name, "title": about, "description": about, "arguments": arguments})
                });
                json!({"prompts": prompts.collect::<Vec<_>>()})
            }
            "prompts/get" => match self
                .settle(true)
                .and_then(|()| self.task(text(params, "name"), text(&params["arguments"], "person")))
            {
                Ok(task) => json!({"messages": [{"role": "user", "content": {"type": "text", "text": task}}]}),
                Err(e) => return failed(id, -32602, &e),
            },
            "tools/call" => {
                let result = self.watched(text(params, "name"), &params["arguments"]);
                let failed = result.is_err();
                let content = result.unwrap_or_else(|e| vec![Shown::Text(e)]).into_iter().map(|shown| match shown {
                    Shown::Text(text) => json!({"type": "text", "text": text}),
                    Shown::Picture(jpeg) => {
                        let data = STANDARD.encode(jpeg);
                        json!({"type": "image", "data": data, "mimeType": "image/jpeg"})
                    }
                });
                json!({"content": content.collect::<Vec<_>>(), "isError": failed})
            }
            _ => return failed(id, -32601, "There is no such method"),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn tree(&self) -> PathBuf {
        self.tree.borrow().clone()
    }

    /// Turns to the tree that is open now
    fn settle(&self, begins: bool) -> Result<(), String> {
        if self.follows {
            let tree = choose(&self.tree(), settings::open_tree(), settings::is_open(), begins)?;
            self.tree.replace(tree);
        }
        Ok(())
    }

    /// So that the user sees in the window what is asked and answered
    fn watched(&self, tool: &str, input: &Value) -> Result<Vec<Shown>, String> {
        let failed = |error: &String| {
            let tree = self.tree();
            let project = project::open(&tree).ok();
            feedback::failed(&tree, project.as_ref(), &self.client.borrow(), tool, error);
        };
        if self.elsewhere.is_some() {
            return self.call(tool, input).inspect_err(failed);
        }
        self.settle(["start_task", "read_progress"].contains(&tool))?;
        let call = activity::ask(&self.tree(), &self.client.borrow(), tool, input);
        let result = self.call(tool, input).inspect_err(failed);
        let shown = result.as_deref().unwrap_or_default().iter();
        let texts =
            shown.clone().filter_map(|shown| if let Shown::Text(text) = shown { Some(text.as_str()) } else { None });
        let text = result.as_ref().err().cloned().unwrap_or_else(|| texts.collect::<Vec<_>>().join("\n"));
        let pictures = shown.filter(|shown| matches!(shown, Shown::Picture(_))).count();
        activity::answer(&self.tree(), &call, &text, pictures, result.is_err());
        result
    }

    fn call(&self, tool: &str, input: &Value) -> Result<Vec<Shown>, String> {
        if self.elsewhere.is_some() && ONLY_IN_HEARTWOOD.contains(&tool) {
            return Err(format!("\"{tool}\" works only with a tree in Heartwood."));
        }
        let exported = match self.elsewhere {
            Some(_) if READ_TREE.contains(&tool) => Some(self.exported(text(input, "tree"))?),
            _ => None,
        };
        // read each time: the user and other programs change the files meanwhile
        let reader = Reader::open(exported.as_ref().unwrap_or(&self.tree()))?;
        let (name, meant) = (&reader.project.name, text(input, "tree"));
        if WRITE.contains(&tool) && project::key(name) != project::key(meant) {
            return Err(format!(
                "Nothing was written: this is for the tree \"{meant}\", and \"{name}\" is the one that you work on. If the \
                 user has opened another tree meanwhile, ask which one they want. Else give \"{name}\" as `tree`."
            ));
        }
        match tool {
            "open_scan" => several(input, |part| self.scan(input, part)),
            "open_document" => {
                let path = self.document(&reader, text(input, "name"))?;
                several(input, |part| match look(input) {
                    plain if plain == Look::default() => web::show_document(&path, part, text(input, "find")),
                    look => {
                        let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the document: {e}"))?;
                        web::show_clearer(&bytes, part, look)
                    }
                })
            }
            "zoom" => {
                let path = match text(input, "url") {
                    "" => self.document(&reader, text(input, "name"))?,
                    url => web::open(&self.tree(), url, false)?.body,
                };
                let bytes = std::fs::read(&path).map_err(|e| format!("Could not read the picture: {e}"))?;
                let area = input["area"].as_array().into_iter().flatten().filter_map(|n| Some(n.as_f64()? as f32));
                let area = area.collect::<Vec<_>>().try_into().map_err(|_| "The area is four numbers.")?;
                let times = input["times"].as_f64().unwrap_or_default() as f32;
                let from = input["from"].as_u64().unwrap_or(1) as usize;
                web::zoom(&bytes, &Zoom { part: part(input), area, times, from, look: look(input) })
            }
            _ => self.say(&reader, tool, input).map(|text| vec![Shown::Text(text)]),
        }
    }

    /// A scan by its address, or one that a page or a list leads to
    fn scan(&self, input: &Value, part: usize) -> Result<Vec<Shown>, String> {
        let again = input["again"].as_bool().unwrap_or(false);
        let page = web::open(&self.tree(), text(input, "url"), again)?;
        let shown = |page: &web::Page, part: usize| match look(input) {
            look if look == Look::default() || page.is_web_page() => web::show(page, part, text(input, "find")),
            look => {
                let bytes = std::fs::read(&page.body).map_err(|e| format!("Could not read the picture: {e}"))?;
                web::show_clearer(&bytes, part, look)
            }
        };
        if input["part"].is_null()
            && text(input, "find").is_empty()
            && let Some(list) = web::gallery(&page)?
        {
            return Ok(vec![Shown::Text(list)]);
        }
        let listed = match web::listed_scan(&page, part)? {
            None => web::gallery_scan(&self.tree(), &page, part, again)?,
            listed => listed,
        };
        let Some((url, scans)) = listed else {
            return shown(&page, part);
        };
        if !text(input, "find").is_empty() {
            return Err("This book is only pictures, and only text can be searched.".into());
        }
        let scan = web::open(&self.tree(), &url, again)?;
        let about = format!("Page {} of {scans}. Its own address, for `zoom` and as evidence: {url}", part);
        Ok([vec![Shown::Text(about)], shown(&scan, 1)?].into_iter().flatten().collect())
    }

    /// A file that was attached for the AI, or that belongs to a source
    fn document(&self, reader: &Reader, name: &str) -> Result<PathBuf, String> {
        if self.elsewhere.is_some() {
            let path = self.own_file(name)?;
            return if is_tree(&path) {
                Err(format!("This is a tree. Give \"{name}\" as `tree` to the tools that read one."))
            } else if attach::readable(&path) {
                Ok(path)
            } else {
                Err(format!("\"{name}\" is not a kind of file that can be read here."))
            };
        }
        let attached = documents(&self.tree());
        if attached.iter().any(|file| file == name) {
            return Ok(web::documents_dir(&self.tree())?.join(name));
        }
        if let Some(file) = reader.source_files().find(|file| *file == name) {
            let file = crate::import::percent_decode(file);
            return project::attachment(&self.tree(), &file).ok_or("This file is not in the tree.".into());
        }
        Err(format!("There is no document \"{name}\". `list_documents` has the names of what is attached."))
    }

    /// The tools that answer with a text
    fn say(&self, reader: &Reader, tool: &str, input: &Value) -> Result<String, String> {
        match tool {
            "search_tree" => reader.search(text(input, "words")),
            "tree_origins" => Ok(reader.origins()),
            "name_variants" => reader.variants(text(input, "name")),
            "find_people" => Ok(reader.find_people(text(input, "words"))),
            "read_person" => {
                let generations = input["generations"].as_u64().unwrap_or(0) as usize;
                reader.person(text(input, "id"), generations, &proposals::list(&self.tree()))
            }
            "check_tree" => Ok(format!("{}\n\n{}", reader.overview(), reader.check())),
            "next_people" => reader.next_people(text(input, "from"), &proposals::list(&self.tree())),
            "read_progress" => Ok(format!("{}{}", named(reader), reader.progress(&proposals::list(&self.tree()))?)),
            "log_research" => self.log(reader, input),
            "read_guide" => {
                let guide = skills::GUIDES.iter().find(|(name, _, _)| *name == text(input, "name").to_lowercase());
                guide.map(|(_, _, text)| text.to_string()).ok_or("There is no such guide.".into())
            }
            "list_sources" => Ok(reader.sources()),
            "list_documents" if self.elsewhere.is_some() => self.own_files(text(input, "words")),
            "list_documents" => {
                let words = text(input, "words").to_lowercase();
                let mut names = documents(&self.tree());
                names.retain(|name| words.split_whitespace().all(|word| name.to_lowercase().contains(word)));
                Ok(if names.is_empty() { "There are none.".into() } else { names.join("\n") })
            }
            "read_source" => reader.source(text(input, "id")),
            "list_resources" => reader.resources(),
            "suggest_resource" => {
                let new = new_resource(input)?;
                match self.known_resource(reader, text(input, "url")) {
                    Some(known) => Ok(known),
                    None => self.keep(&new),
                }
            }
            "list_proposals" => Ok(self.proposals()),
            "read_notes" => reader.notes(text(input, "title")),
            "propose" => self.keep(&proposal(reader, input)?),
            "start_task" => self.task(text(input, "task"), text(input, "person")),
            "read_activity" => {
                let from = input["from"].as_u64().unwrap_or(1) as usize;
                activity::told(&self.tree(), text(input, "words"), text(input, "id"), from)
            }
            "give_feedback" => {
                let (kind, tool) = (text(input, "kind"), text(input, "tool"));
                feedback::give(&reader.project, &self.client.borrow(), kind, tool, text(input, "text"))?;
                Ok("Kept for the user, who can copy it in Heartwood under Research, Activity. Tell them in one line."
                    .into())
            }
            "write_note" => write_note(&self.tree(), text(input, "title"), text(input, "text")),
            _ => Err(format!("There is no tool \"{tool}\".")),
        }
    }

    /// How to do a task, with what the AI has to know about the tree
    fn task(&self, name: &str, person: &str) -> Result<String, String> {
        let about = match (name, person) {
            (_, "") => String::new(),
            ("tree", _) => format!("Start from: {person}"),
            _ => format!("The person: {person}"),
        };
        let known = skills::TASKS.iter().find(|(known, _, _)| *known == name);
        let (_, _, whom) = known.ok_or_else(|| format!("There is no task \"{name}\"."))?;
        if *whom == About::Someone && person.is_empty() {
            return Err("Ask the user which person this is about.".into());
        }
        let task = skills::task(name, &about).unwrap_or_default();
        if self.elsewhere.is_some() {
            return Ok(format!("{}\n{task}", skills::ELSEWHERE));
        }
        let reader = Reader::open(&self.tree())?;
        let mut state = match name {
            "tree" => reader.progress(&proposals::list(&self.tree()))?,
            _ => reader.overview(),
        };
        // to choose places to search, right after an import
        if name == "suggest" || name == "tree" && reader.project.resources.is_empty() {
            state += &format!("\n\n{}", reader.origins());
        }
        Ok(format!("{}\n{task}\n\n{}{state}\n\nResources:\n{}", skills::RULES, named(&reader), reader.resources()?))
    }

    /// What was done, for the user and for the next conversation
    fn log(&self, reader: &Reader, input: &Value) -> Result<String, String> {
        let person = match text(input, "person") {
            "" => "",
            name => &reader.find_person(name)?.id,
        };
        let mut searched = Vec::new();
        for item in input["searched"].as_array().into_iter().flatten() {
            let result = RESULTS.iter().find(|(word, _)| *word == text(item, "result"));
            let (_, result) = result.ok_or("Give a result for each search: found, nothing, unsure or closed.")?;
            if clean(text(item, "where")).is_empty() {
                return Err("Say for each search where it was.".into());
            }
            searched.push(Search {
                place: text(item, "where").into(),
                url: text(item, "url").into(),
                what: text(item, "what").into(),
                result: result.to_string(),
                note: text(item, "note").into(),
                ..Default::default()
            });
        }
        let questions = input["questions"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let answers = input["answers"].as_array().into_iter().flatten();
        let entry = Entry {
            searched,
            questions: questions.map(String::from).collect(),
            answers: answers.map(|a| (clean(text(a, "question")), text(a, "answer").into())).collect(),
            note: text(input, "note").into(),
            next: text(input, "next").into(),
            by: self.client.borrow().clone(),
        };
        log::add(&self.tree(), &reader.project.logs, person, &entry)?;
        Ok("Written down. The user sees it in Heartwood, and `read_progress` shows it to the next conversation.".into())
    }

    /// The folder that the user chose for documents and exported trees
    fn folder(&self) -> Result<PathBuf, String> {
        let folder = self.elsewhere.as_ref().and_then(|elsewhere| elsewhere.documents.as_ref());
        let folder = folder.ok_or(
            "The user has not chosen a folder of documents. It is a setting of the Heartwood extension, or \
             `--documents=folder` where Heartwood is started.",
        )?;
        folder.canonicalize().map_err(|e| format!("The folder of documents can't be read. {}: {e}", folder.display()))
    }

    /// A file in that folder, and nothing outside it
    fn own_file(&self, name: &str) -> Result<PathBuf, String> {
        let folder = self.folder()?;
        let file = folder.join(name).canonicalize().ok().filter(|file| file.starts_with(&folder) && file.is_file());
        file.ok_or_else(|| format!("There is no document \"{name}\". `list_documents` has the names."))
    }

    fn own_files(&self, words: &str) -> Result<String, String> {
        let folder = self.folder()?;
        let (mut folders, mut names, mut seen) = (vec![folder.clone()], Vec::new(), 0);
        while let Some(dir) = folders.pop().filter(|_| seen < MOST_FILES) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let (path, hidden) = (entry.path(), entry.file_name().to_string_lossy().starts_with('.'));
                seen += 1;
                // links are not followed: they can lead anywhere, also in a circle
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() && !hidden => folders.push(path),
                    Ok(kind) if kind.is_file() && !hidden && (is_tree(&path) || attach::readable(&path)) => {
                        let name = path.strip_prefix(&folder).unwrap_or(&path);
                        names.push(name.to_string_lossy().replace('\\', "/"));
                    }
                    _ => {}
                }
            }
        }
        let words = words.to_lowercase();
        names.retain(|name| words.split_whitespace().all(|word| name.to_lowercase().contains(word)));
        names.sort();
        let more = names.len().saturating_sub(LISTED);
        names.truncate(LISTED);
        if more > 0 {
            names.push(format!("… and {more} more. Give words from the name or folder."));
        }
        if seen >= MOST_FILES {
            names.push("The folder is too large to list all of it. Ask the user to choose a smaller one.".into());
        }
        Ok(if names.is_empty() { "There are none.".into() } else { names.join("\n") })
    }

    /// A GEDCOM file as a tree of Heartwood, made once for each version of the file. It lies among what was fetched, so
    /// clearing that in Preferences removes it too.
    fn exported(&self, name: &str) -> Result<PathBuf, String> {
        if name.is_empty() {
            return Err("Give the name of an exported tree (.ged or .gdz) as `tree`. `list_documents` has the names. \
                        Without one, ask the user to export the tree as GEDCOM into the folder of documents."
                .into());
        }
        let file = self.own_file(name)?;
        if !is_tree(&file) {
            return Err(format!("\"{name}\" is not a GEDCOM file (.ged or .gdz)."));
        }
        let bytes = std::fs::read(&file).map_err(|e| format!("Could not read {name}: {e}"))?;
        let trees = web::documents_dir(&self.tree())?;
        let made = trees.join(format!("{:016x}", hash(&bytes)));
        let title = project::file_name(&file.file_stem().unwrap_or_default().to_string_lossy());
        if !made.join(&title).is_dir() {
            // under another name until it is complete
            let half = trees.join(format!("half-{}", std::process::id()));
            std::fs::remove_dir_all(&half).ok();
            let failed = |e: std::io::Error| format!("Could not read the tree into {}: {e}", trees.display());
            std::fs::create_dir_all(half.join(&title)).map_err(failed)?;
            let imported = import::import(&half.join(&title), &file);
            let kept = imported.and_then(|()| {
                std::fs::create_dir_all(&made)
                    .and_then(|()| std::fs::rename(half.join(&title), made.join(&title)))
                    .or_else(|e| if made.join(&title).is_dir() { Ok(()) } else { Err(failed(e)) })
            });
            std::fs::remove_dir_all(&half).ok();
            kept?;
        }
        Ok(made.join(title))
    }

    /// What to say about a place that is listed, or that the user has decided about. This is no mistake of the AI.
    fn known_resource(&self, reader: &Reader, url: &str) -> Option<String> {
        let same = |other: &str| web::same_page(url, other);
        if let Some(listed) = reader.project.resources.iter().find(|r| r.url.as_deref().is_some_and(same)) {
            return Some(format!("Nothing to do: this is in the list already, as \"{}\".", listed.title));
        }
        let proposals = proposals::list(&self.tree());
        let known = proposals.iter().find(|p| p.resource.as_ref().is_some_and(|new| same(&new.url)))?;
        Some(format!("Nothing to do: this is proposal {} already, {}.", known.number, known.state.told()))
    }

    fn keep(&self, proposal: &Proposal) -> Result<String, String> {
        let same = |p: &&Proposal| Proposal { number: 0, ..Proposal::clone(p) } == *proposal;
        if let Some(same) = proposals::list(&self.tree()).iter().find(same) {
            return Err(format!("You have proposed this already, it is number {}.", same.number));
        }
        let number = proposals::add(&self.tree(), proposal)?;
        Ok(format!("Proposal {number} waits for the user's decision."))
    }

    fn proposals(&self) -> String {
        let lines = proposals::list(&self.tree()).into_iter().map(|p| {
            let person = Some(p.person).filter(|id| !id.is_empty());
            let facts: Vec<String> = p.facts.iter().map(|fact| format!("{}: {}", fact.key, fact.new)).collect();
            let state = p.state.told();
            let person = match &p.resource {
                Some(resource) => format!("the resource {}", resource.title),
                None => person.unwrap_or_else(|| "someone new".into()),
            };
            format!("{}. {person}, {}: {state}", p.number, facts.join(", "))
        });
        let lines: Vec<String> = lines.collect();
        if lines.is_empty() { "There are none yet.".into() } else { lines.join("\n") }
    }
}

fn is_tree(path: &Path) -> bool {
    matches!(&*project::ending(path), "ged" | "gdz")
}

/// The tools for a tree that is not in Heartwood
fn tools_elsewhere() -> Value {
    let mut tools = tools();
    let list = tools.as_array_mut().expect("it is a list");
    list.retain(|tool| !ONLY_IN_HEARTWOOD.contains(&text(tool, "name")));
    for tool in list {
        let name = text(tool, "name").to_string();
        if let Some((_, description)) = ELSEWHERE.iter().find(|(known, _)| *known == name) {
            tool["description"] = json!(description);
        }
        if READ_TREE.contains(&name.as_str()) {
            let schema = &mut tool["inputSchema"];
            schema["properties"]["tree"] =
                json!({"type": "string", "description": "The exported tree: a .ged or .gdz file from list_documents"});
            schema["required"].as_array_mut().expect("it is a list").push(json!("tree"));
        }
    }
    tools
}

fn look(input: &Value) -> Look {
    Look { turn: input["turn"].as_u64().unwrap_or(0), contrast: input["contrast"].as_bool().unwrap_or(false) }
}

/// One scan after the other, from `part` to `until`
fn several(input: &Value, one: impl Fn(usize) -> Result<Vec<Shown>, String>) -> Result<Vec<Shown>, String> {
    let first = part(input);
    let mut shown = one(first)?;
    let last = input["until"].as_u64().unwrap_or(0).min(first as u64 + SCANS as u64 - 1) as usize;
    // a text says itself how it goes on
    if !shown.iter().any(|shown| matches!(shown, Shown::Picture(_))) {
        return Ok(shown);
    }
    for part in first + 1..=last {
        match one(part) {
            Ok(more) => shown.extend(more),
            Err(e) => {
                shown.push(Shown::Text(e));
                break;
            }
        }
    }
    Ok(shown)
}

fn part(input: &Value) -> usize {
    input["part"].as_u64().unwrap_or(1) as usize
}

/// The names of what the user attached
pub fn documents(tree: &Path) -> Vec<String> {
    let files = web::documents_dir(tree).ok().and_then(|dir| std::fs::read_dir(dir).ok()).into_iter().flatten();
    let mut names: Vec<String> = files.flatten().map(|file| file.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn new_resource(input: &Value) -> Result<Proposal, String> {
    let (title, url) = (clean(text(input, "title")), clean(text(input, "url")));
    if title.is_empty() || !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("A resource needs a title and a web address.".into());
    }
    let login = input["login"].as_bool().unwrap_or(false);
    Ok(Proposal {
        resource: Some(NewResource { title, url, covers: clean(text(input, "covers")), login }),
        reason: text(input, "reason").trim().to_string(),
        ..Default::default()
    })
}

/// What the agent proposes, once it holds together. A new source can be something that the user attached to the chat, so
/// it may come without an address.
fn proposal(reader: &Reader, input: &Value) -> Result<Proposal, String> {
    let person = match text(input, "person") {
        "" => None,
        name => Some(reader.find_person(name)?),
    };
    let mut facts = Vec::new();
    for (key, new) in input["facts"].as_object().into_iter().flatten() {
        if !FACTS.iter().any(|(fact, _)| fact == key) {
            return Err(format!("\"{key}\" can't be proposed."));
        }
        let new = clean(new.as_str().ok_or_else(|| format!("\"{key}\" has to be a text."))?);
        let old = match person {
            Some(p) => project::value(&project::file(&reader.project.path, project::PEOPLE, &p.id)?, key)?,
            None => String::new(),
        };
        if old != new {
            facts.push(Fact { key: key.clone(), old, new });
        }
    }
    let ids = |key: &str| -> Result<Vec<String>, String> {
        let names = input[key].as_array().into_iter().flatten().filter_map(Value::as_str);
        let proposals = proposals::list(&reader.project.path);
        let new = |p: &&Proposal| p.person.is_empty() && p.resource.is_none();
        let find = |name: &str| match name.trim().strip_prefix('#') {
            Some(number) => match proposals.iter().filter(new).find(|p| p.number.to_string() == number) {
                Some(p) if p.state == State::Waiting => Ok(format!("#{number}")),
                Some(_) => {
                    proposals::newcomer(&proposals, name.trim())?.ok_or("The user did not want this person.".into())
                }
                None => Err(format!("Proposal {number} is not about someone new.")),
            },
            None => Ok(reader.project.people[reader.find(name)?].id.clone()),
        };
        names.map(find).collect()
    };
    let (parents, partners, children) = (ids("add_parents")?, ids("add_partners")?, ids("add_children")?);
    let (mut evidence, mut findings) = (Vec::new(), Vec::new());
    let items = |key: &'static str| input[key].as_array().into_iter().flatten().map(move |item| (key, item));
    for (key, item) in items("evidence").chain(items("findings")) {
        let mut item: Evidence = serde_json::from_value(item.clone()).map_err(|e| format!("{key}: {e}"))?;
        if key == "findings" && (clean(&item.fact).is_empty() || clean(&item.text).is_empty()) {
            return Err("A finding needs a kind and a text.".into());
        }
        let attached = documents(&reader.project.path).contains(&item.file);
        if !item.file.is_empty() && !attached {
            return Err(format!("There is no attached document \"{}\".", item.file));
        }
        if item.lacks_page(&reader.project.path) {
            return Err(format!("{key}: give the page of the book as part, so that Heartwood keeps it."));
        }
        item.source = match reader.find_source(&item.source) {
            Some(source) => source.id.clone(),
            None if !clean(&item.source).is_empty() => clean(&item.source),
            None => return Err("Name the source: an id from list_sources, or the title of a new one.".into()),
        };
        if key == "findings" { &mut findings } else { &mut evidence }.push(item);
    }
    let verify = input["verify"].as_bool().unwrap_or(false);
    if verify && evidence.is_empty() {
        let note = person.map(|p| project::file(&reader.project.path, project::PEOPLE, &p.id));
        let note = note.transpose()?.map(|file| project::note(&file)).transpose()?.unwrap_or_default();
        if !project::has_evidence(&note, &reader.project.sources) {
            return Err("The verified badge needs evidence with a source.".into());
        }
    }
    if person.is_none() && !facts.iter().any(|fact| fact.key == "name" && !fact.new.is_empty()) {
        return Err("Name the person by id, or give a new person a name.".into());
    }
    let known = person.map_or(0, |p| p.parents.len());
    if known + parents.len() > 2 {
        return Err("This person would have more than two parents. Tell the user which link looks wrong.".into());
    }
    if facts.is_empty()
        && !verify
        && evidence.is_empty()
        && findings.is_empty()
        && [&parents, &partners, &children].iter().all(|l| l.is_empty())
    {
        return Err("This changes nothing.".into());
    }
    let confidence = text(input, "confidence");
    if !["certain", "likely", "unsure"].contains(&confidence) || clean(text(input, "reason")).is_empty() {
        return Err("Give a reason and a confidence: certain, likely or unsure.".into());
    }
    let proposal = Proposal {
        person: person.map(|p| p.id.clone()).unwrap_or_default(),
        facts,
        parents,
        partners,
        children,
        evidence,
        findings,
        verify,
        confidence: confidence.into(),
        reason: clean(text(input, "reason")),
        ..Default::default()
    };
    let own = |p: &project::Person| p.id == proposal.person;
    if input["verify"].as_bool().is_none() && proposal.unverifies(&reader.project.people).any(own) {
        return Err(
            "This person is verified, and the change takes the badge away. Check whether the evidence, old and \
                    new, supports the name, the dates and the parents as they would be. If so, set `verify` to true to \
                    keep the badge. If not, set it to false and say in the reason what is missing."
                .into(),
        );
    }
    Ok(proposal)
}

/// Notes are new files in a folder of their own, so nothing of the user's is touched
fn write_note(tree: &Path, title: &str, text: &str) -> Result<String, String> {
    if clean(title).is_empty() || text.trim().is_empty() {
        return Err("A note needs a title and a text.".into());
    }
    let dir = tree.join("research");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let name = project::file_name(&format!("{} {title}", crate::dates::today()));
    let path = project::numbered(&name).map(|name| dir.join(name + ".md")).find(|path| !path.exists()).unwrap();
    project::write(&path, format!("{}\n", text.trim()))?;
    Ok("Kept.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import;

    fn server() -> (tempfile::TempDir, Server) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let tree = dir.path().to_path_buf();
        let tree = RefCell::new(tree);
        (dir, Server { tree, follows: false, client: Default::default(), elsewhere: None })
    }

    fn call(server: &Server, tool: &str, mut input: Value) -> (String, bool) {
        if WRITE.contains(&tool) && input["tree"].is_null() {
            input["tree"] = json!(server.tree().file_name().unwrap().to_string_lossy());
        }
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": input}});
        let answer = server.answer(&message.to_string()).unwrap();
        let result = &answer["result"];
        (result["content"][0]["text"].as_str().unwrap().into(), !result["isError"].as_bool().unwrap())
    }

    #[test]
    fn follows_the_open_tree() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b] = ["Marsh", "Oakley"].map(|name| dir.path().join(name));
        [&a, &b].into_iter().for_each(|tree| std::fs::create_dir(tree).unwrap());
        let (none, open) = (Path::new(""), |tree: &Path| Some(tree.to_path_buf()));
        assert!(choose(none, None, true, true).unwrap_err().contains("No tree is open"));
        assert!(choose(none, open(&dir.path().join("gone")), true, true).unwrap_err().contains("No tree is open"));
        assert!(choose(none, open(&a), false, true).unwrap_err().contains("not running"));
        assert_eq!(choose(none, open(&a), true, false).unwrap(), a);
        assert_eq!(choose(&a, open(&a), false, false).unwrap(), a, "the window was closed meanwhile");
        let other = choose(&a, open(&b), true, false).unwrap_err();
        assert!(other.contains("\"Oakley\" instead of \"Marsh\""), "{other}");
        assert_eq!(choose(&a, open(&b), true, true).unwrap(), b);

        // another conversation has turned to another tree
        let (_dir, server) = server();
        let note = |tree: &str| call(&server, "write_note", json!({"tree": tree, "title": "Hull", "text": "x"}));
        assert!(note("Marsh").0.starts_with("Nothing was written"));
        let name = server.tree().file_name().unwrap().to_string_lossy().into_owned();
        assert!(note(&name).1);
        assert!(call(&server, "read_progress", json!({})).0.contains(&name));
    }

    #[test]
    fn speaks_the_protocol() {
        let (_dir, server) = server();
        let hello = json!({"id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        assert_eq!(server.answer(&hello.to_string()).unwrap()["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(server.answer(r#"{"method": "notifications/initialized"}"#), None);
        assert_eq!(server.answer("{").unwrap()["error"]["code"], -32700);
        assert_eq!(server.answer(r#"{"id": 2, "method": "x"}"#).unwrap()["error"]["code"], -32601);
        let tools = server.answer(r#"{"id": 3, "method": "tools/list"}"#).unwrap();
        for tool in tools["result"]["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(!call(&server, name, json!({})).0.starts_with("There is no tool"), "{name}");
        }
    }

    #[test]
    fn guides_claude_in_another_program() {
        let (_dir, server) = server();
        let ask = |server: &Server, method: &str, params: Value| {
            server.answer(&json!({"id": 1, "method": method, "params": params}).to_string()).unwrap()["result"].clone()
        };
        assert!(ask(&server, "initialize", json!({}))["instructions"].as_str().unwrap().contains("start_task"));
        assert_eq!(ask(&server, "tools/list", json!({}))["tools"][0]["name"], "start_task");
        let prompts = ask(&server, "prompts/list", json!({}));
        for prompt in prompts["prompts"].as_array().unwrap() {
            let params = json!({"name": prompt["name"], "arguments": {"person": "Edith Marsh"}});
            let got = ask(&server, "prompts/get", params);
            let text = got["messages"][0]["content"]["text"].as_str().unwrap();
            assert!(text.contains("Task:") && text.contains("17 people"), "{text}");
        }
        assert!(!call(&server, "start_task", json!({"task": "verify"})).1, "about whom?");
        assert!(call(&server, "start_task", json!({"task": "tree"})).0.contains("How to verify one person"));
        assert!(call(&server, "read_guide", json!({"name": "Lithuania"})).0.contains("Kowno"));
        assert!(call(&server, "start_task", json!({"task": "check"})).1);
    }

    #[test]
    fn works_without_a_tree_of_its_own() {
        let (home, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (documents, tree) = (folder.path().join("Family"), home.path().to_path_buf());
        std::fs::create_dir_all(documents.join("scans")).unwrap();
        let family = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");
        std::fs::copy(family, documents.join("Our tree.GED")).unwrap();
        std::fs::write(documents.join("scans/34.jpg"), web::tests::jpeg(300, 300)).unwrap();
        std::fs::write(documents.join("scans/key.pem"), "secret").unwrap();
        std::fs::write(folder.path().join("private.txt"), "secret").unwrap();
        let elsewhere = Some(Elsewhere { documents: Some(documents.clone()) });
        let tree = RefCell::new(tree);
        let server = Server { tree, follows: false, client: Default::default(), elsewhere };
        let ask =
            |method: &str| server.answer(&json!({"id": 1, "method": method}).to_string()).unwrap()["result"].clone();

        // what the AI is told fits the tools that it has
        let hello = ask("initialize")["instructions"].as_str().unwrap().to_string();
        assert!(hello.contains("not in Heartwood") && hello.contains("start_task"));
        let tools = ask("tools/list")["tools"].as_array().unwrap().clone();
        let named = |name: &str| tools.iter().find(|tool| tool["name"] == name);
        assert!(named("propose").is_none() && named("zoom").is_some());
        assert_eq!(named("read_person").unwrap()["inputSchema"]["required"], json!(["id", "tree"]));
        for name in ONLY_IN_HEARTWOOD.iter().chain(&READ_TREE).chain(ELSEWHERE.iter().map(|(name, _)| name)) {
            assert!(super::tools().as_array().unwrap().iter().any(|tool| tool["name"] == *name), "{name}");
        }
        assert!(!call(&server, "propose", json!({})).1);
        let task = call(&server, "start_task", json!({"task": "verify", "person": "Edith Marsh"}));
        assert!(task.1 && task.0.contains("The person: Edith Marsh") && !task.0.contains("The tree:"));
        assert!(task.0.contains("Claude in Chrome") && task.0.contains("Lightpanda"), "browser before the user");

        // the user's folder, and nothing beside it
        assert_eq!(call(&server, "list_documents", json!({})).0, "Our tree.GED\nscans/34.jpg");
        assert_eq!(call(&server, "list_documents", json!({"words": "SCANS 34"})).0, "scans/34.jpg");
        assert!(call(&server, "zoom", json!({"name": "scans/34.jpg", "area": [0, 0, 50, 50]})).1);
        for name in ["../private.txt", "scans/key.pem", "scans", "", "Our tree.GED"] {
            assert!(!call(&server, "open_document", json!({"name": name})).1, "{name}");
        }
        assert!(!call(&server, "open_document", json!({"name": folder.path().join("private.txt")})).1);

        // the exported tree, also when it has changed
        let read = |tool: &str, mut input: Value| {
            input["tree"] = json!("Our tree.GED");
            call(&server, tool, input)
        };
        assert!(!call(&server, "check_tree", json!({})).1, "which tree?");
        assert!(!call(&server, "check_tree", json!({"tree": "scans/34.jpg"})).1);
        assert!(read("check_tree", json!({})).0.starts_with("Our tree: 17 people"));
        assert!(read("read_person", json!({"id": "Edith Marsh"})).1);
        assert!(read("find_people", json!({})).0.contains("Rose"));
        let text = std::fs::read_to_string(family).unwrap().replace("Edith", "Judith");
        std::fs::write(documents.join("Our tree.GED"), text).unwrap();
        assert!(read("read_person", json!({"id": "Judith Marsh"})).1);

        // scans of any public site; robots.txt still governs Heartwood's own requests
        let head = "200 OK\r\nContent-Type: text/html\r\n".to_string();
        let rules = b"User-agent: *\nDisallow: /closed".to_vec();
        let robots = ("/robots.txt", "200 OK\r\n".to_string(), rules);
        let (site, _) =
            web::tests::website(vec![robots, ("/a", head.clone(), b"Births".to_vec()), ("/closed", head, vec![])]);
        let page = call(&server, "open_scan", json!({"url": format!("{site}/a")}));
        assert!(!page.1 && page.0.contains("your own tool"), "{}", page.0);
        let closed = call(&server, "open_scan", json!({"url": format!("{site}/closed")}));
        assert!(!closed.1 && closed.0.contains("browser"), "{}", closed.0);

        let server = Server { elsewhere: Some(Elsewhere { documents: None }), ..server };
        assert!(call(&server, "list_documents", json!({})).0.contains("has not chosen"));
        assert!(call(&server, "read_guide", json!({"name": "lithuania"})).1);
    }

    /// Rose was born in 1985 and nothing says that she died
    #[test]
    fn everyone_is_there() {
        let (_dir, server) = server();
        let (rose, found) = call(&server, "read_person", json!({"id": "Rose Oakley"}));
        assert!(found && rose.contains("1985"), "{rose}");
        assert!(call(&server, "find_people", json!({})).0.contains("[[Rose Oakley]]"));
        let change = json!({"person": "Rose Oakley", "facts": {"born": "1986"}, "reason": "x", "confidence": "likely"});
        assert!(call(&server, "propose", change).1);
    }

    fn source_of(tree: &Path) -> String {
        project::open(tree).unwrap().sources[0].id.clone()
    }

    #[test]
    fn proposes_and_leaves_the_tree_alone() {
        let (dir, server) = server();
        let path = dir.path().join("people/Thomas Oakley (1921).md");
        let before = std::fs::read_to_string(&path).unwrap();
        let born = |facts: Value, more: Value| {
            let mut input =
                json!({"person": "[[thomas oakley (1921)]]", "facts": facts, "reason": "x", "confidence": "likely"});
            input.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            call(&server, "propose", input)
        };
        for (facts, more) in [
            (json!({"born": "2 FEB 1921"}), json!({})), // as it is
            (json!({"photo": "x.jpg"}), json!({})),
            (json!({"born": 1921}), json!({})),
            (json!({"born": "1922"}), json!({"evidence": [{"fact": "born", "source": " "}]})),
            (json!({"born": "1922"}), json!({"person": "Nobody"})),
            (json!({"born": "1922"}), json!({"person": ""})),
            (json!({"born": "1922"}), json!({"confidence": "very"})),
            (json!({}), json!({"verify": true})),
            (json!({}), json!({"add_parents": ["Vera Holt", "Edith Marsh", "Martin Oakley"]})),
        ] {
            let (text, ok) = born(facts, more);
            assert!(!ok, "{text}");
        }
        assert!(proposals::list(dir.path()).is_empty());
        assert!(born(json!({"born": "3 FEB 1921"}), json!({})).1);
        assert!(!born(json!({"born": "3 FEB 1921"}), json!({})).1, "twice");
        assert_eq!(proposals::list(dir.path())[0].facts[0].old, "2 FEB 1921");
        assert!(
            call(&server, "list_proposals", json!({})).0.contains("Thomas Oakley (1921), born: 3 FEB 1921: waiting")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        // the evidence is in the file already
        let ask = |tool: &str, input: Value| call(&server, tool, input).0;
        let vera = dir.path().join("people/Vera Holt.md");
        let lines = ["Name", "Born", "parents"].map(|fact| format!("- {fact}: [[{}]], p. 1\n", source_of(dir.path())));
        let as_it_was = std::fs::read(&vera).unwrap();
        let died = vec![("deceased", Some("true".into()))];
        project::save(&vera, &died, Some(&format!("## Evidence\n\n{}", lines.concat()))).unwrap();
        let next = ask("next_people", json!({}));
        let first = next.lines().nth(1).unwrap();
        assert!(first.contains("Vera Holt") && first.contains("propose the badge"), "{next}");
        assert!(ask("read_person", json!({"id": "Vera Holt"})).contains("propose the badge now"));
        assert!(first.contains("say in the reason: parents unknown"), "{next}");
        assert!(ask("read_person", json!({"id": "Vera Holt"})).contains("say in the reason: parents unknown"));
        let badge = json!({"person": "Vera Holt", "verify": true, "reason": "Her baptism", "confidence": "certain"});
        assert!(proposal(&Reader::open(dir.path()).unwrap(), &badge).unwrap().verify);
        std::fs::write(&vera, as_it_was).unwrap();
        // someone who is verified: whether the badge stays has to be said
        let edith = dir.path().join("people/Edith Marsh.md");
        let source = source_of(dir.path());
        let note = format!("## Evidence\n\n- [[{source}]]");
        project::save(&edith, &vec![("verified", Some("2026-12-28".into()))], Some(&note)).unwrap();
        let change = |facts: Value, more: Value| {
            let mut input = json!({"person": "Edith Marsh", "facts": facts, "reason": "x", "confidence": "likely"});
            input.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            proposal(&Reader::open(dir.path()).unwrap(), &input)
        };
        assert!(change(json!({"born": "1926"}), json!({})).unwrap_err().contains("is verified"));
        assert!(change(json!({"birthplace": "Hull", "died": "1997"}), json!({})).is_ok());
        let people = project::open(dir.path()).unwrap().people;
        for (verify, lost) in [(true, 0), (false, 1)] {
            let change = change(json!({"born": "1926"}), json!({"verify": verify})).unwrap();
            assert_eq!(change.unverifies(&people).count(), lost);
        }
        let parent = Proposal { children: vec!["Edith Marsh".into()], ..Default::default() };
        assert_eq!(parent.unverifies(&people).count(), 1);
        // the new person of an earlier proposal
        let new = |name: &str, partner: &str| {
            let facts = json!({"name": name});
            let new = json!({"facts": facts, "add_partners": [partner], "reason": "x", "confidence": "likely"});
            call(&server, "propose", new)
        };
        for (name, partner) in [("Amos Marsh", "Edith Marsh"), ("Ada Finch", "#2")] {
            let (text, ok) = new(name, partner);
            assert!(ok, "{text}");
        }
        assert!(!new("Ada Finch 2", "#1").1 && !new("Ada Finch 2", "#9").1);
        assert_eq!(proposals::list(dir.path())[2].partners, ["#2"]);

        // the next conversation goes on where this one ends
        let log = |input: Value| call(&server, "log_research", input);
        assert!(!log(json!({"person": "Thomas Oakley (1921)", "searched": [{"where": "Hull"}], "next": ""})).1);
        assert!(!log(json!({"person": "Nobody", "next": ""})).1);
        let hello = json!({"id": 0, "method": "initialize", "params": {"clientInfo": {"name": "some-ai"}}});
        server.answer(&hello.to_string());
        let searched =
            json!([{"where": "Hull baptisms", "what": "1918-1922", "result": "nothing", "url": "https://a.org/b"}]);
        let next = json!({"person": "[[Walter Marsh]]", "searched": searched, "next": "Look in York",
            "questions": ["Is there a family Bible?"], "note": "Not the baker"});
        assert!(log(next).1);
        assert!(log(json!({"person": "Thomas Oakley (1921)", "next": "Ask in Hull"})).1);
        let progress = call(&server, "read_progress", json!({})).0;
        assert!(progress.contains("- Walter Marsh: next: Look in York"), "{progress}");
        assert!(
            progress.contains("Walter Marsh: Is there a family Bible?") && progress.contains("no evidence yet for")
        );
        let walter = call(&server, "read_person", json!({"id": "Walter Marsh"})).0;
        assert!(walter.contains("Hull baptisms https://a.org/b, 1918-1922: nothing found"), "{walter}");
        assert!(walter.contains("Not the baker") && walter.contains("not answered yet"));
        let project = project::open(dir.path()).unwrap();
        let file = project.logs.iter().find(|log| log.about == "Walter Marsh").unwrap();
        assert_eq!(file.by, "some-ai");
        log::answer(dir.path(), &file.id, "Is there a family Bible?", "Yes, at my aunt's").unwrap();
        let task = call(&server, "start_task", json!({"task": "tree"})).0;
        assert!(task.contains("Answer: Yes, at my aunt's"), "{task}");
        let first = task.split("Next:\n").nth(1).unwrap().lines().next().unwrap();
        assert!(first.contains("Walter Marsh") && first.contains("HAS ANSWERED"), "{first}");
        // and the user sees all of it
        let asked = activity::list(dir.path(), 100);
        let last = asked.last().unwrap();
        assert_eq!((last.by.as_str(), last.tool.as_str()), ("some-ai", "start_task"));
        assert!(asked.iter().any(|call| call.answer.as_ref().is_some_and(|answer| answer.failed)));

        assert!(call(&server, "write_note", json!({"title": "../a: b", "text": "Looked."})).1);
        assert_eq!(std::fs::read_dir(dir.path().join("research")).unwrap().count(), 3);
    }

    #[test]
    fn remembers_and_gives_feedback() {
        let (dir, server) = server();
        let tree = dir.path();
        let family = call(&server, "read_person", json!({"id": "Rose Oakley", "generations": 2})).0;
        assert!(family.contains("Ancestors, generation 2:") && family.contains("child of "), "{family}");
        let file = tree.join("people/Rose Oakley.md");
        let text = std::fs::read_to_string(&file).unwrap().replacen("---\n", "---\nnickname: Rosie\n", 1);
        std::fs::write(file, text).unwrap();
        assert!(call(&server, "read_person", json!({"id": "Rose Oakley"})).0.contains("nickname: Rosie\n"));

        assert!(!call(&server, "read_person", json!({"id": "Rose Nobody"})).1);
        let asked = call(&server, "read_activity", json!({"words": "rose nobody"})).0;
        assert!(asked.starts_with("1 requests") && asked.contains("failed: There is nobody"), "{asked}");
        let id = asked.rsplit_once('[').unwrap().1.trim_end_matches(']');
        assert!(call(&server, "read_activity", json!({"id": id})).0.contains("Answer:\nThere is nobody"));
        assert!(call(&server, "read_activity", json!({"from": 3})).0.contains("1 from number 3"));

        let given = json!({"kind": "missing", "tool": "split", "text": "Rose Oakley is on a page that I had to cut."});
        assert!(call(&server, "give_feedback", given).0.starts_with("Kept"));
        assert!(!call(&server, "give_feedback", json!({"kind": "missing"})).1);
        let kept = feedback::report(&feedback::list(tree));
        assert!(kept.contains("[failed call, read_person] There is nobody called \"…\""), "{kept}");
        assert!(kept.contains("[missing, split] … … is on a page") && !kept.contains("Rose"), "{kept}");

        // after an import, the AI learns where to look for places to search
        assert!(call(&server, "start_task", json!({"task": "tree"})).0.contains("- Arras, France: 1"));
    }

    #[test]
    fn many_scans_at_once() {
        let (_dir, server) = server();
        let head = |kind: &str| format!("200 OK\r\nContent-Type: {kind}\r\n");
        let index = "<a href=/1.jpg><img src=/t/1.jpg></a><a href=/2.jpg><img src=/t/2.jpg></a>";
        let (site, _) = web::tests::website(vec![
            ("/", head("text/html"), index.into()),
            ("/1.jpg", head("image/jpeg"), web::tests::jpeg(300, 200)),
            ("/2.jpg", head("image/jpeg"), web::tests::jpeg(300, 200)),
        ]);
        let list = call(&server, "open_scan", json!({"url": site}));
        assert!(list.1 && list.0.contains("shows 2 scans"), "{}", list.0);
        let all = json!({"url": site, "part": 1, "until": 9, "turn": 90, "contrast": true});
        let shown = server.call("open_scan", &all).unwrap();
        let text = |i: usize| if let Shown::Text(text) = &shown[i] { text.clone() } else { String::new() };
        assert!(text(0).contains(&format!("as evidence: {site}/1.jpg")), "{}", text(0));
        assert!(text(1).contains("200 × 300"), "{}", text(1));
        let pictures = shown.iter().filter(|shown| matches!(shown, Shown::Picture(_))).count();
        assert_eq!((pictures, text(shown.len() - 1)), (2, "This page shows only 2 scans.".into()));
        let zoomed = json!({"url": format!("{site}/1.jpg"), "area": [0, 0, 50, 100], "turn": 270});
        assert!(call(&server, "zoom", zoomed).0.contains("Turned by 270"));
    }

    #[test]
    fn searches_and_reads() {
        let (dir, server) = server();
        let tree = dir.path();
        assert!(call(&server, "list_resources", json!({})).0.contains("no resources"));
        let scan = web::tests::jpeg(300, 300);
        let head = "200 OK\r\nContent-Type: image/jpeg\r\n".to_string();
        let (site, _) = web::tests::website(vec![("/34.jpg", head, scan.clone())]);
        let url = format!("{site}/34.jpg");
        assert!(call(&server, "suggest_resource", json!({"title": "Hull", "url": site, "reason": "By year."})).1);
        proposals::accept(tree, proposals::list(tree).remove(0)).unwrap();
        assert!(call(&server, "list_resources", json!({})).0.contains("By year."));
        let again = json!({"title": "Hull again", "url": format!("{site}/#top"), "reason": "x"});
        assert!(call(&server, "suggest_resource", again).0.contains("in the list already, as \"Hull\""));
        assert!(call(&server, "open_scan", json!({"url": url})).1);
        assert!(
            call(&server, "zoom", json!({"url": url, "area": [0, 0, 50, 50]})).0.contains("3 times, slices 1 to 1")
        );
        assert!(!call(&server, "zoom", json!({"url": url, "area": [0, 0]})).1);

        // the scan goes into the tree with what it proves
        let evidence = json!([{"fact": "born", "source": "Hull 1926", "url": url}]);
        let findings = json!([{"kind": "Occupation", "text": "Weaver", "source": "Hull 1926", "url": url}]);
        let born = json!({"person": "Edith Marsh", "facts": {"born": "1926"}, "evidence": evidence, "reason": "x",
            "findings": findings, "confidence": "likely"});
        let empty = json!({"person": "Edith Marsh", "findings": [{"kind": "Story", "source": "Hull 1926", "url": url}],
            "reason": "x", "confidence": "likely"});
        assert!(!call(&server, "propose", empty).1);
        assert!(call(&server, "propose", born).1);
        proposals::accept(tree, proposals::list(tree).remove(1)).unwrap();
        assert_eq!(std::fs::read(tree.join("media/Hull 1926.jpg")).unwrap(), scan);

        // of a book, only the page
        std::fs::create_dir_all(web::documents_dir(tree).unwrap()).unwrap();
        std::fs::write(web::documents_dir(tree).unwrap().join("Book.djvu"), web::tests::djvu_book()).unwrap();
        assert!(call(&server, "zoom", json!({"name": "Book.djvu", "area": [0, 0, 50, 50]})).0.contains("Page 1 of 1"));
        let mut buried = json!({"person": "Edith Marsh", "facts": {"deathplace": "Hull"}, "reason": "x",
            "evidence": [{"fact": "deathplace", "source": "Burials", "file": "Book.djvu"}], "confidence": "likely"});
        assert!(call(&server, "propose", buried.clone()).0.contains("as part"));
        buried["evidence"][0]["part"] = json!(1);
        assert!(call(&server, "propose", buried).1);
        proposals::accept(tree, proposals::list(tree).remove(2)).unwrap();
        assert!(std::fs::read(tree.join("media/Burials.jpg")).unwrap().starts_with(b"\xff\xd8"));

        // a page as a browser saves it
        std::fs::write(web::documents_dir(tree).unwrap().join("Page.html"), "<p>Edith <b>Marsh</b>").unwrap();
        assert_eq!(call(&server, "list_documents", json!({})).0, "Book.djvu\nPage.html");
        assert_eq!(call(&server, "list_documents", json!({"words": "book"})).0, "Book.djvu");
        assert!(call(&server, "open_document", json!({"name": "Page.html"})).0.contains("Marsh"));
        assert!(call(&server, "open_document", json!({"name": "Page.html", "find": "mar"})).0.starts_with("1 places"));
        assert!(!call(&server, "open_scan", json!({"url": url, "find": "mar"})).1, "a picture has no text");

        assert!(call(&server, "read_source", json!({"id": "Hull 1926"})).0.contains("file: media/Hull 1926.jpg"));
        assert!(call(&server, "open_document", json!({"name": "media/Hull 1926.jpg"})).1);
        assert!(!call(&server, "open_document", json!({"name": "people/Edith Marsh.md"})).1);
        assert!(!call(&server, "open_document", json!({"name": "../chat.json"})).1);

        assert!(call(&server, "write_note", json!({"title": "Marsh", "text": "Not in Hull. See [[Rose Oakley]]."})).1);
        let titles = call(&server, "read_notes", json!({})).0;
        assert!(titles.ends_with(" Marsh"), "{titles}");
        assert_eq!(call(&server, "read_notes", json!({"title": titles})).0, "Not in Hull. See [[Rose Oakley]].");
        let grave =
            |url: &str| call(&server, "suggest_resource", json!({"title": "Graves", "url": url, "reason": "x"}));
        assert!(grave("https://www.example.org/graves/").0.contains("waits for"));
        assert!(grave("http://example.org/graves").0.ends_with("already, waiting."));
        proposals::reject(tree, proposals::list(tree).pop().unwrap()).unwrap();
        assert!(grave("https://example.org/graves").0.contains("rejected by the user"));
        assert!(!call(&server, "read_notes", json!({"title": "../people/Edith Marsh"})).1);
    }
}
