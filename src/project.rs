//! A project is a folder with one Markdown file per person in people/, per source in sources/ and per place to
//! search in resources/.
//! The front matter holds what the app needs, the text below is free. An id is a file name without
//! ".md", and that is what [[links]] refer to.

use crate::log::{self, Log};
use crate::search::Word;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use yaml_rust2::parser::{Event, EventReceiver, Parser};
use yaml_rust2::{Yaml, YamlLoader};

pub const PEOPLE: &str = "people";
pub const SOURCES: &str = "sources";
pub const RESOURCES: &str = "resources";
/// What an AI looked for, and notes about it
pub const RESEARCH: &str = "research";
pub const ABOUT: &str = "About.md";
const TRASH: &str = ".trash";
pub const IMAGE_TYPES: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];

#[derive(Debug, PartialEq)]
pub struct Project {
    /// The folder's name
    pub name: String,
    pub path: PathBuf,
    pub people: Vec<Person>,
    pub sources: Vec<Source>,
    pub resources: Vec<Resource>,
    pub logs: Vec<Log>,
    /// Files that need attention, for people to read
    pub problems: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Person {
    pub id: String,
    /// Empty if unknown
    pub name: String,
    pub married_name: Option<String>,
    pub sex: Option<String>,
    pub born: Option<String>,
    pub birthplace: Option<String>,
    pub died: Option<String>,
    pub deathplace: Option<String>,
    pub deceased: bool,
    /// Checked by someone, with evidence in the file
    pub verified: bool,
    /// Which of `PROVEN` have evidence with a source in the file
    pub proven: [bool; 3],
    /// Is the birthplace in the evidence for the birth?
    pub birthplace_proven: bool,
    pub photo: Option<String>,
    /// Places in `Project::people`
    pub parents: Vec<usize>,
    pub partners: Vec<usize>,
}

/// Where something is known from: a parish register, a book, a letter, a website
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Source {
    pub id: String,
    pub title: String,
    pub author: Option<String>,
    pub published: Option<String>,
    /// The archive or library that keeps it
    pub repository: Option<String>,
    pub url: Option<String>,
    /// A scan or document in the project
    pub file: Option<String>,
    /// Places in `Project::people` of those whose files link to it
    pub cited_by: Vec<usize>,
}

/// Where to search for what is not known yet: an index of marriages, a website with registers, photos of graves
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Resource {
    pub id: String,
    pub title: String,
    pub url: Option<String>,
    /// "births, marriages"
    pub covers: Option<String>,
    /// Only the user can go there
    pub login: bool,
}

/// For comparing file names: Windows and macOS ignore case, and macOS may store accents separately
pub fn key(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

/// For looking up names, which are written in many ways: "zukas" finds "Žukas"
pub fn fold(text: &str) -> String {
    text.nfkd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase()
}

/// Has a name, or another one, every word that was typed?
pub fn found(typed: &str, name: &str, other: &Option<String>) -> bool {
    let text = fold(&format!("{name} {}", other.as_deref().unwrap_or_default()));
    fold(typed).split_whitespace().all(|word| text.contains(word))
}

/// "jpg" for "Face.JPG"
pub fn ending(path: &Path) -> String {
    path.extension().map(|ending| ending.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn is_picture(path: &Path) -> bool {
    IMAGE_TYPES.contains(&&*ending(path))
}

/// A file with all of its properties as text, also those that the app does not know
pub struct Document {
    pub id: String,
    pub properties: Vec<(String, String)>,
    pub body: String,
}

impl Document {
    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties.iter().find(|(known, _)| known == key).map(|(_, value)| value.as_str())
    }
}

/// Every file of a folder, in the order of `Project::people`. An error if one of them can't be read.
pub fn documents(dir: &Path, folder: &str) -> Result<Vec<Document>, String> {
    markdown_files(&dir.join(folder)).iter().map(|path| document(path)).collect()
}

pub fn document(path: &Path) -> Result<Document, String> {
    fn text(value: &Yaml) -> String {
        match value {
            Yaml::Array(items) => items.iter().map(text).collect::<Vec<_>>().join(", "),
            Yaml::Hash(items) => {
                items.iter().map(|(k, v)| format!("{}: {}", text(k), text(v))).collect::<Vec<_>>().join(", ")
            }
            _ => text_of(value).unwrap_or_default(),
        }
    }
    let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let file = normalise(&fs::read_to_string(path).map_err(|e| format!("{id}.md: {e}"))?);
    let yaml = properties(&file).map_err(|e| format!("{id}.md: {e}"))?;
    let properties = yaml.into_hash().unwrap_or_default().iter().map(|(k, v)| (text(k), text(v))).collect();
    Ok(Document { id, properties, body: split(&file).1.to_string() })
}

pub fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = entries
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")))
        .collect();
    files.sort();
    files
}

pub fn has_people(dir: &Path) -> bool {
    !markdown_files(&dir.join(PEOPLE)).is_empty()
}

pub fn open(dir: &Path) -> Result<Project, String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let mut problems = Vec::new();
    // each file's id, properties and text
    let mut load_all = |folder: &str, texts: &[&str]| -> Vec<(String, Yaml, String)> {
        if let Err(e) = fs::read_dir(dir.join(folder))
            && e.kind() != ErrorKind::NotFound
        {
            problems.push(format!("The folder \"{folder}\" can't be read: {e}"));
        }
        let load_one = |path: PathBuf| {
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            let file = fs::read_to_string(&path).map_err(|e| e.to_string());
            let file = file.map(|text| normalise(&text)).and_then(|text| Ok((properties(&text)?, text)));
            let (yaml, text) = file.unwrap_or_else(|e| {
                problems.push(format!("{id}.md: {e}"));
                (Yaml::Hash(Default::default()), String::new())
            });
            for key in texts.iter().filter(|key| matches!(yaml[**key], Yaml::Array(_) | Yaml::Hash(_))) {
                problems.push(format!("{id}.md: \"{key}\" is not a plain text, put it in quotes"));
            }
            (id, yaml, text)
        };
        markdown_files(&dir.join(folder)).into_iter().map(load_one).collect()
    };
    let (person_files, source_files) = (load_all(PEOPLE, &PERSON_TEXTS), load_all(SOURCES, &SOURCE_TEXTS));
    let resource_files = load_all(RESOURCES, &RESOURCE_TEXTS);
    let mut resources: Vec<Resource> = resource_files.iter().map(|(id, yaml, _)| resource(id, yaml)).collect();
    let mut people: Vec<Person> = person_files.iter().map(|(id, yaml, _)| person(id, yaml)).collect();
    let mut sources: Vec<Source> = source_files.iter().map(|(id, yaml, _)| source(id, yaml)).collect();

    let mut names = HashSet::new();
    for (id, _, _) in
        person_files.iter().chain(&source_files).chain(&resource_files).filter(|(id, _, _)| !names.insert(key(id)))
    {
        problems.push(format!("{id}.md: another file has the same name, so links to it are not clear"));
    }

    let places: HashMap<String, usize> = people.iter().enumerate().map(|(i, p)| (key(&p.id), i)).collect();
    for (i, (person, (_, yaml, _))) in people.iter_mut().zip(&person_files).enumerate() {
        let mut find = |property: &str| -> Vec<usize> {
            let mut found = Vec::new();
            if let Yaml::Hash(_) = yaml[property] {
                problems.push(format!("{}.md: \"{property}\" is not a list of links", person.id));
            }
            for link in links(&yaml[property]) {
                match places.get(&key(&link)) {
                    None => problems.push(format!("{}.md: no file for \"{link}\"", person.id)),
                    Some(p) if *p == i => problems.push(format!("{}.md: \"{property}\" links to itself", person.id)),
                    Some(p) if found.contains(p) => {}
                    Some(p) => found.push(*p),
                }
            }
            found
        };
        (person.parents, person.partners) = (find("parents"), find("partners"));
        if person.parents.len() > 2 {
            problems.push(format!("{}.md: only the first two parents are shown", person.id));
            person.parents.truncate(2);
        }
    }
    let loops = loops(&people);
    if !loops.is_empty() {
        let names: Vec<&str> = loops.iter().map(|p| people[*p].id.as_str()).collect();
        problems.push(format!("Their own ancestors, by a mistake in \"parents\": {}", names.join(", ")));
    }
    let places: HashMap<String, usize> = sources.iter().enumerate().map(|(i, s)| (key(&s.id), i)).collect();
    for (i, (id, _, text)) in person_files.iter().enumerate() {
        let person = &mut people[i];
        let cites = |link: String| places.contains_key(&key(&link));
        for line in evidence(text).lines().filter(|line| linked(line).any(cites)) {
            let about = line.trim_start_matches(['-', '*', ' ']).split(':').next().unwrap_or_default().to_lowercase();
            for (proven, words) in person.proven.iter_mut().zip(PROVEN) {
                *proven |= words.contains(&about.trim_end_matches('*'));
            }
            person.birthplace_proven |= match about.trim_end_matches('*') {
                "birthplace" => true,
                "born" | "birth" => person.birthplace.as_deref().is_some_and(|place| names_place(line, place)),
                _ => false,
            };
        }
        if person.verified && !linked(evidence(text)).any(cites) {
            person.verified = false;
            problems.push(format!("{id}.md: verified, but \"{EVIDENCE}\" links to no source"));
        }
        for link in linked(text) {
            let cited = places.get(&key(&link)).map(|place| &mut sources[*place].cited_by);
            if let Some(cited) = cited.filter(|cited| cited.last() != Some(&i)) {
                cited.push(i);
            }
        }
    }
    let logs = log::read(dir, &people, &mut problems);
    sources.sort_by_cached_key(|s| key(&s.title));
    resources.sort_by_cached_key(|r| key(&r.title));
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy().into_owned();
    Ok(Project { name, path: dir.to_path_buf(), people, sources, resources, logs, problems })
}

/// People whose parents lead back to themselves: who is left after taking away, again and again, everyone
/// without parents or without children
fn loops(people: &[Person]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..people.len()).collect();
    loop {
        let (mut is_left, mut is_parent) = (vec![false; people.len()], vec![false; people.len()]);
        for &p in &left {
            is_left[p] = true;
            people[p].parents.iter().for_each(|q| is_parent[*q] = true);
        }
        let before = left.len();
        left.retain(|p| is_parent[*p] && people[*p].parents.iter().any(|q| is_left[*q]));
        if left.len() == before {
            return left;
        }
    }
}

