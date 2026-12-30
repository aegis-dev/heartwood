//! Changes that the agent proposes. They wait outside the tree until the user accepts them, and can be undone
//! as long as nobody has edited the files since.

use crate::dates::today;
use crate::gedcom::clean;
use crate::project::{self, EVIDENCE, LIFE, PEOPLE, RESOURCES, SOURCES};
use crate::settings::local_dir;
use crate::{import, web};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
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

impl State {
    /// For the AI
    pub fn told(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Accepted => "accepted",
            State::Rejected => "rejected by the user",
            State::Undone => "accepted, then undone by the user",
        }
    }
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
    /// Ids of people to link, or "#5" for the new person of proposal 5: no file can have that name
    pub parents: Vec<String>,
    pub partners: Vec<String>,
    pub children: Vec<String>,
    pub evidence: Vec<Evidence>,
    /// What else is known about the life of the person: work, homes, estate, photos
    pub findings: Vec<Evidence>,
    pub verify: bool,
    pub confidence: String,
    pub reason: String,
    /// Instead of all that, a new place to search
    pub resource: Option<NewResource>,
    /// The files that were changed, once accepted
    pub files: Vec<Changed>,
    /// Pictures and documents that were copied into the tree
    pub copied: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NewResource {
    pub title: String,
    pub url: String,
    pub covers: String,
    pub login: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub key: String,
    pub old: String,
    pub new: String,
}

impl Proposal {
    /// Who loses the verified badge if this is accepted
    pub fn unverifies<'a>(&self, people: &'a [project::Person]) -> impl Iterator<Item = &'a project::Person> {
        let checked = |fact: &Fact| project::CHECKED.contains(&fact.key.as_str());
        let own = !self.verify && (self.facts.iter().any(checked) || !self.parents.is_empty());
        people.iter().filter(move |p| p.verified && (own && p.id == self.person || self.children.contains(&p.id)))
    }
}

