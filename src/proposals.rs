//! Changes that the agent proposes. They wait outside the tree until the user accepts them, and can be undone
//! as long as nobody has edited the files since.

use crate::dates::today;
use crate::gedcom::clean;
use crate::project::{self, PEOPLE, SOURCES};
use crate::settings::local_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

/// What can be proposed about a person, and what it is called on the screen
pub const FACTS: [(&str, &str); 8] = [
    ("name", "Name"),
    ("married_name", "Married name"),
    ("sex", "Sex"),
    ("born", "Born"),
    ("birthplace", "Birth place"),
    ("died", "Died"),
    ("deathplace", "Death place"),
    ("deceased", "Deceased"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    Waiting,
    Accepted,
    Rejected,
    Undone,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proposal {
    #[serde(skip)]
    pub number: usize,
    pub state: State,
    /// The id of someone in the tree, or empty for someone new
    pub person: String,
    pub facts: Vec<Fact>,
    /// Ids of people to link
    pub parents: Vec<String>,
    pub partners: Vec<String>,
    pub children: Vec<String>,
    pub evidence: Vec<Evidence>,
    pub verify: bool,
    pub confidence: String,
    pub reason: String,
    /// The files that were changed, once accepted
    pub files: Vec<Changed>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub key: String,
    pub old: String,
    pub new: String,
}

/// What shows that a fact is right
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evidence {
    pub fact: String,
    /// The id of a source, or the title of a new one
    pub source: String,
    /// Where in the source: a page, a number, an entry
    pub place: String,
    pub quote: String,
    pub url: String,
}

/// A file before and after, for undoing
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    path: PathBuf,
    before: Option<String>,
    after: String,
}

pub fn label(key: &str) -> &str {
    FACTS.iter().find(|(fact, _)| *fact == key).map_or(key, |(_, label)| label)
}

/// Text from the agent that has to stay on one line and make no links
fn plain(text: &str) -> String {
    clean(&text.replace("[[", "[").replace("]]", "]"))
}

impl Evidence {
    /// "Born: [[Hull parish register]], p. 12: "..."", with the source's id
    fn line(&self, id: &str) -> String {
        let fact = Some(plain(label(&self.fact))).filter(|fact| !fact.is_empty());
        let place = Some(plain(&self.place)).filter(|place| !place.is_empty());
        let web = self.url.starts_with("https://") || self.url.starts_with("http://");
        let web = web && !self.url.contains(['<', '>', '\n', ' ']);
        [
            fact.map(|fact| format!("{fact}: ")).unwrap_or_default(),
            format!("[[{id}]]"),
            place.map(|place| format!(", {place}")).unwrap_or_default(),
            if web { format!(" ([page](<{}>))", self.url) } else { String::new() },
            Some(plain(&self.quote)).filter(|q| !q.is_empty()).map(|q| format!(": \"{q}\"")).unwrap_or_default(),
        ]
        .concat()
    }
}

fn dir_of(tree: &Path) -> Result<PathBuf, String> {
    Ok(local_dir(tree)?.join("proposals"))
}

fn text_of(proposal: &Proposal) -> String {
    serde_json::to_string_pretty(proposal).expect("a proposal is plain data")
}

/// The oldest first. A file that can't be read is not a proposal.
pub fn list(tree: &Path) -> Vec<Proposal> {
    let entries = dir_of(tree).ok().and_then(|dir| fs::read_dir(dir).ok());
    let read = |entry: fs::DirEntry| {
        let path = entry.path();
        let number = path.file_stem()?.to_str()?.parse().ok()?;
        let proposal: Proposal = serde_json::from_str(&fs::read_to_string(&path).ok()?).ok()?;
        Some(Proposal { number, ..proposal })
    };
    let mut proposals: Vec<Proposal> = entries.into_iter().flatten().flatten().filter_map(read).collect();
    proposals.sort_by_key(|proposal| proposal.number);
    proposals
}

/// Keeps a new proposal and returns its number
pub fn add(tree: &Path, proposal: &Proposal) -> Result<usize, String> {
    let dir = dir_of(tree)?;
    fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let mut number = list(tree).last().map_or(1, |last| last.number + 1);
    while dir.join(format!("{number}.json")).exists() {
        number += 1;
    }
    project::write(&dir.join(format!("{number}.json")), &text_of(proposal))?;
    Ok(number)
}

fn keep(tree: &Path, proposal: &Proposal) -> Result<(), String> {
    project::write(&dir_of(tree)?.join(format!("{}.json", proposal.number)), &text_of(proposal))
}

/// Remembers how files were before they are changed
struct Changes<'a> {
    tree: &'a Path,
    files: Vec<(PathBuf, Option<String>)>,
}

