//! What an AI has done about one person, so that the next conversation, also with another AI, goes on from there. It is a
//! Markdown file in research/ for each person, which only gets more lines: where was searched and with what result,
//! questions for the user, and notes. The next step stands in the properties. Other files in research/ are free notes.

use crate::dates::today;
use crate::gedcom::clean;
use crate::project::{self, Document, Person, RESEARCH};
use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const SEARCHED: &str = "## Searched";
const QUESTIONS: &str = "## Questions";
const NOTES: &str = "## Notes";
/// Between the parts of a line
const DOT: &str = " · ";
/// How the names of these files end. A file with the name of the person would make [[links]] to them unclear.
const ENDING: &str = " - research";

/// What a search can end with: a word for the AI, and the words in the file
pub const RESULTS: [(&str, &str); 4] =
    [("found", "found"), ("nothing", "nothing found"), ("unsure", "unsure"), ("closed", "could not be opened")];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    pub id: String,
    /// Whom it is about, as the file says it. Empty for what concerns the whole tree.
    pub about: String,
    /// The place in `Project::people`
    pub person: Option<usize>,
    /// The day of the last entry, and which program made it
    pub updated: String,
    pub by: String,
    /// What to do next
    pub next: String,
    /// The user has answered since the last entry
    pub answered: bool,
    pub searched: Vec<Search>,
    pub questions: Vec<Question>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Search {
    pub date: String,
    /// The register, index or site
    pub place: String,
    pub url: String,
    /// Which names, years or pages
    pub what: String,
    /// In the words of the file
    pub result: String,
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub text: String,
    /// None as long as it is open
    pub answer: Option<String>,
}

/// What an AI adds at once
#[derive(Debug, Default)]
pub struct Entry {
    pub searched: Vec<Search>,
    pub questions: Vec<String>,
    /// Questions that were settled in the conversation, with the answers
    pub answers: Vec<(String, String)>,
    pub note: String,
    pub next: String,
    pub by: String,
}

impl Log {
    pub fn open_questions(&self) -> impl Iterator<Item = &Question> {
        self.questions.iter().filter(|question| question.answer.is_none())
    }
}

static WEB_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[(.*)\]\(<?([^<>\s]+?)>?\)$").unwrap());

impl Search {
    fn read(line: &str) -> Self {
        let mut parts = line.split(DOT).map(|part| part.trim().to_string());
        let mut next = || parts.next().unwrap_or_default();
        let (date, place, what, result) = (next(), next(), next(), next());
        if place.is_empty() {
            return Search { place: date, ..Default::default() }; // written by hand in another way
        }
        let link = WEB_LINK.captures(&place).map(|link| (link[1].to_string(), link[2].to_string()));
        let (place, url) = link.unwrap_or((place, String::new()));
        Search { date, place, url, what, result, note: parts.collect::<Vec<_>>().join(DOT) }
    }

    fn write(&self) -> String {
        let web = self.url.starts_with("https://") || self.url.starts_with("http://");
        let place = part(&self.place).replace(['[', ']'], "");
        let place = match web && !self.url.contains(['<', '>', ' ', '\n', '\r', '\t']) {
            true => format!("[{place}](<{}>)", self.url),
            false => place,
        };
        let what = Some(part(&self.what)).filter(|what| !what.is_empty()).unwrap_or("everything".into());
        let note = Some(part(&self.note)).filter(|note| !note.is_empty());
        [today(), place, what, self.result.clone()].into_iter().chain(note).collect::<Vec<_>>().join(DOT)
    }
}

/// Text from outside that stays on its line and in its part of it
fn part(text: &str) -> String {
    clean(text).replace(DOT, ", ")
}