/// [[Name]], with or without a folder in front and a text to show behind it
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\[\]\n]+)\]\]").unwrap());

/// What the links in a text refer to
pub fn linked(text: &str) -> impl Iterator<Item = String> {
    LINK.captures_iter(text).map(|link| link_target(&link[1]).to_string())
}

/// The heading over what shows that a person's facts are right
pub const EVIDENCE: &str = "## Evidence";

/// The heading over the events of a life, as an import writes them
pub const LIFE: &str = "## Life events";

/// Where the text under a heading is, up to the next one of its size
fn section(text: &str, heading: &str) -> Option<Range<usize>> {
    let mut found: Option<Range<usize>> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        match &mut found {
            Some(_) if line.starts_with("# ") || line.starts_with("## ") => break,
            Some(place) => place.end = end,
            None if line.trim_end() == heading => found = Some(end..end),
            None => {}
        }
        at = end;
    }
    found
}

/// Is a place, or the village it begins with, in a line of evidence, also in the spelling of another language?
fn names_place(line: &str, place: &str) -> bool {
    let words = Word::all(place.split(',').next().unwrap_or_default());
    let folded = fold(line);
    !words.is_empty() && words.iter().all(|word| word.is_in(&folded) || word.sounds_in(line))
}

fn evidence(text: &str) -> &str {
    section(text, EVIDENCE).map_or("", |place| &text[place])
}