impl Changes<'_> {
    fn before(&mut self, path: &Path) -> Result<(), String> {
        if !self.files.iter().any(|(known, _)| known == path) {
            let text = fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
            self.files.push((path.to_path_buf(), Some(text)));
        }
        Ok(())
    }

    fn create(&mut self, folder: &str, name: &str) -> Result<String, String> {
        let id = project::create(self.tree, folder, name)?;
        self.files.push((project::file(self.tree, folder, &id)?, None));
        Ok(id)
    }

    fn link(&mut self, id: &str, key: &str, other: &str) -> Result<(), String> {
        self.before(&project::file(self.tree, PEOPLE, id)?)?;
        project::link(self.tree, id, key, other, true)
    }
}

/// Puts back what a file held, or takes away one that was not there
fn restore(path: &Path, before: &Option<String>) -> Result<(), String> {
    match before {
        Some(text) => project::write(path, text),
        None => fs::remove_file(path).map_err(|e| format!("Could not remove {}: {e}", path.display())),
    }
}

fn apply(proposal: &Proposal, changes: &mut Changes) -> Result<(), String> {
    let tree = changes.tree;
    let project = project::open(tree)?;
    let id = if proposal.person.is_empty() {
        let name = proposal.facts.iter().find(|fact| fact.key == "name").ok_or("A new person needs a name.")?;
        changes.create(PEOPLE, &name.new)?
    } else {
        proposal.person.clone()
    };
    let path = project::file(tree, PEOPLE, &id)?;
    if !proposal.person.is_empty() {
        changes.before(&path)?;
        for fact in &proposal.facts {
            if project::value(&path, &fact.key)? != fact.old {
                return Err(format!("\"{}\" was changed after this was proposed.", label(&fact.key)));
            }
        }
    }
    for parent in &proposal.parents {
        changes.link(&id, "parents", parent)?;
    }
    for partner in &proposal.partners {
        changes.link(&id, "partners", partner)?;
    }
    for child in &proposal.children {
        changes.link(child, "parents", &id)?;
    }

    let mut lines = Vec::new();
    let mut made: Vec<(String, String)> = Vec::new();
    for evidence in &proposal.evidence {
        let wanted = project::key(&evidence.source);
        let known = project.sources.iter().find(|s| project::key(&s.id) == wanted).map(|s| s.id.clone());
        let known = known.or_else(|| made.iter().find(|(title, _)| *title == wanted).map(|(_, id)| id.clone()));
        let source = match known {
            Some(id) => id,
            None => {
                let id = changes.create(SOURCES, &evidence.source)?;
                let url = Some(evidence.url.clone()).filter(|url| !url.is_empty());
                let file = project::file(tree, SOURCES, &id)?;
                project::save(&file, &vec![("title", Some(clean(&evidence.source))), ("url", url)], None)?;
                made.push((wanted, id.clone()));
                id
            }
        };
        lines.push(evidence.line(&source));
    }
    if !lines.is_empty() {
        project::add_evidence(&path, &lines)?;
    }
    // last, because a new parent takes the badge away
    let known = |key: &str| FACTS.iter().find(|(fact, _)| *fact == key).map(|(fact, _)| *fact);
    let facts = proposal.facts.iter().filter_map(|fact| Some((known(&fact.key)?, Some(fact.new.clone()))));
    let mut facts: project::Changes = facts.map(|(key, new)| (key, new.filter(|new| !new.is_empty()))).collect();
    if proposal.verify {
        facts.push(("verified", Some(today())));
    }
    project::save(&path, &facts, None)?;

    // what one can't see in a single file: a loop of ancestors, a third parent
    let after = project::open(tree)?;
    match after.problems.iter().find(|problem| !project.problems.contains(problem)) {
        Some(problem) => Err(format!("This would damage the tree. {problem}")),
        None => Ok(()),
    }
}

/// Writes a proposal into the tree: all of it or nothing
pub fn accept(tree: &Path, mut proposal: Proposal) -> Result<(), String> {
    let mut changes = Changes { tree, files: Vec::new() };
    let mut done = apply(&proposal, &mut changes);
    if done.is_ok() {
        for (path, before) in &changes.files {
            let after = fs::read_to_string(path).map_err(|e| e.to_string())?;
            proposal.files.push(Changed { path: path.clone(), before: before.clone(), after });
        }
        proposal.state = State::Accepted;
        done = keep(tree, &proposal); // without it there is no undo
    }
    if done.is_err() {
        for (path, before) in changes.files.iter().rev() {
            restore(path, before)?;
        }
    }
    done
}

pub fn reject(tree: &Path, proposal: Proposal) -> Result<(), String> {
    keep(tree, &Proposal { state: State::Rejected, ..proposal })
}

