//! What goes back and forth between an AI and Heartwood. The program that the AI started writes each request and its
//! answer down, and the window shows them as they come. It is a file in the computer's local data, one line of JSON each.

use crate::project::fold;
use crate::settings::{self, local_dir};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Then the older half goes
const LARGEST: u64 = 1 << 20;
/// How much of an answer is kept
const LONGEST: usize = 4000;
/// How many requests the AI is told at once
const TOLD: usize = 50;
/// A request without an answer after this time was cut off
const PATIENCE: u64 = 30 * 60 * 1000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Call {
    /// The same in the line of the request and that of the answer
    pub id: String,
    /// Milliseconds since 1970
    pub at: u64,
    /// Which program asks
    pub by: String,
    /// When the Heartwood that answers it was built
    pub built: u64,
    pub tool: String,
    pub input: Value,
    pub answer: Option<Answer>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub at: u64,
    pub text: String,
    pub pictures: usize,
    pub failed: bool,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

pub fn file(tree: &Path) -> Result<PathBuf, String> {
    Ok(local_dir(tree)?.join("activity.jsonl"))
}

/// Only for looking at, so it may fail
fn add(tree: &Path, call: &Call) {
    let Ok(file) = file(tree) else { return };
    append(&file, &serde_json::to_string(call).expect("a call is plain data"), LARGEST).ok();
}

/// Adds a line to a file, which loses its older half when it is too large
pub fn append(file: &Path, line: &str, largest: u64) -> std::io::Result<()> {
    file.parent().map(fs::create_dir_all);
    if fs::metadata(file).is_ok_and(|about| about.len() > largest) {
        let text = fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        let half = text.floor_char_boundary(text.len() / 2);
        let from = text[half..].find('\n').map_or(text.len(), |end| half + end + 1);
        crate::project::write(file, &text[from..]).ok();
    }
    // in one piece, as two programs can write at once
    OpenOptions::new().create(true).append(true).open(file)?.write_all(format!("{line}\n").as_bytes())
}

/// The requests of earlier conversations for the AI, the latest first: all, those with some words, or one in full
pub fn told(tree: &Path, words: &str, id: &str, from: usize) -> Result<String, String> {
    let calls = list(tree, usize::MAX);
    if !id.is_empty() {
        let call = calls.iter().find(|call| call.id == id).ok_or_else(|| format!("There is no request \"{id}\"."))?;
        let answer = call.answer.as_ref().map_or("There was no answer.", |answer| &answer.text);
        return Ok(format!("{} {}\n{}\n\nAnswer:\n{answer}", call.tool, ago(call.at), call.input));
    }
    let words: Vec<String> = fold(words).split_whitespace().map(String::from).collect();
    let has = |call: &&Call| {
        let answer = call.answer.as_ref().map_or("", |answer| &answer.text);
        let text = fold(&format!("{} {} {answer}", call.tool, call.input));
        call.tool != "read_activity" && words.iter().all(|word| text.contains(word))
    };
    let found: Vec<&Call> = calls.iter().rev().filter(has).collect();
    let lines = found.iter().skip(from.max(1) - 1).take(TOLD).map(|call| {
        let short = |text: &str| text.chars().take(300).collect::<String>();
        let answer = match &call.answer {
            Some(answer) => {
                let line = answer.text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
                let pictures =
                    if answer.pictures > 0 { format!(", {} pictures", answer.pictures) } else { String::new() };
                format!("{}{pictures}: {}", if answer.failed { "failed" } else { "answered" }, short(line))
            }
            None => "no answer".into(),
        };
        format!("- {}, {} {}\n  {answer} [{}]", ago(call.at), call.tool, short(&call.input.to_string()), call.id)
    });
    let lines: Vec<String> = lines.collect();
    if lines.is_empty() {
        return Ok("No request is kept that fits.".into());
    }
    Ok(format!(
        "{} requests, the latest first, {} from number {}. The oldest are not kept. In brackets is the `id` that shows one \
         with its answer.\n{}",
        found.len(),
        lines.len(),
        from.max(1),
        lines.join("\n")
    ))
}

pub fn ask(tree: &Path, by: &str, tool: &str, input: &Value) -> Call {
    static NUMBER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let call = Call {
        id: format!("{}-{}-{number}", now(), std::process::id()),
        at: now(),
        by: by.into(),
        built: settings::built(),
        tool: tool.into(),
        input: input.clone(),
        answer: None,
    };
    add(tree, &call);
    call
}

pub fn answer(tree: &Path, call: &Call, text: &str, pictures: usize, failed: bool) {
    let cut = text.floor_char_boundary(LONGEST);
    let more = if cut < text.len() { "\n…" } else { "" };
    let answer = Answer { at: now(), text: format!("{}{more}", &text[..cut]), pictures, failed };
    // the request is known already
    add(tree, &Call { id: call.id.clone(), answer: Some(answer), ..Default::default() });
}

/// The oldest first, at most as many as asked for
pub fn list(tree: &Path, most: usize) -> Vec<Call> {
    let text = file(tree).ok().and_then(|file| fs::read(file).ok()).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let mut calls: Vec<Call> = Vec::new();
    for line in text.lines().filter_map(|line| serde_json::from_str::<Call>(line).ok()) {
        match line.answer {
            None => calls.push(line),
            Some(answer) => {
                if let Some(call) = calls.iter_mut().rev().find(|call| call.id == line.id) {
                    call.answer = Some(answer);
                }
            }
        }
    }
    calls.split_off(calls.len().saturating_sub(most))
}

pub fn clear(tree: &Path) -> Result<(), String> {
    match fs::remove_file(file(tree)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Could not clear the list: {e}")),
        _ => Ok(()),
    }
}

impl Call {
    pub fn is_running(&self) -> bool {
        self.answer.is_none() && now().saturating_sub(self.at) < PATIENCE
    }

    /// "0.4 s", or nothing while there is no answer
    pub fn took(&self) -> Option<String> {
        let time = Duration::from_millis(self.answer.as_ref()?.at.saturating_sub(self.at));
        Some(if time.as_secs() >= 10 {
            format!("{} s", time.as_secs())
        } else {
            format!("{:.1} s", time.as_secs_f32())
        })
    }

    /// What the request is about: the first of its texts that says something
    pub fn subject(&self) -> String {
        let keys = ["person", "id", "url", "name", "words", "title", "task", "from"];
        let found = keys.iter().find_map(|key| self.input[*key].as_str().filter(|text| !text.is_empty()));
        found.unwrap_or_default().trim_start_matches("[[").trim_end_matches("]]").into()
    }
}

/// What a tool did, for the user
pub fn doing(tool: &str) -> &str {
    match tool {
        "start_task" => "Read how to do a task",
        "read_progress" => "Looked where the research stands",
        "search_tree" => "Searched the whole tree",
        "tree_origins" => "Looked where the families lived",
        "name_variants" => "Looked up spellings of a name",
        "find_people" => "Searched for people",
        "read_person" => "Read about a person",
        "check_tree" => "Checked the whole tree",
        "next_people" => "Looked who comes next",
        "list_sources" => "Looked at the sources",
        "read_source" => "Read a source",
        "list_resources" => "Looked at the resources",
        "suggest_resource" => "Suggested a place to search",
        "open_scan" => "Opened a scan",
        "zoom" => "Zoomed in on the writing",
        "read_guide" => "Read about a region's records",
        "list_documents" => "Looked at the documents",
        "open_document" => "Opened a document",
        "list_proposals" => "Looked at the proposals",
        "propose" => "Made a proposal",
        "log_research" => "Wrote down the research",
        "read_notes" => "Read research notes",
        "read_activity" => "Looked at its earlier requests",
        "give_feedback" => "Left feedback about Heartwood",
        "write_note" => "Wrote a research note",
        other => other,
    }
}

/// How long ago something was
pub fn ago(at: u64) -> String {
    match now().saturating_sub(at) / 1000 {
        0..10 => "now".into(),
        s @ 10..60 => format!("{s} s ago"),
        s @ 60..3600 => format!("{} min ago", s / 60),
        s @ 3600..86400 => format!("{} h ago", s / 3600),
        s => format!("{} d ago", s / 86400),
    }
}

#[test]
fn requests_and_answers() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path();
    assert_eq!(list(tree, 10), []);
    let first = ask(tree, "some-ai", "read_person", &serde_json::json!({"id": "[[Ann]]"}));
    let second = ask(tree, "some-ai", "zoom", &Value::Null);
    answer(tree, &first, &"ž".repeat(LONGEST), 0, false);
    let calls = list(tree, 10);
    assert_eq!((calls.len(), calls[0].subject().as_str()), (2, "Ann"));
    assert!(calls[0].answer.as_ref().unwrap().text.ends_with("ž\n…") && calls[0].took().is_some());
    assert!(calls[1].is_running() && calls[1].id == second.id);
    // half a line, as after a crash
    let path = file(tree).unwrap();
    fs::write(&path, fs::read_to_string(&path).unwrap() + "{\"id\":\n").unwrap();
    assert_eq!(list(tree, 1), calls[1..]);
    fs::write(&path, "x\n".repeat(LARGEST as usize)).unwrap();
    ask(tree, "", "zoom", &Value::Null);
    assert!(fs::metadata(&path).unwrap().len() <= LARGEST + 200 && list(tree, 10).len() == 1);
    clear(tree).unwrap();
    assert_eq!(list(tree, 10), []);
}