/// What has to be shown before someone is verified, with the words for it at the start of a line of evidence
const PROVEN: [&[&str]; 3] = [&["name"], &["born", "birth"], &["parents", "parent", "father", "mother"]];

/// Has a text what a verified person needs, a source under the heading?
pub fn has_evidence(text: &str, sources: &[Source]) -> bool {
    linked(evidence(text)).any(|link| sources.iter().any(|s| key(&s.id) == key(&link)))
}

/// Adds lines to the list under a heading in a person's file
pub fn add_lines(path: &Path, heading: &str, lines: &[String]) -> Result<(), String> {
    let text = edited(path, &[], |front, body| {
        let mut body = body.to_string();
        let list: String = lines.iter().map(|line| format!("- {line}\n")).collect();
        match section(&body, heading) {
            Some(place) => {
                let (before, after) = body.split_at(place.start + body[place].trim_end().len());
                let (before, after) = (before.trim_end(), after.trim_start_matches('\n'));
                let gap = if before.ends_with(heading) { "\n\n" } else { "\n" };
                let next = if after.is_empty() { "" } else { "\n" };
                body = format!("{before}{gap}{list}{next}{after}");
            }
            None => {
                let gap = match body.trim() {
                    "" => {
                        body.clear();
                        "\n"
                    }
                    _ if body.ends_with('\n') => "\n",
                    _ => "\n\n",
                };
                body = format!("{body}{gap}{heading}\n\n{list}");
            }
        }
        Ok((front.to_string(), body))
    })?;
    text.map_or(Ok(()), |text| write(path, &text))
}

/// Front matter and the text below it. Without front matter everything is text.
fn split(text: &str) -> (&str, &str) {
    let inside = text.strip_prefix("---\n").and_then(|rest| {
        if let Some(body) = rest.strip_prefix("---\n") {
            return Some(("", body));
        }
        let end = rest.find("\n---\n").or_else(|| rest.strip_suffix("\n---").map(str::len))?;
        Some((&rest[..end + 1], rest.get(end + 5..).unwrap_or_default()))
    });
    inside.unwrap_or(("", text))
}