pub fn undo(tree: &Path, mut proposal: Proposal) -> Result<(), String> {
    let edited = proposal.files.iter().find(|file| fs::read_to_string(&file.path).ok().as_ref() != Some(&file.after));
    if let Some(file) = edited {
        let name = file.path.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!("{name} was edited since, so this can't be undone by itself."));
    }
    // a new person or source that others refer to by now has to stay
    let project = project::open(tree)?;
    for file in proposal.files.iter().rev() {
        restore(&file.path, &file.before)?;
    }
    let after = project::open(tree)?;
    if let Some(problem) = after.problems.iter().find(|problem| !project.problems.contains(problem)) {
        for file in &proposal.files {
            project::write(&file.path, &file.after)?;
        }
        return Err(format!("This can't be undone by itself. {problem}"));
    }
    proposal.files.clear();
    keep(tree, &Proposal { state: State::Undone, ..proposal })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import;

    fn fact(key: &str, old: &str, new: &str) -> Fact {
        Fact { key: key.into(), old: old.into(), new: new.into() }
    }

    /// All files of the tree with their text
    fn files(dir: &Path) -> Vec<(PathBuf, String)> {
        let folders = [PEOPLE, SOURCES].into_iter().filter_map(|folder| fs::read_dir(dir.join(folder)).ok());
        let paths = folders.flatten().map(|entry| entry.unwrap().path());
        let mut files: Vec<_> = paths.map(|path| (path.clone(), fs::read_to_string(path).unwrap())).collect();
        files.sort();
        files
    }

    fn imported() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        dir
    }

    fn propose(dir: &Path, proposal: Proposal) -> Proposal {
        let number = add(dir, &proposal).unwrap();
        list(dir).into_iter().find(|p| p.number == number).unwrap()
    }

    fn person(dir: &Path, id: &str) -> project::Person {
        project::open(dir).unwrap().people.into_iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn accept_and_undo() {
        let dir = imported();
        let dir = dir.path();
        let before = files(dir);
        let evidence = Evidence {
            fact: "born".into(),
            source: "Hull: register 1926".into(),
            place: "no. 34".into(),
            quote: "Edith, dau. of\n[[Vera Holt]]".into(),
            url: "https://example.org/34".into(),
        };
        let proposal = propose(
            dir,
            Proposal {
                person: "Edith Marsh".into(),
                facts: vec![fact("born", "1925", "3 MAY 1926"), fact("birthplace", "", "Hull")],
                evidence: vec![evidence.clone(), Evidence { fact: "birthplace".into(), ..evidence }],
                verify: true,
                ..Default::default()
            },
        );
        accept(dir, proposal).unwrap();
        let text = fs::read_to_string(dir.join("people/Edith Marsh.md")).unwrap();
        assert!(text.contains("born: 3 MAY 1926\n") && text.contains("birthplace: Hull\n"), "{text}");
        let line = "## Evidence\n\n- Born: [[Hull register 1926]], no. 34 ([page](<https://example.org/34>)): \
                    \"Edith, dau. of [Vera Holt]\"\n- Birth place: [[Hull register 1926]]";
        assert!(text.contains(line), "{text}");
        assert!(person(dir, "Edith Marsh").verified);
        assert_eq!(files(dir).len(), before.len() + 1, "one source for both facts");

        let accepted = list(dir).remove(0);
        assert_eq!(accepted.state, State::Accepted);
        // edited since: nothing is taken back
        let path = dir.join("people/Edith Marsh.md");
        fs::write(&path, format!("{text}More.\n")).unwrap();
        undo(dir, accepted.clone()).unwrap_err();
        fs::write(&path, &text).unwrap();
        undo(dir, accepted).unwrap();
        assert_eq!(files(dir), before);
        assert_eq!(list(dir)[0].state, State::Undone);
    }

    #[test]
    fn a_new_relative() {
        let dir = imported();
        let dir = dir.path();
        let before = files(dir);
        let mother = Proposal {
            facts: vec![fact("name", "", "Clara Finch"), fact("born", "", "ABT 1900")],
            children: vec!["Edith Marsh".into()],
            ..Default::default()
        };
        // Edith has two parents in the family, or gets her second one
        let full = person(dir, "Edith Marsh").parents.len() == 2;
        let done = accept(dir, propose(dir, mother));
        assert_eq!(done.is_err(), full);
        if full {
            assert_eq!(files(dir), before, "all or nothing");
        }
        // a child can't be the parent of an ancestor
        let edith = project::open(dir).unwrap();
        let child = edith.people.iter().find(|p| !p.parents.is_empty()).unwrap();
        let parent = &edith.people[child.parents[0]];
        let before = files(dir);
        let looped = Proposal { person: parent.id.clone(), parents: vec![child.id.clone()], ..Default::default() };
        accept(dir, propose(dir, looped)).unwrap_err();
        assert_eq!(files(dir), before);
        // changed since it was proposed
        let late =
            Proposal { person: "Edith Marsh".into(), facts: vec![fact("born", "1900", "1901")], ..Default::default() };
        accept(dir, propose(dir, late)).unwrap_err();
        assert_eq!(files(dir), before);
    }
}