/// What shows that a fact is right, or a finding with where it is from
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evidence {
    /// A property, or the kind of a finding
    #[serde(alias = "kind")]
    pub fact: String,
    /// What was found
    pub text: String,
    /// Is the picture itself worth seeing in the person's file?
    pub photo: bool,
    /// The id of a source, or the title of a new one
    pub source: String,
    /// Where in the source: a page, a number, an entry
    pub place: String,
    pub quote: String,
    pub url: String,
    /// The name of a document that the user attached
    pub file: String,
    /// The page of a book, from 1
    pub part: usize,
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

/// Enough to tell what a file is
fn start_of(path: &Path) -> Vec<u8> {
    let mut start = Vec::new();
    fs::File::open(path).and_then(|file| file.take(16).read_to_end(&mut start)).ok();
    start
}

impl Evidence {
    /// Where the picture or document that shows it was kept, with the ending of its name
    fn kept(&self, tree: &Path) -> Option<(PathBuf, String)> {
        if !self.file.is_empty() {
            let path = web::documents_dir(tree).ok()?.join(project::file_name(&self.file));
            let ending = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            return path.is_file().then_some((path, ending));
        }
        let page = web::kept(tree, &self.url)?;
        let ending = match page.kind.as_str() {
            "image/jpeg" => ".jpg",
            "image/png" => ".png",
            "image/webp" => ".webp",
            _ if web::is_book(&start_of(&page.body)) => "",
            _ => return None,
        };
        Some((page.body, ending.into()))
    }

    /// Is it on a page of a book, and nobody knows on which?
    pub fn lacks_page(&self, tree: &Path) -> bool {
        self.part == 0 && self.kept(tree).is_some_and(|(path, _)| web::is_book(&start_of(&path)))
    }

    /// What is worth keeping in the tree, with the ending of its name. Of a book, only the page.
    fn scan(&self, tree: &Path) -> Result<Option<(Vec<u8>, String)>, String> {
        let Some((path, ending)) = self.kept(tree) else { return Ok(None) };
        let bytes = fs::read(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        if !web::is_book(&bytes) {
            return Ok(Some((bytes, ending)));
        }
        if self.part == 0 {
            return Ok(None);
        }
        Ok(web::page_of(&bytes, self.part).ok().map(|page| (page, ".jpg".into())))
    }

    /// "Born: [[Hull parish register]], p. 12: "..."", with the source's id and a scan in the project. A finding looks
    /// as an import writes the events of a life: "**Occupation:** Clockmaker. [[Hull ...".
    fn line(&self, id: &str, scan: Option<&String>) -> String {
        let fact = Some(plain(label(&self.fact))).filter(|fact| !fact.is_empty());
        let place = Some(plain(&self.place)).filter(|place| !place.is_empty());
        let web = self.url.starts_with("https://") || self.url.starts_with("http://");
        let photo = self.photo && scan.is_some_and(|path| !path.ends_with(".pdf"));
        let web = web && !self.url.contains(['<', '>', '\n', ' ']);
        [
            match fact {
                Some(kind) if !self.text.is_empty() => {
                    format!("**{kind}:** {}. ", plain(&self.text).trim_end_matches('.'))
                }
                Some(fact) => format!("{fact}: "),
                None => String::new(),
            },
            format!("[[{id}]]"),
            place.map(|place| format!(", {place}")).unwrap_or_default(),
            if web { format!(" ([page](<{}>))", self.url) } else { String::new() },
            scan.filter(|_| !photo).map(|path| format!(", [[{path}|scan]]")).unwrap_or_default(),
            Some(plain(&self.quote)).filter(|q| !q.is_empty()).map(|q| format!(": \"{q}\"")).unwrap_or_default(),
            scan.filter(|_| photo).map(|path| format!("\n\n  ![[{path}]]")).unwrap_or_default(),
        ]
        .concat()
    }
}

fn dir_of(tree: &Path) -> Result<PathBuf, String> {
    Ok(local_dir(tree)?.join("proposals"))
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
    keep(tree, &Proposal { number, ..proposal.clone() })?;
    Ok(number)
}

fn keep(tree: &Path, proposal: &Proposal) -> Result<(), String> {
    let text = serde_json::to_string_pretty(proposal).expect("a proposal is plain data");
    project::write(&dir_of(tree)?.join(format!("{}.json", proposal.number)), &text)
}

/// Remembers how files were before they are changed
struct Changes<'a> {
    tree: &'a Path,
    files: Vec<(PathBuf, Option<String>)>,
    copied: Vec<PathBuf>,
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

/// The id of someone to link, who may have been new in a proposal. Nobody, if the user did not want that person.
pub fn newcomer(proposals: &[Proposal], id: &str) -> Result<Option<String>, String> {
    let Some(number) = id.strip_prefix('#') else { return Ok(Some(id.into())) };
    let Some(proposal) = proposals.iter().find(|p| p.number.to_string() == number) else { return Ok(None) };
    match proposal.state {
        State::Waiting => Err(format!("Decide about {} first.", proposal.new_name())),
        // the file of the new person was made first
        State::Accepted => {
            let file = proposal.files.first().and_then(|file| file.path.file_stem());
            Ok(file.map(|id| id.to_string_lossy().into_owned()))
        }
        State::Rejected | State::Undone => Ok(None),
    }
}

impl Proposal {
    /// How someone new is called
    pub fn new_name(&self) -> &str {
        self.facts.iter().find(|fact| fact.key == "name").map_or("", |fact| &fact.new)
    }
}

fn apply(proposal: &Proposal, changes: &mut Changes) -> Result<(), String> {
    let tree = changes.tree;
    if let Some(resource) = &proposal.resource {
        let id = changes.create(RESOURCES, &resource.title)?;
        let texts = vec![
            ("title", Some(clean(&resource.title))),
            ("url", Some(clean(&resource.url))),
            ("covers", Some(clean(&resource.covers)).filter(|covers| !covers.is_empty())),
            ("login", resource.login.then(|| "true".into())),
        ];
        return project::save(&project::file(tree, RESOURCES, &id)?, &texts, Some(&proposal.reason));
    }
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
    let proposals = list(tree);
    for parent in &proposal.parents {
        newcomer(&proposals, parent)?.map_or(Ok(()), |parent| changes.link(&id, "parents", &parent))?;
    }
    for partner in &proposal.partners {
        newcomer(&proposals, partner)?.map_or(Ok(()), |partner| changes.link(&id, "partners", &partner))?;
    }
    for child in &proposal.children {
        newcomer(&proposals, child)?.map_or(Ok(()), |child| changes.link(&child, "parents", &id))?;
    }

    let (mut lines, mut life) = (Vec::new(), Vec::new());
    let mut made: Vec<(String, String)> = Vec::new();
    let mut scans: Vec<((Option<PathBuf>, usize), String)> = Vec::new();
    let proofs = proposal.evidence.iter().map(|evidence| (evidence, false));
    for (evidence, finding) in proofs.chain(proposal.findings.iter().map(|finding| (finding, true))) {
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
        // a copy in the tree, because a website can go away and the pages that were fetched can be cleared
        let mut scan = None;
        let from = (evidence.kept(tree).map(|(path, _)| path), evidence.part);
        let known = scans.iter().find(|(known, _)| *known == from).map(|(_, copy)| copy.clone());
        let new = if known.is_none() { evidence.scan(tree)? } else { None };
        if known.is_some() || new.is_some() {
            let copy = match (known, new) {
                (Some(copy), _) => copy,
                (None, new) => {
                    let (bytes, ending) = new.unwrap_or_default();
                    let name = import::add_file_as(&tree.join("media"), &source, &ending, &bytes[..])?;
                    changes.copied.push(tree.join("media").join(&name));
                    format!("media/{name}")
                }
            };
            if made.iter().any(|(_, id)| *id == source) {
                let file = project::file(tree, SOURCES, &source)?;
                if project::value(&file, "file")?.is_empty() {
                    project::save(&file, &vec![("file", Some(copy.clone()))], None)?;
                }
            }
            scans.push((from, copy.clone()));
            scan = Some(copy);
        }
        if finding { &mut life } else { &mut lines }.push(evidence.line(&source, scan.as_ref()));
    }
    for (heading, lines) in [(LIFE, life), (EVIDENCE, lines)] {
        if !lines.is_empty() {
            project::add_lines(&path, heading, &lines)?;
        }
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
    let mut changes = Changes { tree, files: Vec::new(), copied: Vec::new() };
    let mut done = apply(&proposal, &mut changes);
    if done.is_ok() {
        for (path, before) in &changes.files {
            let after = fs::read_to_string(path).map_err(|e| e.to_string())?;
            proposal.files.push(Changed { path: path.clone(), before: before.clone(), after });
        }
        proposal.copied = changes.copied.clone();
        proposal.state = State::Accepted;
        done = keep(tree, &proposal); // without it there is no undo
    }
    if done.is_err() {
        for (path, before) in changes.files.iter().rev() {
            restore(path, before)?;
        }
        changes.copied.iter().for_each(|path| drop(fs::remove_file(path)));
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
    proposal.copied.iter().for_each(|path| drop(fs::remove_file(path)));
    proposal.copied.clear();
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
            file: "scan.jpg".into(),
            ..Default::default()
        };
        let finding = |kind: &str, text: &str, photo| Evidence {
            text: text.into(),
            photo,
            quote: String::new(),
            url: String::new(),
            fact: kind.into(),
            ..evidence.clone()
        };
        let documents = web::documents_dir(dir).unwrap();
        fs::create_dir_all(&documents).unwrap();
        fs::write(documents.join("scan.jpg"), "x").unwrap();
        let proposal = propose(
            dir,
            Proposal {
                person: "Edith Marsh".into(),
                facts: vec![fact("born", "1925", "3 MAY 1926"), fact("birthplace", "", "Hull")],
                findings: vec![finding("Occupation", "Weaver.", false), finding("Photo", "At the loom", true)],
                evidence: vec![evidence.clone(), Evidence { fact: "birthplace".into(), ..evidence.clone() }],
                verify: true,
                ..Default::default()
            },
        );
        accept(dir, proposal).unwrap();
        let text = fs::read_to_string(dir.join("people/Edith Marsh.md")).unwrap();
        assert!(text.contains("born: 3 MAY 1926\n") && text.contains("birthplace: Hull\n"), "{text}");
        let line = "## Evidence\n\n- Born: [[Hull register 1926]], no. 34 ([page](<https://example.org/34>)), [[media/Hull register 1926.jpg|scan]]: \
                    \"Edith, dau. of [Vera Holt]\"\n- Birth place: [[Hull register 1926]]";
        assert!(text.contains(line), "{text}");
        let life = "- **Occupation:** Weaver. [[Hull register 1926]], no. 34, [[media/Hull register 1926.jpg|scan]]\n\
                    - **Photo:** At the loom. [[Hull register 1926]], no. 34\n\n  ![[media/Hull register 1926.jpg]]\n";
        let (events, proof) = (text.find("## Life events\n").unwrap(), text.find("## Evidence\n").unwrap());
        assert!(text[events..proof].contains(life), "{text}");
        assert!(person(dir, "Edith Marsh").verified);
        assert_eq!(files(dir).len(), before.len() + 1, "one source for both facts");
        assert_eq!(fs::read_dir(dir.join("media")).unwrap().count(), 1, "one copy for both");
        let source = fs::read_to_string(dir.join("sources/Hull register 1926.md")).unwrap();
        assert!(source.contains("file: media/Hull register 1926.jpg\n"), "{source}");

        let accepted = list(dir).remove(0);
        assert_eq!(accepted.state, State::Accepted);
        // edited since: nothing is taken back
        let path = dir.join("people/Edith Marsh.md");
        fs::write(&path, format!("{text}More.\n")).unwrap();
        undo(dir, accepted.clone()).unwrap_err();
        fs::write(&path, &text).unwrap();
        undo(dir, accepted).unwrap();
        assert_eq!(files(dir), before);
        assert_eq!(fs::read_dir(dir.join("media")).unwrap().count(), 0);
        assert_eq!(list(dir)[0].state, State::Undone);
    }

    #[test]
    fn a_new_resource() {
        let dir = imported();
        let dir = dir.path();
        let resource = NewResource {
            title: "Graves: Hull".into(),
            url: "https://example.org/".into(),
            covers: "graves".into(),
            login: true,
        };
        let proposal = Proposal { resource: Some(resource), reason: "Photos by name.".into(), ..Default::default() };
        accept(dir, propose(dir, proposal)).unwrap();
        let made = project::open(dir).unwrap().resources.remove(0);
        assert_eq!((made.id.as_str(), made.title.as_str(), made.login), ("Graves Hull", "Graves: Hull", true));
        assert_eq!(project::note(&dir.join("resources/Graves Hull.md")).unwrap(), "Photos by name.");
        undo(dir, list(dir).remove(0)).unwrap();
        assert!(project::open(dir).unwrap().resources.is_empty());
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
        // two new parents of someone, who are linked to each other
        let new = |name: &str, partners: &[&str]| Proposal {
            facts: vec![fact("name", "", name)],
            children: vec!["Walter Marsh".into()],
            partners: partners.iter().map(|id| id.to_string()).collect(),
            ..Default::default()
        };
        let father = propose(dir, new("Amos Marsh", &[]));
        let mother = propose(dir, new("Ada Finch", &[&format!("#{}", father.number)]));
        let before = files(dir);
        assert!(accept(dir, mother.clone()).unwrap_err().contains("Amos Marsh first"));
        assert_eq!(files(dir), before);
        accept(dir, father).unwrap();
        accept(dir, mother).unwrap();
        let tree = project::open(dir).unwrap();
        let ada = tree.people.iter().find(|p| p.id == "Ada Finch").unwrap();
        assert_eq!(tree.people[ada.partners[0]].id, "Amos Marsh");
        // without the one whom the user did not want
        let father = propose(dir, new("Abel Marsh", &[]));
        let alone = Proposal { children: vec![], ..new("Alma Finch", &[&format!("#{}", father.number)]) };
        let alone = propose(dir, alone);
        reject(dir, father).unwrap();
        accept(dir, alone).unwrap();
        assert!(person(dir, "Alma Finch").partners.is_empty());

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