/// Editors and git on Windows may write "\r\n"
fn normalise(text: &str) -> String {
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// Each alias (*name) is replaced by a copy, so a few lines of them could fill the memory
#[derive(Default)]
struct Aliases(usize);

impl EventReceiver for Aliases {
    fn on_event(&mut self, event: Event) {
        self.0 += usize::from(matches!(event, Event::Alias(_)));
    }
}

fn load(front: &str) -> Result<Yaml, String> {
    let invalid = |e| format!("the properties are not valid YAML ({e})");
    let mut aliases = Aliases::default();
    Parser::new_from_str(front).load(&mut aliases, true).map_err(invalid)?;
    if aliases.0 > 20 {
        return Err("the properties have too many YAML aliases".into());
    }
    let docs = YamlLoader::load_from_str(front).map_err(invalid)?;
    if docs.len() > 1 {
        return Err("the properties are not valid YAML (\"...\" or \"---\" ends them early)".into());
    }
    match docs.into_iter().next() {
        None | Some(Yaml::Null) => Ok(Yaml::Hash(Default::default())),
        Some(hash @ Yaml::Hash(_)) => Ok(hash),
        Some(_) => Err("the properties are not valid YAML".into()),
    }
}

/// Properties that hold one text each
pub const PERSON_TEXTS: [&str; 10] =
    ["name", "married_name", "sex", "born", "birthplace", "died", "deathplace", "deceased", "verified", "photo"];
pub const SOURCE_TEXTS: [&str; 6] = ["title", "author", "published", "repository", "url", "file"];
const RESOURCE_TEXTS: [&str; 4] = ["title", "url", "covers", "login"];

fn text_of(value: &Yaml) -> Option<String> {
    let text = match value {
        Yaml::String(s) | Yaml::Real(s) => s.trim().to_string(),
        Yaml::Integer(i) => i.to_string(),
        Yaml::Boolean(b) => b.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// "[[people/Jonas (1902)|Jonas]]" -> "Jonas (1902)"
pub fn link_target(link: &str) -> &str {
    let link = link.trim().trim_start_matches("[[").trim_end_matches("]]");
    let link = link.split(['|', '#']).next().unwrap();
    let link = link.rsplit(['/', '\\']).next().unwrap().trim();
    link.strip_suffix(".md").unwrap_or(link)
}

/// One link or a list of them. [[Name]] without quotes is a list in a list to YAML.
fn links(value: &Yaml) -> Vec<String> {
    match value {
        Yaml::Array(items) => items.iter().flat_map(links).collect(),
        _ => text_of(value).map(|t| link_target(&t).to_string()).into_iter().filter(|t| !t.is_empty()).collect(),
    }
}

/// The same as they are written, with the folder and the text to show
fn written_links(value: &Yaml) -> Vec<String> {
    match value {
        Yaml::Array(items) => items.iter().flat_map(written_links).collect(),
        _ => text_of(value).map(|t| if t.starts_with("[[") { t } else { format!("[[{t}]]") }).into_iter().collect(),
    }
}

/// The front matter of a file that is safe to read and to write
fn properties(text: &str) -> Result<Yaml, String> {
    if text.lines().any(|l| l.starts_with("<<<<<<< ")) {
        return Err("has an unresolved git conflict".into());
    }
    if text.contains('\0') {
        return Err("is damaged, it has zero bytes in it".into());
    }
    let (front, body) = split(text);
    let opens = |text: &str| text.trim_start().split(['\n', '\r']).next().is_some_and(|line| line.trim_end() == "---");
    if body.len() == text.len() && opens(text) {
        return Err("the properties need a line with only \"---\" before and after them".into());
    }
    load(front)
}

/// Without a name in the file, the file's name. An empty name means that it is unknown.
fn name_of(id: &str, name: &Yaml) -> String {
    text_of(name).unwrap_or_else(|| if name.is_badvalue() { id.into() } else { String::new() })
}

/// The path in "media/face.jpg" or "[[media/face.jpg]]"
fn path_of(value: &Yaml) -> Option<String> {
    text_of(value).map(|p| p.trim_start_matches("[[").trim_end_matches("]]").to_string())
}

/// The text of a property as the app shows it
fn shown(id: &str, yaml: &Yaml, key: &str) -> Option<String> {
    let text = text_of(&yaml[key]);
    match key {
        "name" => Some(name_of(id, &yaml[key])),
        "title" => text.or_else(|| Some(id.into())),
        "sex" => text.map(|sex| sex.to_uppercase()),
        _ => text,
    }
}

fn person(id: &str, yaml: &Yaml) -> Person {
    let field = |key: &str| shown(id, yaml, key);
    let died = field("died");
    Person {
        id: id.to_string(),
        name: field("name").unwrap_or_default(),
        married_name: field("married_name"),
        sex: field("sex"),
        born: field("born"),
        birthplace: field("birthplace"),
        deceased: died.is_some() || field("deceased").as_deref() == Some("true"),
        died,
        deathplace: field("deathplace"),
        verified: field("verified").is_some_and(|date| date != "false"),
        photo: path_of(&yaml["photo"]),
        ..Default::default()
    }
}

fn source(id: &str, yaml: &Yaml) -> Source {
    let field = |key: &str| shown(id, yaml, key);
    Source {
        id: id.to_string(),
        title: field("title").unwrap_or_default(),
        author: field("author"),
        published: field("published"),
        repository: field("repository"),
        url: field("url"),
        file: path_of(&yaml["file"]),
        cited_by: Vec::new(),
    }
}

fn resource(id: &str, yaml: &Yaml) -> Resource {
    let field = |key: &str| shown(id, yaml, key);
    Resource {
        id: id.to_string(),
        title: field("title").unwrap_or_default(),
        url: field("url"),
        covers: field("covers"),
        login: field("login").as_deref() == Some("true"),
    }
}

/// A value for the front matter, in quotes only where YAML would misread it
pub fn scalar(value: &str) -> String {
    let plain = load(&format!("k: {value}\n")).ok().and_then(|y| text_of(&y["k"]));
    if plain.as_deref() == Some(value) && !value.contains('\n') {
        value.to_string()
    } else {
        let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t");
        format!("\"{escaped}\"")
    }
}

/// Where a property is in the front matter. A value can go on over indented lines and list items, and over
/// blank lines and comments between those.
fn place(front: &str, key: &str) -> Option<Range<usize>> {
    let mut found: Option<Range<usize>> = None;
    let mut at = 0;
    for line in front.split_inclusive('\n') {
        let end = at + line.len();
        match &mut found {
            Some(place) if line.starts_with([' ', '\t', '-']) => place.end = end,
            Some(_) if line.trim().is_empty() || line.starts_with('#') => {}
            Some(_) => break,
            None if line.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with(':')) => {
                found = Some(at..end)
            }
            None => {}
        }
        at = end;
    }
    found
}

/// Replaces, adds or removes one property without touching the others
fn set(front: &str, key: &str, value: Option<&str>) -> String {
    let new = value.map(|v| format!("{key}: {}\n", scalar(v))).unwrap_or_default();
    replace(front, key, &new)
}

fn replace(front: &str, key: &str, new: &str) -> String {
    let mut out = front.to_string();
    out.replace_range(place(front, key).unwrap_or(front.len()..front.len()), new);
    out
}

/// Adds one link to a list such as `parents`, or removes it. In a list with a link on each line the
/// others stay as they are, and any other way to write links becomes such a list.
fn relink(front: &str, key: &str, id: &str, listed: bool) -> Result<String, String> {
    let value = &load(front)?[key];
    let same = |link: &String| self::key(link) == self::key(id);
    if links(value).iter().any(same) == listed {
        return Ok(front.to_string());
    }
    let links_in = |line: &str| load(&format!("k:\n{line}\n")).map(|yaml| links(&yaml["k"])).unwrap_or_default();
    let known = |line: &&str| {
        let text = line.trim_start();
        text.is_empty() || text.starts_with('#') || text.starts_with("- ") && links_in(line).len() == 1
    };
    let old = &front[place(front, key).unwrap_or(0..0)];
    let (mut head, items) = old.split_once('\n').unwrap_or_default();
    let mut lines: Vec<String> = items.lines().map(String::from).collect();
    let empty = head.split_once(':').is_some_and(|(_, rest)| rest.trim().is_empty() || rest.trim().starts_with('#'));
    let property = format!("{key}:");
    if !empty || !items.lines().all(|line| known(&line)) {
        head = &property;
        lines = written_links(value).iter().map(|link| format!("  - {}", scalar(link))).collect();
    }
    if listed {
        let indent = lines.last().map_or("  ", |line| &line[..line.len() - line.trim_start().len()]);
        lines.push(format!("{indent}- {}", scalar(&format!("[[{id}]]"))));
    } else {
        lines.retain(|line| !links_in(line).iter().any(same));
    }
    let new = if lines.is_empty() { String::new() } else { format!("{head}\n{}\n", lines.join("\n")) };
    let front = replace(front, key, &new);
    let done = links(&load(&front)?[key]).iter().any(same) == listed;
    // what was checked is not what the file says any more
    let front = if key == "parents" { set(&front, "verified", None) } else { front };
    if done { Ok(front) } else { Err(NOT_UNDERSTOOD.into()) }
}

/// The file of a person, a source or a resource: `folder` is `PEOPLE`, `SOURCES` or `RESOURCES`
pub fn file(dir: &Path, folder: &str, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || id.contains(['/', '\\']) {
        return Err("Invalid file name".into());
    }
    Ok(dir.join(folder).join(format!("{id}.md")))
}

/// Adds an empty file and returns its id. No two files of a project share a name, so that links are clear.
pub fn create(dir: &Path, folder: &str, name: &str) -> Result<String, String> {
    let name = file_name(name);
    let taken: Vec<String> = [PEOPLE, SOURCES, RESOURCES]
        .iter()
        .flat_map(|folder| markdown_files(&dir.join(folder)))
        .map(|path| key(&path.file_stem().unwrap().to_string_lossy()))
        .collect();
    let id = numbered(&name).find(|name| !taken.contains(&key(name))).unwrap();
    let path = file(dir, folder, &id)?;
    fs::create_dir_all(dir.join(folder))
        .and_then(|()| fs::File::create_new(&path))
        .and_then(|mut file| std::io::Write::write_all(&mut file, b"---\n---\n"))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(id)
}

/// "Name", "Name 2", "Name 3", ...
pub fn numbered(name: &str) -> impl Iterator<Item = String> {
    [name.to_string()].into_iter().chain((2..).map(move |n| format!("{name} {n}")))
}

/// A name that every file system, and a [[link]], can hold
pub fn file_name(name: &str) -> String {
    let allowed = |c: char| !c.is_control() && !r#"\/:*?"<>|#^[]"#.contains(c);
    let name: String = name.chars().map(|c| if allowed(c) { c } else { ' ' }).take(100).collect();
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(['.', ' ']).to_string();
    let name = name[..name.floor_char_boundary(200)].trim_end().to_string(); // Linux counts bytes, up to 255
    match name.to_uppercase().as_str() {
        "" => "Unknown".into(),
        "CON" | "PRN" | "AUX" | "NUL" => name + "_", // reserved on Windows
        _ => name,
    }
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

/// What a file is to hold after a change to its text and to some properties, None if that is what it holds
fn edited(
    path: &Path,
    keys: &[&str],
    edit: impl FnOnce(&str, &str) -> Result<(String, String), String>,
) -> Result<Option<String>, String> {
    let old = read(path)?;
    let text = normalise(&old);
    let before = properties(&text)?; // never write into a file that is not understood
    let (old_front, old_body) = split(&text);
    let (front, body) = edit(old_front, old_body)?;
    if (front.as_str(), body.as_str()) == (old_front, old_body) {
        return Ok(None);
    }
    let text = format!("---\n{front}---\n{body}");
    let after = properties(&text)?;
    // YAML can be written in ways that `place` does not see through: better no change than a wrong one
    let others = |yaml: Yaml| {
        let all = yaml.into_hash().unwrap_or_default().into_iter();
        all.filter(|(key, _)| !key.as_str().is_some_and(|key| keys.contains(&key))).collect::<Vec<_>>()
    };
    if others(before) != others(after) {
        return Err(NOT_UNDERSTOOD.into());
    }
    Ok(Some(with_old_lines(&old, &text)))
}

const NOT_UNDERSTOOD: &str = "The properties are written in a way that can't be changed here. Edit the file itself.";

/// The new text with the lines before and after the change exactly as they were, line ends included
fn with_old_lines(old: &str, new: &str) -> String {
    let (mark, old) = old.split_at(old.len() - old.trim_start_matches('\u{feff}').len());
    let (before, after): (Vec<&str>, Vec<&str>) =
        (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
    let same = |(old, new): &(&&str, &&str)| old.replace("\r\n", "\n") == **new;
    let start = before.iter().zip(&after).take_while(same).count();
    let end = before[start..].iter().rev().zip(after[start..].iter().rev()).take_while(same).count();
    let mut changed = after[start..after.len() - end].concat();
    if old.contains("\r\n") {
        changed = changed.replace('\n', "\r\n");
    }
    [mark, &before[..start].concat(), &changed, &before[before.len() - end..].concat()].concat()
}

/// Written next to the file and moved, so that a crash or a sync never sees half a file
pub fn write(path: &Path, text: impl AsRef<[u8]>) -> Result<(), String> {
    let temporary = path.with_file_name(format!(".{}.tmp", path.file_stem().unwrap_or_default().to_string_lossy()));
    fs::write(&temporary, text)
        .and_then(|()| fs::rename(&temporary, path))
        .inspect_err(|_| drop(fs::remove_file(&temporary)))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// What the badge vouches for, beside the parents: a change takes it away. A death found later does not.
pub const CHECKED: [&str; 2] = ["name", "born"];

/// Properties with their new values, None to remove one
pub type Changes = Vec<(&'static str, Option<String>)>;

/// Writes the changed properties, and the text if given, into the file as it is on disk now
pub fn save(path: &Path, changes: &Changes, body: Option<&str>) -> Result<(), String> {
    let mut changes = changes.clone();
    let has = |keys: &[&str]| changes.iter().any(|(key, _)| keys.contains(key));
    if has(&CHECKED) && !has(&["verified"]) {
        changes.push(("verified", None)); // what was checked is not what the file says any more
    }
    let keys: Vec<&str> = changes.iter().map(|(key, _)| *key).collect();
    let text = edited(path, &keys, |front, old_body| {
        let front = changes.iter().fold(front.to_string(), |front, (key, value)| set(&front, key, value.as_deref()));
        let new = load(&front)?;
        if changes.iter().any(|(key, value)| text_of(&new[*key]) != value.clone().filter(|v| !v.is_empty())) {
            return Err(NOT_UNDERSTOOD.into());
        }
        let body = body.map(|b| format!("\n{}\n", normalise(b).trim()));
        Ok((front, body.unwrap_or_else(|| old_body.to_string())))
    })?;
    text.map_or(Ok(()), |text| write(path, &text))
}

/// Changes one line of the text below the properties
pub fn replace_line(path: &Path, old: &str, new: &str) -> Result<(), String> {
    let text = edited(path, &[], |front, body| {
        let mut lines: Vec<&str> = body.split('\n').collect();
        let line = lines.iter_mut().find(|line| line.trim_end() == old).ok_or("This was changed in the file since.")?;
        *line = new;
        Ok((front.to_string(), lines.join("\n")))
    })?;
    text.map_or(Ok(()), |text| write(path, &text))
}

/// Lists `other` in the `parents` or `partners` of a person, or no longer
pub fn link(dir: &Path, id: &str, key: &str, other: &str, listed: bool) -> Result<(), String> {
    let path = file(dir, PEOPLE, id)?;
    let text =
        edited(&path, &[key, "verified"], |front, body| Ok((relink(front, key, other, listed)?, body.to_string())));
    text.map_err(|e| format!("{id}.md: {e}"))?.map_or(Ok(()), |text| write(&path, &text))
}

/// Moves a file to .trash/, where Obsidian can put them too, and takes a person out of the properties of
/// their relatives. What texts say about it stays.
pub fn remove(dir: &Path, folder: &str, id: &str) -> Result<(), String> {
    let own = file(dir, folder, id)?;
    let without = |front: &str, body: &str| {
        let front = relink(front, "parents", id, false)?;
        Ok((relink(&front, "partners", id, false)?, body.to_string()))
    };
    // first, so that nobody loses a relative who could not be removed
    let trash = dir.join(TRASH);
    let free = numbered(id).map(|name| trash.join(name + ".md")).find(|path| !path.exists()).unwrap();
    fs::create_dir_all(&trash)
        .and_then(|()| fs::rename(&own, free))
        .map_err(|e| format!("Could not move {}: {e}", own.display()))?;
    if folder != PEOPLE {
        return Ok(());
    }
    for path in markdown_files(&dir.join(PEOPLE)) {
        // a file that is not understood is left alone
        if let Ok(Some(text)) = edited(&path, &["parents", "partners", "verified"], without) {
            write(&path, &text)?;
        }
    }
    Ok(())
}

/// A property as it is on disk now, empty if it is not there
pub fn value(path: &Path, key: &str) -> Result<String, String> {
    let id = path.file_stem().unwrap_or_default().to_string_lossy();
    Ok(shown(&id, &properties(&normalise(&read(path)?))?, key).unwrap_or_default())
}

/// The text of a file, without its properties
pub fn note(path: &Path) -> Result<String, String> {
    Ok(split(&normalise(&read(path)?)).1.trim().to_string())
}

/// Where a picture or document named in a file is. Only inside the project: files can come from other people.
pub fn attachment(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = Path::new(name.trim_start_matches("../").trim_start_matches("./"));
    let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
    inside.then(|| dir.join(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import;

    const FAMILY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");

    fn imported() -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(FAMILY)).unwrap();
        let project = open(dir.path()).unwrap();
        (dir, project)
    }
    fn person<'a>(p: &'a Project, id: &str) -> &'a Person {
        p.people.iter().find(|p| p.id == id).unwrap_or_else(|| panic!("no {id}"))
    }
    fn ids<'a>(p: &'a Project, people: &[usize]) -> Vec<&'a str> {
        people.iter().map(|i| p.people[*i].id.as_str()).collect()
    }
    fn path(dir: &Path, id: &str) -> PathBuf {
        file(dir, PEOPLE, id).unwrap()
    }
    fn text(dir: &Path, id: &str) -> String {
        fs::read_to_string(path(dir, id)).unwrap()
    }
    fn change(key: &'static str, value: Option<&str>) -> Changes {
        vec![(key, value.map(String::from))]
    }

    #[test]
    fn verified_needs_evidence() {
        let (dir, project) = imported();
        let dir = dir.path();
        let (rose, source) = (path(dir, "Rose Oakley"), &project.sources[0].id);
        let is_verified = || person(&open(dir).unwrap(), "Rose Oakley").verified;
        save(&rose, &change("verified", Some("2026-12-27")), Some("Text\n\n## Evidence\n\n## More")).unwrap();
        assert!(!is_verified());
        assert!(open(dir).unwrap().problems[0].contains("links to no source"));
        add_lines(&rose, EVIDENCE, &[format!("Born: [[{source}]]")]).unwrap();
        add_lines(&rose, EVIDENCE, &["Name: the same".into()]).unwrap();
        let written = format!("Text\n\n## Evidence\n\n- Born: [[{source}]]\n- Name: the same\n\n## More\n");
        assert!(text(dir, "Rose Oakley").ends_with(&written), "{}", text(dir, "Rose Oakley"));
        assert!(is_verified());

        // other facts leave it, and what was checked does not
        save(&rose, &change("birthplace", Some("Hull")), None).unwrap();
        assert!(is_verified());
        save(&rose, &change("born", Some("1986")), None).unwrap();
        assert!(!is_verified() && !text(dir, "Rose Oakley").contains("verified"));
        save(&rose, &change("verified", Some("2026-12-27")), None).unwrap();
        link(dir, "Rose Oakley", "parents", "Martin Oakley", false).unwrap();
        assert!(!is_verified());
        let vera = path(dir, "Vera Holt");
        save(&vera, &vec![], Some("")).unwrap();
        add_lines(&vera, EVIDENCE, &["x".into()]).unwrap();
        assert!(text(dir, "Vera Holt").ends_with("---\n\n## Evidence\n\n- x\n"));
    }

    #[test]
    fn birthplace_in_the_evidence() {
        let named = |line: &str| names_place(line, "Hull, Yorkshire");
        assert!(named("- born: [[Hull 1926]], page 3"));
        assert!(!named("- born: [[A list]], birth year only: \"1926\""));
        assert!(names_place("- born: [[A list]]: \"Каунас\"", "Kaunas"));
    }

    #[test]
    fn imports_a_family() {
        let (dir, project) = imported();
        assert_eq!(project.problems, Vec::<String>::new());
        assert_eq!(project.people.len(), 17);
        let rose = person(&project, "Rose Oakley");
        assert_eq!(rose.born.as_deref(), Some("4 MAY 1985"));
        assert_eq!(ids(&project, &rose.parents), ["Martin Oakley", "Helen Reed"]);
        // the same name twice: told apart by birth year
        assert_eq!(ids(&project, &person(&project, "Thomas Oakley (1921)").partners), ["Edith Marsh", "Vera Holt"]);
        assert_eq!(
            ids(&project, &person(&project, "Thomas Oakley (1958)").parents),
            ["Thomas Oakley (1921)", "Edith Marsh"]
        );
        let edith = person(&project, "Edith Marsh");
        assert_eq!((edith.married_name.as_deref(), edith.deceased), (Some("Oakley"), true));
        // the birth family is drawn, the adoptive one is described
        let peter = person(&project, "Peter Žukas");
        assert!(peter.parents.is_empty());
        assert!(text(dir.path(), &peter.id).contains("**Adopted parents:** [[Martin Oakley]], [[Helen Reed]]"));
        let unknown = person(&project, "Unknown");
        assert_eq!(unknown.name, "");

        let thomas = text(dir.path(), "Thomas Oakley (1921)");
        assert!(thomas.contains("- **Marriage:** with [[Edith Marsh]], 12 Jun 1948, York"), "{thomas}");
        assert!(thomas.contains("- **Occupation:** Clockmaker, from 1946 to 1980"), "{thomas}");
        assert_eq!(thomas.matches("1921").count(), 1, "dates are only in the front matter");
        assert!(!thomas.contains("example.com"), "emails are left out");

        assert!(thomas.contains("**Source:** [[York parish registers]]"), "{thomas}");
        assert_eq!(project.sources.len(), 1);
        let source = &project.sources[0];
        assert_eq!(
            (source.title.as_str(), source.author.as_deref()),
            ("York parish registers", Some("Diocese of York"))
        );
        assert_eq!(ids(&project, &source.cited_by), ["Thomas Oakley (1921)"]);
        assert!(!note(&dir.path().join(ABOUT)).unwrap().contains("York parish registers"));

        let again = import::import(dir.path(), Path::new(FAMILY));
        assert!(again.unwrap_err().contains("already holds"));
    }

    #[test]
    fn imports_the_specification_samples() {
        for (sample, count) in [("maximal70.ged", 4), ("maximal551.ged", 0)] {
            let dir = tempfile::tempdir().unwrap();
            let family = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(sample);
            import::import(dir.path(), &family).unwrap();
            let project = open(dir.path()).unwrap();
            assert_eq!(project.problems, Vec::<String>::new());
            assert!(project.people.len() >= count.max(1));
            for p in &project.people {
                note(&path(dir.path(), &p.id)).unwrap();
            }
        }
    }

    #[test]
    fn imports_pictures_from_an_archive() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("tree.gdz");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        let ged = "0 HEAD\n1 GEDC\n2 VERS 7.0\n0 @I1@ INDI\n1 NAME Ann /Reed/\n1 OBJE @O1@\n\
                   0 @O1@ OBJE\n1 FILE pics/my%20face.JPG\n2 FORM image/jpeg\n1 FILE pics/page.html\n2 FORM text/html";
        for (name, content) in [("gedcom.ged", ged), ("pics/my face.JPG", "picture"), ("pics/page.html", "page")] {
            zip.start_file(name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let project_dir = dir.path().join("tree");
        import::import(&project_dir, &archive).unwrap();
        let project = open(&project_dir).unwrap();
        assert_eq!(person(&project, "Ann Reed").photo.as_deref(), Some("media/my face.jpg"));
        assert_eq!(fs::read(project_dir.join("media/my face.jpg")).unwrap(), b"picture");
        assert_eq!(fs::read(project_dir.join("media/page.html")).unwrap(), b"page");
        assert!(text(&project_dir, "Ann Reed").contains("[media/page.html](<../media/page.html>)"));
    }

    #[test]
    fn a_refused_import_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(ABOUT), "mine").unwrap();
        assert!(import::import(dir.path(), Path::new(FAMILY)).unwrap_err().contains("About.md"));
        assert!(!dir.path().join(PEOPLE).exists());
        assert!(import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))).is_err());
    }

    #[test]
    fn saving_changes_only_what_was_changed() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(PEOPLE)).unwrap();
        let path = path(dir.path(), "Ann");
        let before = "---\nname: Ann # hers\ntags:\n- family\nborn: >\n  about\n  1900\nborn_in: x\nparents: [[Bob]]\n---\n\nText\n";
        fs::write(&path, before).unwrap();
        save(&path, &change("born", Some("3 MAR 1901")), None).unwrap();
        assert_eq!(text(dir.path(), "Ann"), before.replace(">\n  about\n  1900", "3 MAR 1901"));
        save(&path, &change("born", None), None).unwrap();
        save(&path, &change("died", Some("yes: \"no\"")), Some("New\r\ntext")).unwrap();
        let after = text(dir.path(), "Ann");
        assert_eq!(
            after,
            "---\nname: Ann # hers\ntags:\n- family\nborn_in: x\nparents: [[Bob]]\ndied: \"yes: \\\"no\\\"\"\n---\n\nNew\ntext\n"
        );
        assert_eq!(open(dir.path()).unwrap().people[0].died.as_deref(), Some("yes: \"no\""));

        // Windows line ends stay, and a file without front matter gets some
        fs::write(&path, "---\r\nname: Ann\r\n---\r\nText\r\n").unwrap();
        save(&path, &change("sex", Some("F")), None).unwrap();
        assert_eq!(text(dir.path(), "Ann"), "---\r\nname: Ann\r\nsex: F\r\n---\r\nText\r\n");
        fs::write(&path, "Just text").unwrap();
        save(&path, &change("sex", Some("F")), None).unwrap();
        assert_eq!(text(dir.path(), "Ann"), "---\nsex: F\n---\nJust text");

        assert!(file(dir.path(), PEOPLE, "../Ann").is_err());
    }

    #[test]
    fn broken_files_are_reported_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(PEOPLE)).unwrap();
        let conflict = "---\nname: Ann\n<<<<<<< HEAD\nborn: 1900\n=======\nborn: 1901\n>>>>>>> other\n---\n";
        fs::write(path(dir.path(), "Ann"), conflict).unwrap();
        fs::write(path(dir.path(), "Bob"), "---\nname: [\n---\n").unwrap();
        fs::write(path(dir.path(), "Cid"), "---\nborn: 1930\nparents: [\"[[ann]]\", \"[[Nobody]]\"]\n---\n").unwrap();
        let project = open(dir.path()).unwrap();
        assert_eq!(project.problems.len(), 3, "{:?}", project.problems);
        let cid = person(&project, "Cid");
        assert_eq!(
            (cid.name.as_str(), cid.born.as_deref(), ids(&project, &cid.parents)),
            ("Cid", Some("1930"), vec!["Ann"])
        );
        assert!(save(&path(dir.path(), "Ann"), &change("sex", Some("F")), None).is_err());
        assert_eq!(text(dir.path(), "Ann"), conflict);
    }

    #[test]
    fn links_and_unlinks_people() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(PEOPLE)).unwrap();
        let check = |before: &str, id: &str, listed: bool, after: &str| {
            fs::write(path(dir.path(), "Ann"), format!("---\n{before}---\nText\n")).unwrap();
            link(dir.path(), "Ann", "parents", id, listed).unwrap();
            assert_eq!(text(dir.path(), "Ann"), format!("---\n{after}---\nText\n"));
        };
        check("name: Ann\n", "Bob", true, "name: Ann\nparents:\n  - \"[[Bob]]\"\n");
        check("parents: []\nborn: 1900\n", "Bob", true, "parents:\n  - \"[[Bob]]\"\nborn: 1900\n");
        // only the line of the link changes
        let list = "parents: # sure\n- \"[[people/Bob|dad]]\" # him\n# and\nborn: 1900\n";
        check(list, "bob", true, list);
        check(list, "Eve", false, list);
        check(list, "Eve", true, &list.replace("# him\n", "# him\n- \"[[Eve]]\"\n"));
        check(list, "BOB", false, "# and\nborn: 1900\n");
        // other ways to write links become a list
        for before in ["parents: [[Bob]]\n", "parents: Bob\n", "parents: [\"[[Bob]]\"]\n", "parents:\n  [[Bob]]\n"] {
            check(before, "Eve", true, "parents:\n  - \"[[Bob]]\"\n  - \"[[Eve]]\"\n");
            check(before, "Bob", false, "");
        }
        check("parents: [\"[[Bob|dad]]\", Eve]\n", "Eve", false, "parents:\n  - \"[[Bob|dad]]\"\n");
    }

    #[test]
    fn removes_a_person() {
        let (dir, _) = imported();
        fs::write(path(dir.path(), "Broken"), "---\nparents: [\n---\n[[Edith Marsh]]").unwrap();
        fs::write(path(dir.path(), "Plain"), "Just text").unwrap();
        remove(dir.path(), PEOPLE, "Edith Marsh").unwrap();
        let project = open(dir.path()).unwrap();
        assert_eq!(project.problems.len(), 1, "{:?}", project.problems);
        assert_eq!(ids(&project, &person(&project, "Thomas Oakley (1921)").partners), ["Vera Holt"]);
        assert_eq!(ids(&project, &person(&project, "Thomas Oakley (1958)").parents), ["Thomas Oakley (1921)"]);
        assert_eq!((text(dir.path(), "Plain").as_str(), project.people.len()), ("Just text", 18));
        assert!(dir.path().join(".trash/Edith Marsh.md").exists());

        fs::write(path(dir.path(), "Edith Marsh"), "again").unwrap();
        remove(dir.path(), PEOPLE, "Edith Marsh").unwrap();
        assert!(dir.path().join(".trash/Edith Marsh 2.md").exists());
    }

    #[test]
    fn adds_a_source() {
        let (dir, _) = imported();
        assert_eq!(create(dir.path(), SOURCES, "York: parish registers").unwrap(), "York parish registers 2");
        let id = create(dir.path(), SOURCES, "Edith Marsh").unwrap();
        assert_eq!(id, "Edith Marsh 2", "a link must not mean two files");
        save(&file(dir.path(), SOURCES, &id).unwrap(), &change("title", Some("Letters")), Some("Text")).unwrap();
        let project = open(dir.path()).unwrap();
        assert_eq!(project.sources.iter().map(|s| s.title.as_str()).collect::<Vec<_>>()[0], "Letters");
        assert_eq!(project.sources.len(), 3);
    }

    #[test]
    fn links_in_every_style() {
        for link in ["[[Jonas (1902)]]", "[[people/Jonas (1902)|Jonas]]", "Jonas (1902).md", "[[Jonas (1902)#Notes]]"] {
            assert_eq!(link_target(link), "Jonas (1902)");
        }
        for front in ["partners: [[Ann]]", "partners: \"[[Ann]]\"", "partners:\n- \"[[Ann]]\"", "partners: Ann"] {
            assert_eq!(links(&load(front).unwrap()["partners"]), ["Ann"], "{front}");
        }
    }

    #[test]
    fn attachments_stay_inside_the_project() {
        let dir = Path::new("/tree");
        assert_eq!(attachment(dir, "../media/a b.jpg"), Some(dir.join("media/a b.jpg")));
        for name in ["/etc/x.png", "media/../../x.png"] {
            assert_eq!(attachment(dir, name), None);
        }
    }
}