fn parse(document: Document, people: &[Person]) -> Log {
    let text = |key: &str| document.property(key).unwrap_or_default().to_string();
    let about = project::link_target(&text("person")).to_string();
    let person = people.iter().position(|p| !about.is_empty() && project::key(&p.id) == project::key(&about));
    let mut log = Log {
        person,
        about,
        updated: text("updated"),
        by: text("by"),
        next: text("next"),
        answered: !text("answered").is_empty(),
        id: document.id.clone(),
        ..Default::default()
    };
    let mut heading = "";
    for line in document.body.lines() {
        if line.starts_with("# ") || line.starts_with("## ") {
            heading = line.trim_end();
        }
        let Some(item) = line.strip_prefix("- ").map(str::trim).filter(|item| !item.is_empty()) else { continue };
        match heading {
            SEARCHED => log.searched.push(Search::read(item)),
            QUESTIONS => {
                let open = item.strip_prefix("[ ]");
                let done = ["[x]", "[X]"].iter().find_map(|mark| item.strip_prefix(mark));
                let (text, answer) = done.map_or((item, None), |done| {
                    let (text, answer) = done.split_once(DOT).unwrap_or((done, "done"));
                    (text, Some(answer.trim().to_string()))
                });
                log.questions.push(Question { text: open.unwrap_or(text).trim().to_string(), answer });
            }
            NOTES => log.notes.push(item.to_string()),
            _ => {}
        }
    }
    log
}

pub fn is_log(path: &Path) -> bool {
    path.file_stem().is_some_and(|name| name.to_string_lossy().ends_with(ENDING))
}

pub fn read(tree: &Path, people: &[Person], problems: &mut Vec<String>) -> Vec<Log> {
    let mut logs = Vec::new();
    for path in project::markdown_files(&tree.join(RESEARCH)).iter().filter(|path| is_log(path)) {
        match project::document(path) {
            Ok(document) => logs.push(parse(document, people)),
            Err(e) => problems.push(e),
        }
    }
    logs
}

/// The files in research/ that are not logs
pub fn notes(tree: &Path) -> Vec<PathBuf> {
    let mut files = project::markdown_files(&tree.join(RESEARCH));
    files.retain(|path| !is_log(path));
    files
}

fn file(tree: &Path, id: &str) -> Result<PathBuf, String> {
    project::file(tree, RESEARCH, id)
}

/// The file about someone, or about the whole tree without a name. It is made if it is not there.
fn file_about(tree: &Path, logs: &[Log], person: &str) -> Result<PathBuf, String> {
    if let Some(log) = logs.iter().find(|log| project::key(&log.about) == project::key(person)) {
        return file(tree, &log.id);
    }
    let name = project::file_name(if person.is_empty() { "The whole tree" } else { person });
    let dir = tree.join(RESEARCH);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let names = project::numbered(&name).map(|name| dir.join(format!("{name}{ENDING}.md")));
    let path = names.into_iter().find(|path| !path.exists()).expect("there is always one more number");
    let link = if person.is_empty() { String::new() } else { format!("person: \"[[{person}]]\"\n") };
    project::write(&path, format!("---\n{link}---\n"))?;
    Ok(path)
}

fn settle(path: &Path, question: &str, answer: &str) -> Result<(), String> {
    let answer = Some(part(answer)).filter(|answer| !answer.is_empty()).unwrap_or("done".into());
    project::replace_line(path, &format!("- [ ] {question}"), &format!("- [x] {question}{DOT}{answer}"))
}

/// Writes down what an AI has done about someone, or about the whole tree
pub fn add(tree: &Path, logs: &[Log], person: &str, entry: &Entry) -> Result<(), String> {
    let log = logs.iter().find(|log| project::key(&log.about) == project::key(person));
    let open: Vec<&str> = log.iter().flat_map(|log| log.open_questions()).map(|q| q.text.as_str()).collect();
    if let Some((question, _)) = entry.answers.iter().find(|(question, _)| !open.contains(&question.as_str())) {
        return Err(format!("There is no open question \"{question}\". Give its exact words."));
    }
    let path = file_about(tree, logs, person)?;
    for (question, answer) in &entry.answers {
        settle(&path, question, answer)?;
    }
    let searched: Vec<String> = entry.searched.iter().map(Search::write).collect();
    let questions = entry.questions.iter().map(|question| part(question));
    let questions = questions.filter(|question| !question.is_empty() && !open.contains(&question.as_str()));
    let mut questions: Vec<String> = questions.map(|question| format!("[ ] {question}")).collect();
    questions.dedup();
    let note = Some(clean(&entry.note)).filter(|note| !note.is_empty());
    let notes: Vec<String> = note.map(|note| format!("{}{DOT}{note}", today())).into_iter().collect();
    for (heading, lines) in [(SEARCHED, searched), (QUESTIONS, questions), (NOTES, notes)] {
        if !lines.is_empty() {
            project::add_lines(&path, heading, &lines)?;
        }
    }
    let text = |text: &str| Some(clean(text)).filter(|text| !text.is_empty());
    let properties =
        vec![("updated", Some(today())), ("by", text(&entry.by)), ("next", text(&entry.next)), ("answered", None)];
    project::save(&path, &properties, None)
}

