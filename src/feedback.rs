//! What an AI missed in Heartwood: a tool, a format, a call that failed. It is kept on this computer for all trees
//! together, and the user can copy it to whoever works on Heartwood. Nothing is sent. What the tree says about people is
//! taken out before it is written down.

use crate::activity::{self, append};
use crate::project::Project;
use crate::settings;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Then the older half goes
const LARGEST: u64 = 200_000;
const LONGEST: usize = 2000;

/// A word for the AI, and what it means
pub const KINDS: [(&str, &str); 4] = [
    ("missing", "a tool or option that is not there, also what you did with a script of your own"),
    ("format", "a kind of file or page that could not be read"),
    ("wrong", "a tool that failed or gave a wrong or useless answer"),
    ("tedious", "something that works but takes too many steps, or an instruction that is unclear"),
];
/// A call that failed, which Heartwood writes down by itself
const FAILED: &str = "failed call";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// Milliseconds since 1970
    pub at: u64,
    /// Which AI app
    pub by: String,
    pub version: String,
    pub kind: String,
    pub tool: String,
    pub text: String,
}

fn file(tree: &Path) -> Result<PathBuf, String> {
    if cfg!(test) {
        return Ok(settings::local_dir(tree)?.join("feedback.jsonl"));
    }
    Ok(settings::local_data().ok_or("There is no folder for the app's data")?.with_file_name("feedback.jsonl"))
}

/// Without the people of the tree and their villages, addresses, files, and what stands in quotes if `quotes` is false
fn cleaned(text: &str, project: Option<&Project>, quotes: bool) -> String {
    static WEB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(https?://[^/\s"?#]+)[^\s")]*"#).unwrap());
    static FILE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)(\b[a-z]:\\|/home/|/users/|\\\\)[^\n:]*").unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[[^\]]*\]\]").unwrap());
    static QUOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""[^"\n]*""#).unwrap());
    let mut text = LINK.replace_all(text, "…").into_owned();
    if !quotes {
        text = QUOTE.replace_all(&text, "\"…\"").into_owned();
    }
    let people = project.map_or(&[][..], |project| &project.people);
    let mut private = BTreeSet::new();
    for p in people {
        let names = [Some(&p.id), Some(&p.name), p.married_name.as_ref()].into_iter().flatten();
        private.extend(names.flat_map(|name| name.split(|c: char| !c.is_alphabetic())));
        for place in [&p.birthplace, &p.deathplace].into_iter().flatten() {
            // the country says for which region something is missing
            let parts: Vec<&str> = place.split(',').map(str::trim).collect();
            private.extend(&parts[..parts.len() - 1]);
        }
    }
    let private: Vec<String> = private.into_iter().filter(|word| word.chars().count() > 2).map(regex::escape).collect();
    if !private.is_empty() {
        // too many names for one pattern make it too large
        for some in private.chunks(500) {
            if let Ok(names) = Regex::new(&format!(r"\b(?:{})\b", some.join("|"))) {
                text = names.replace_all(&text, "…").into_owned();
            }
        }
    }
    let text = WEB.replace_all(&text, "$1/…");
    let text = FILE.replace_all(&text, "…");
    text[..text.floor_char_boundary(LONGEST)].trim().to_string()
}

fn add(tree: &Path, item: Item) -> Result<(), String> {
    let line = serde_json::to_string(&item).expect("it is plain data");
    append(&file(tree)?, &line, LARGEST).map_err(|e| format!("The feedback could not be kept: {e}"))
}

/// What the AI says itself
pub fn give(project: &Project, by: &str, kind: &str, tool: &str, text: &str) -> Result<(), String> {
    if !KINDS.iter().any(|(known, _)| *known == kind) {
        return Err("Give a kind: missing, format, wrong or tedious.".into());
    }
    let text = cleaned(text, Some(project), true);
    if text.is_empty() {
        return Err("Say what is missing or went wrong.".into());
    }
    let tool = cleaned(tool, Some(project), true);
    let item = Item {
        at: activity::now(),
        by: by.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        kind: kind.into(),
        tool,
        text,
    };
    add(&project.path, item)
}

/// A call that failed. Only for looking at, so it may fail itself.
pub fn failed(tree: &Path, project: Option<&Project>, by: &str, tool: &str, error: &str) {
    let text = match project {
        Some(project) => cleaned(error, Some(project), false),
        None => "The tree could not be read.".into(),
    };
    let item = Item {
        at: activity::now(),
        by: by.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        kind: FAILED.into(),
        tool: cleaned(tool, project, false),
        text,
    };
    add(tree, item).ok();
}

/// What is there, the oldest first, and how often the same was said
pub fn list(tree: &Path) -> Vec<(Item, usize)> {
    let text = file(tree).ok().and_then(|file| fs::read(file).ok()).unwrap_or_default();
    let mut items: Vec<(Item, usize)> = Vec::new();
    for item in String::from_utf8_lossy(&text).lines().filter_map(|line| serde_json::from_str::<Item>(line).ok()) {
        let same = |known: &&mut (Item, usize)| {
            (&known.0.kind, &known.0.tool, &known.0.text) == (&item.kind, &item.tool, &item.text)
        };
        match items.iter_mut().find(same) {
            Some(known) => known.1 += 1,
            None => items.push((item, 1)),
        }
    }
    items
}

impl Item {
    pub fn line(&self, times: usize) -> String {
        let tool = if self.tool.is_empty() { String::new() } else { format!(", {}", self.tool) };
        let times = if times > 1 { format!(" ({times} times)") } else { String::new() };
        format!("[{}{tool}] {}{times}", self.kind, self.text)
    }
}

/// What the user copies
pub fn report(items: &[(Item, usize)]) -> String {
    let mut text = format!("Feedback about Heartwood from the AI that used it, on {}:\n", std::env::consts::OS);
    for (item, times) in items {
        let by = if item.by.is_empty() { "an AI app" } else { &item.by };
        text += &format!("\n- {} — {by}, Heartwood {}", item.line(*times), item.version);
    }
    text + "\n"
}

pub fn clear(tree: &Path) -> Result<(), String> {
    match fs::remove_file(file(tree)?) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Could not clear the feedback: {e}")),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project;

    #[test]
    fn nothing_private_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path().join("tree");
        crate::import::import(&tree, Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let project = project::open(&tree).unwrap();
        let text = "No tool for .xyz. Read [[Rose Oakley]] of Whitby, Oakleys, https://a.org/Rose?x=1 and C:\\Users\\Me\\Rose.xyz";
        give(&project, "claude-ai", "format", "open_document", text).unwrap();
        assert!(give(&project, "", "nice", "", "x").is_err() && give(&project, "", "wrong", "", " ").is_err());
        for _ in 0..2 {
            failed(&tree, Some(&project), "", "read_person", "There is nobody called \"Ona Marsh\". Use find_people.");
        }
        failed(&tree, None, "", "read_person", "Rose Oakley.md: x");
        let items = list(&tree);
        assert_eq!(items[0].0.text, "No tool for .xyz. Read … of …, Oakleys, https://a.org/… and …");
        assert_eq!((items[1].1, &*items[1].0.text), (2, "There is nobody called \"…\". Use find_people."));
        let report = report(&items);
        assert!(report.contains("- [format, open_document] No tool") && report.contains("(2 times)"), "{report}");
        assert!(!report.contains("Rose") && !report.contains("Marsh"), "{report}");
        clear(&tree).unwrap();
        clear(&tree).unwrap();
        assert_eq!(list(&tree), []);
    }
}
