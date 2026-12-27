//! A project is a folder with one Markdown file per person in people/ and per source in sources/.
//! The front matter holds what the app needs, the text below is free. An id is a file name without
//! ".md", and that is what [[links]] refer to.

use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;
use yaml_rust2::{Yaml, YamlLoader};

pub const PEOPLE: &str = "people";
pub const SOURCES: &str = "sources";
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

/// For comparing file names: Windows and macOS ignore case, and macOS may store accents separately
pub fn key(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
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
    let mut load_all = |folder: &str| -> Vec<(String, Yaml, String)> {
        let load_one = |path: PathBuf| {
            let id = path.file_stem().unwrap().to_string_lossy().into_owned();
            let file = fs::read_to_string(&path).map_err(|e| e.to_string());
            let file = file.map(|text| normalise(&text)).and_then(|text| Ok((properties(&text)?, text)));
            let (yaml, text) = file.unwrap_or_else(|e| {
                problems.push(format!("{id}.md: {e}"));
                (Yaml::Hash(Default::default()), String::new())
            });
            (id, yaml, text)
        };
        markdown_files(&dir.join(folder)).into_iter().map(load_one).collect()
    };
    let (person_files, source_files) = (load_all(PEOPLE), load_all(SOURCES));
    let mut people: Vec<Person> = person_files.iter().map(|(id, yaml, _)| person(id, yaml)).collect();
    let mut sources: Vec<Source> = source_files.iter().map(|(id, yaml, _)| source(id, yaml)).collect();

    let places: HashMap<String, usize> = people.iter().enumerate().map(|(i, p)| (key(&p.id), i)).collect();
    for (i, (person, (_, yaml, _))) in people.iter_mut().zip(&person_files).enumerate() {
        let mut find = |links: Vec<String>| -> Vec<usize> {
            let find_one = |link: String| {
                let place = places.get(&key(&link)).copied().filter(|p| *p != i);
                if place.is_none() {
                    problems.push(format!("{}.md: no file for \"{link}\"", person.id));
                }
                place
            };
            links.into_iter().filter_map(find_one).collect()
        };
        (person.parents, person.partners) = (find(links(&yaml["parents"])), find(links(&yaml["partners"])));
        if person.parents.len() > 2 {
            problems.push(format!("{}.md: only the first two parents are shown", person.id));
            person.parents.truncate(2);
        }
    }
    let places: HashMap<String, usize> = sources.iter().enumerate().map(|(i, s)| (key(&s.id), i)).collect();
    for (i, (_, _, text)) in person_files.iter().enumerate() {
        for link in LINK.captures_iter(text) {
            let cited = places.get(&key(link_target(&link[1]))).map(|place| &mut sources[*place].cited_by);
            if let Some(cited) = cited.filter(|cited| cited.last() != Some(&i)) {
                cited.push(i);
            }
        }
    }
    sources.sort_by_cached_key(|s| key(&s.title));
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy().into_owned();
    Ok(Project { name, path: dir.to_path_buf(), people, sources, problems })
}

/// [[Name]], with or without a folder in front and a text to show behind it
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\[([^\[\]\n]+)\]\]").unwrap());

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

fn load(front: &str) -> Result<Yaml, String> {
    let docs = YamlLoader::load_from_str(front).map_err(|e| format!("the properties are not valid YAML ({e})"))?;
    match docs.into_iter().next() {
        None | Some(Yaml::Null) => Ok(Yaml::Hash(Default::default())),
        Some(hash @ Yaml::Hash(_)) => Ok(hash),
        Some(_) => Err("the properties are not valid YAML".into()),
    }
}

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
    load(split(text).0)
}

/// Without a name in the file, the file's name. An empty name means that it is unknown.
fn name_of(id: &str, name: &Yaml) -> String {
    text_of(name).unwrap_or_else(|| if name.is_badvalue() { id.into() } else { String::new() })
}

/// The path in "media/face.jpg" or "[[media/face.jpg]]"
fn path_of(value: &Yaml) -> Option<String> {
    text_of(value).map(|p| p.trim_start_matches("[[").trim_end_matches("]]").to_string())
}

fn person(id: &str, yaml: &Yaml) -> Person {
    let field = |key: &str| text_of(&yaml[key]);
    let died = field("died");
    Person {
        id: id.to_string(),
        name: name_of(id, &yaml["name"]),
        married_name: field("married_name"),
        sex: field("sex").map(|s| s.to_uppercase()),
        born: field("born"),
        birthplace: field("birthplace"),
        deceased: died.is_some() || field("deceased").as_deref() == Some("true"),
        died,
        deathplace: field("deathplace"),
        photo: path_of(&yaml["photo"]),
        ..Default::default()
    }
}