/// The user's answer to a question
pub fn answer(tree: &Path, log: &str, question: &str, answer: &str) -> Result<(), String> {
    let path = file(tree, log)?;
    settle(&path, question, answer)?;
    project::save(&path, &vec![("answered", Some(today()))], None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn grows_line_by_line() {
        let dir = tempfile::tempdir().unwrap();
        let tree = dir.path();
        let people = [Person { id: "Ann".into(), ..Default::default() }];
        let logs = || {
            let mut problems = Vec::new();
            let logs = read(tree, &people, &mut problems);
            assert_eq!(problems, Vec::<String>::new());
            logs
        };
        let search = Search {
            place: "Hull [parish] · register".into(),
            url: "https://example.org/a(1)".into(),
            what: "births\n1888–1892".into(),
            result: "nothing found".into(),
            note: "Pages 3 · 4 are missing".into(),
            ..Default::default()
        };
        let entry = Entry {
            searched: vec![search],
            questions: vec!["Is there a grave?".into(), "Who is Bob: a brother?".into()],
            note: "Another Ann was a baker.".into(),
            next: "Look at 1893: the priest was late".into(),
            by: "some-ai".into(),
            ..Default::default()
        };
        add(tree, &logs(), "Ann", &entry).unwrap();
        let log = logs().remove(0);
        assert_eq!((log.person, log.by.as_str(), log.updated.as_str()), (Some(0), "some-ai", &*today()));
        assert_eq!(log.next, "Look at 1893: the priest was late");
        let searched = &log.searched[0];
        assert_eq!((&*searched.place, &*searched.url), ("Hull parish, register", "https://example.org/a(1)"));
        assert_eq!((&*searched.what, &*searched.result), ("births 1888–1892", "nothing found"));
        assert_eq!(searched.note, "Pages 3, 4 are missing");
        assert_eq!(log.open_questions().count(), 2);

        // a line of the user's own stays, and so does everything else
        let path = file(tree, &log.id).unwrap();
        let text = fs::read_to_string(&path).unwrap().replace("## Questions\n", "## Questions\n\nMine.\n");
        fs::write(&path, &text).unwrap();
        answer(tree, &log.id, "Is there a grave?", "Yes, in\nHull").unwrap();
        assert!(answer(tree, &log.id, "Is there a grave?", "No").is_err(), "answered already");
        let log = logs().remove(0);
        assert!(log.answered && log.questions[0].answer.as_deref() == Some("Yes, in Hull"));
        assert!(fs::read_to_string(&path).unwrap().contains("Mine.\n"));

        let wrong = Entry { answers: vec![("Who?".into(), "Bob".into())], ..Default::default() };
        assert!(add(tree, &logs(), "ann", &wrong).is_err());
        let last = Entry {
            questions: vec!["Is there a grave?".into(), "Is there a grave?".into()],
            answers: vec![("Who is Bob: a brother?".into(), "A cousin".into())],
            ..Default::default()
        };
        add(tree, &logs(), "ann", &last).unwrap();
        assert_eq!(logs().len(), 1);
        let log = logs().remove(0);
        assert_eq!(log.questions.len(), 3, "asked again, but once");
        assert!(!log.answered && log.next.is_empty() && log.notes.len() == 1 && log.searched.len() == 1);

        add(tree, &logs(), "", &entry).unwrap();
        fs::write(tree.join("research/2026 Hull.md"), "Free").unwrap();
        assert_eq!((logs().len(), notes(tree).len()), (2, 1));
    }
}