fn source(id: &str, yaml: &Yaml) -> Source {
    let field = |key: &str| text_of(&yaml[key]);
    Source {
        id: id.to_string(),
        title: field("title").unwrap_or_else(|| id.into()),
        author: field("author"),
        published: field("published"),
        repository: field("repository"),
        url: field("url"),
        file: path_of(&yaml["file"]),
        cited_by: Vec::new(),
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

/// Where a property is in the front matter. A value can go on over indented lines and list items.
fn place(front: &str, key: &str) -> Option<Range<usize>> {
    let mut found: Option<Range<usize>> = None;
    let mut at = 0;
    for line in front.split_inclusive('\n') {
        let end = at + line.len();
        match &mut found {
            Some(place) if line.starts_with([' ', '\t', '-']) => place.end = end,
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
        text.starts_with('#') || text.starts_with("- ") && links_in(line).len() == 1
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
    Ok(replace(front, key, &new))
}

/// The file of a person or a source: `folder` is `PEOPLE` or `SOURCES`
pub fn file(dir: &Path, folder: &str, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || id.contains(['/', '\\']) {
        return Err("Invalid file name".into());
    }
    Ok(dir.join(folder).join(format!("{id}.md")))
}

/// Adds an empty file and returns its id. No two files of a project share a name, so that links are clear.
pub fn create(dir: &Path, folder: &str, name: &str) -> Result<String, String> {
    let name = file_name(name);
    let taken: Vec<String> = [PEOPLE, SOURCES]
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
    match name.to_uppercase().as_str() {
        "" => "Unknown".into(),
        "CON" | "PRN" | "AUX" | "NUL" => name + "_", // reserved on Windows
        _ => name,
    }
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

/// What a file is to hold after a change to its front matter and text, None if that is what it holds
fn edited(
    path: &Path,
    edit: impl FnOnce(&str, &str) -> Result<(String, String), String>,
) -> Result<Option<String>, String> {
    let old = read(path)?;
    let text = normalise(&old);
    properties(&text)?; // never write into a file that is not understood
    let (old_front, old_body) = split(&text);
    let (front, body) = edit(old_front, old_body)?;
    if (front.as_str(), body.as_str()) == (old_front, old_body) {
        return Ok(None);
    }
    let text = format!("---\n{front}---\n{body}");
    properties(&text)?;
    Ok(Some(if old.contains("\r\n") { text.replace('\n', "\r\n") } else { text }))
}

/// Written next to the file and moved, so that a crash or a sync never sees half a file
fn write(path: &Path, text: &str) -> Result<(), String> {
    let temporary = path.with_file_name(format!(".{}.tmp", path.file_stem().unwrap_or_default().to_string_lossy()));
    fs::write(&temporary, text)
        .and_then(|()| fs::rename(&temporary, path))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Properties with their new values, None to remove one
pub type Changes = Vec<(&'static str, Option<String>)>;

/// Writes the changed properties, and the text if given, into the file as it is on disk now
pub fn save(path: &Path, changes: &Changes, body: Option<&str>) -> Result<(), String> {
    let text = edited(path, |front, old_body| {
        let front = changes.iter().fold(front.to_string(), |front, (key, value)| set(&front, key, value.as_deref()));
        let body = body.map(|b| format!("\n{}\n", normalise(b).trim()));
        Ok((front, body.unwrap_or_else(|| old_body.to_string())))
    })?;
    text.map_or(Ok(()), |text| write(path, &text))
}

/// Lists `other` in the `parents` or `partners` of a person, or no longer
pub fn link(dir: &Path, id: &str, key: &str, other: &str, listed: bool) -> Result<(), String> {
    let path = file(dir, PEOPLE, id)?;
    let text = edited(&path, |front, body| Ok((relink(front, key, other, listed)?, body.to_string())));
    text.map_err(|e| format!("{id}.md: {e}"))?.map_or(Ok(()), |text| write(&path, &text))
}

/// Moves someone's file to .trash/, where Obsidian can put them too, and takes them out of the
/// properties of their relatives. What texts say about them stays.
pub fn remove(dir: &Path, id: &str) -> Result<(), String> {
    let own = file(dir, PEOPLE, id)?;
    let without = |front: &str, body: &str| {
        let front = relink(front, "parents", id, false)?;
        Ok((relink(&front, "partners", id, false)?, body.to_string()))
    };
    for path in markdown_files(&dir.join(PEOPLE)).iter().filter(|path| **path != own) {
        // a file that is not understood is left alone
        if let Ok(Some(text)) = edited(path, without) {
            write(path, &text)?;
        }
    }
    let trash = dir.join(TRASH);
    let free = numbered(id).map(|name| trash.join(name + ".md")).find(|path| !path.exists()).unwrap();
    fs::create_dir_all(&trash)
        .and_then(|()| fs::rename(&own, free))
        .map_err(|e| format!("Could not move {}: {e}", own.display()))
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
        assert_eq!(fs::read_dir(project_dir.join("media")).unwrap().count(), 1);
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
        remove(dir.path(), "Edith Marsh").unwrap();
        let project = open(dir.path()).unwrap();
        assert_eq!(project.problems.len(), 1, "{:?}", project.problems);
        assert_eq!(ids(&project, &person(&project, "Thomas Oakley (1921)").partners), ["Vera Holt"]);
        assert_eq!(ids(&project, &person(&project, "Thomas Oakley (1958)").parents), ["Thomas Oakley (1921)"]);
        assert_eq!((text(dir.path(), "Plain").as_str(), project.people.len()), ("Just text", 18));
        assert!(dir.path().join(".trash/Edith Marsh.md").exists());

        fs::write(path(dir.path(), "Edith Marsh"), "again").unwrap();
        remove(dir.path(), "Edith Marsh").unwrap();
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
