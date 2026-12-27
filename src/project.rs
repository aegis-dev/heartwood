//! A project is a folder with one Markdown file per person in people/. The front matter holds
//! what the tree needs, the text below is free. A person's id is their file name without ".md",
//! and that is what [[links]] between people refer to.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;
use yaml_rust2::{Yaml, YamlLoader};

pub const PEOPLE: &str = "people";
pub const ABOUT: &str = "About.md";
pub const IMAGE_TYPES: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];

/// What can be changed from the app; anything else in the front matter is left alone
const EDITABLE: [&str; 9] =
    ["name", "married_name", "sex", "born", "birthplace", "died", "deathplace", "deceased", "photo"];

#[derive(Debug, PartialEq)]
pub struct Project {
    /// The folder's name
    pub name: String,
    pub path: PathBuf,
    pub people: Vec<Person>,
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

/// For comparing file names: Windows and macOS ignore case, and macOS may store accents separately
pub fn key(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

fn markdown_files(dir: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(dir.join(PEOPLE)).into_iter().flatten().flatten();
    let mut files: Vec<PathBuf> = entries
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("md")))
        .collect();
    files.sort();
    files
}

pub fn has_people(dir: &Path) -> bool {
    !markdown_files(dir).is_empty()
}

pub fn open(dir: &Path) -> Result<Project, String> {
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    let mut people = Vec::new();
    let mut links = Vec::new();
    let mut problems = Vec::new();
    for path in markdown_files(dir) {
        let id = path.file_stem().unwrap().to_string_lossy().into_owned();
        let file = fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| parse(&id, &text));
        let (person, relatives) = file.unwrap_or_else(|e| {
            problems.push(format!("{id}.md: {e}"));
            (Person { name: id.clone(), id, ..Default::default() }, Default::default())
        });
        people.push(person);
        links.push(relatives);
    }

    let places: HashMap<String, usize> = people.iter().enumerate().map(|(i, p)| (key(&p.id), i)).collect();
    for (i, (person, relatives)) in people.iter_mut().zip(links).enumerate() {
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
        let [parents, partners] = relatives.map(&mut find);
        (person.parents, person.partners) = (parents, partners);
        if person.parents.len() > 2 {
            problems.push(format!("{}.md: only the first two parents are shown", person.id));
            person.parents.truncate(2);
        }
    }
    let name = dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy().into_owned();
    Ok(Project { name, path: dir.to_path_buf(), people, problems })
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

/// The person, and the names of their parents and partners
fn parse(id: &str, text: &str) -> Result<(Person, [Vec<String>; 2]), String> {
    let text = normalise(text);
    if text.lines().any(|l| l.starts_with("<<<<<<< ")) {
        return Err("has an unresolved git conflict".into());
    }
    let yaml = load(split(&text).0)?;
    let field = |key: &str| text_of(&yaml[key]);
    let died = field("died");
    let person = Person {
        id: id.to_string(),
        name: field("name").unwrap_or_else(|| if yaml["name"].is_badvalue() { id.into() } else { String::new() }),
        married_name: field("married_name"),
        sex: field("sex").map(|s| s.to_uppercase()),
        born: field("born"),
        birthplace: field("birthplace"),
        deceased: died.is_some() || field("deceased").as_deref() == Some("true"),
        died,
        deathplace: field("deathplace"),
        photo: field("photo").map(|p| p.trim_start_matches("[[").trim_end_matches("]]").to_string()),
        ..Default::default()
    };
    Ok((person, [links(&yaml["parents"]), links(&yaml["partners"])]))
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

/// Replaces, adds or removes one property without touching the others
fn set(front: &str, key: &str, value: Option<&str>) -> String {
    let new = value.map(|v| format!("{key}: {}\n", scalar(v))).unwrap_or_default();
    let mut out = String::new();
    let mut found = false;
    let mut inside = false; // a value can go on over indented lines and list items
    for line in front.lines() {
        inside = inside && line.starts_with([' ', '\t', '-']);
        if line.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with(':')) {
            inside = true;
            found = true;
            out += &new;
        }
        if !inside {
            out += line;
            out += "\n";
        }
    }
    if found { out } else { out + &new }
}

pub fn person_file(dir: &Path, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || id.contains(['/', '\\']) {
        return Err("Invalid file name".into());
    }
    Ok(dir.join(PEOPLE).join(format!("{id}.md")))
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

/// Writes the changed properties, and the text if given, into the file as it is on disk now
pub fn save(
    dir: &Path,
    id: &str,
    changes: &BTreeMap<String, Option<String>>,
    body: Option<&str>,
) -> Result<(), String> {
    let path = person_file(dir, id)?;
    let old = read(&path)?;
    parse(id, &old)?; // never write into a file that is not understood
    let text = normalise(&old);
    let (front, old_body) = split(&text);
    let mut front = front.to_string();
    for (key, value) in changes {
        if !EDITABLE.contains(&key.as_str()) {
            return Err(format!("{key} cannot be changed here"));
        }
        front = set(&front, key, value.as_deref());
    }
    let body = body.map(|b| format!("\n{}\n", normalise(b).trim()));
    let mut text = format!("---\n{front}---\n{}", body.as_deref().unwrap_or(old_body));
    parse(id, &text)?;
    if old.contains("\r\n") {
        text = text.replace('\n', "\r\n");
    }
    // written next to it and moved, so that a crash or a sync never sees half a file
    let temporary = path.with_file_name(format!(".{id}.tmp"));
    fs::write(&temporary, text)
        .and_then(|()| fs::rename(&temporary, &path))
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// The text of a person's file, or of About.md
pub fn note(dir: &Path, id: Option<&str>) -> Result<String, String> {
    let path = id.map_or_else(|| Ok(dir.join(ABOUT)), |id| person_file(dir, id))?;
    let text = normalise(&read(&path)?);
    Ok(split(&text).1.trim().to_string())
}

/// Where a picture named in a file is. Only inside the project: files can come from other people.
pub fn picture(dir: &Path, name: &str) -> Option<PathBuf> {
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
    fn file(dir: &Path, id: &str) -> String {
        fs::read_to_string(person_file(dir, id).unwrap()).unwrap()
    }
    fn change(key: &str, value: Option<&str>) -> BTreeMap<String, Option<String>> {
        BTreeMap::from([(key.to_string(), value.map(String::from))])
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
        assert!(file(dir.path(), &peter.id).contains("**Adopted parents:** [[Martin Oakley]], [[Helen Reed]]"));
        let unknown = person(&project, "Unknown");
        assert_eq!(unknown.name, "");

        let thomas = file(dir.path(), "Thomas Oakley (1921)");
        assert!(thomas.contains("- **Marriage:** with [[Edith Marsh]], 12 Jun 1948, York"), "{thomas}");
        assert!(thomas.contains("- **Occupation:** Clockmaker, from 1946 to 1980"), "{thomas}");
        assert_eq!(thomas.matches("1921").count(), 1, "dates are only in the front matter");
        assert!(!thomas.contains("example.com"), "emails are left out");
        assert!(note(dir.path(), None).unwrap().contains("York parish registers"));

        let again = import::import(dir.path(), Path::new(FAMILY));
        assert!(again.unwrap_err().contains("already holds"));
    }

    #[test]
    fn imports_the_specification_samples() {
        for (sample, count) in [("maximal70.ged", 4), ("maximal551.ged", 0)] {
            let dir = tempfile::tempdir().unwrap();
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(sample);
            import::import(dir.path(), &path).unwrap();
            let project = open(dir.path()).unwrap();
            assert_eq!(project.problems, Vec::<String>::new());
            assert!(project.people.len() >= count.max(1));
            for p in &project.people {
                note(dir.path(), Some(&p.id)).unwrap();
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
        let path = person_file(dir.path(), "Ann").unwrap();
        let before = "---\nname: Ann # hers\ntags:\n- family\nborn: >\n  about\n  1900\nborn_in: x\nparents: [[Bob]]\n---\n\nText\n";
        fs::write(&path, before).unwrap();
        save(dir.path(), "Ann", &change("born", Some("3 MAR 1901")), None).unwrap();
        assert_eq!(file(dir.path(), "Ann"), before.replace(">\n  about\n  1900", "3 MAR 1901"));
        save(dir.path(), "Ann", &change("born", None), None).unwrap();
        save(dir.path(), "Ann", &change("died", Some("yes: \"no\"")), Some("New\r\ntext")).unwrap();
        let after = file(dir.path(), "Ann");
        assert_eq!(
            after,
            "---\nname: Ann # hers\ntags:\n- family\nborn_in: x\nparents: [[Bob]]\ndied: \"yes: \\\"no\\\"\"\n---\n\nNew\ntext\n"
        );
        assert_eq!(parse("Ann", &after).unwrap().0.died.as_deref(), Some("yes: \"no\""));

        // Windows line ends stay, and a file without front matter gets some
        fs::write(&path, "---\r\nname: Ann\r\n---\r\nText\r\n").unwrap();
        save(dir.path(), "Ann", &change("sex", Some("F")), None).unwrap();
        assert_eq!(file(dir.path(), "Ann"), "---\r\nname: Ann\r\nsex: F\r\n---\r\nText\r\n");
        fs::write(&path, "Just text").unwrap();
        save(dir.path(), "Ann", &change("sex", Some("F")), None).unwrap();
        assert_eq!(file(dir.path(), "Ann"), "---\nsex: F\n---\nJust text");

        assert!(save(dir.path(), "../Ann", &change("sex", None), None).is_err());
        assert!(save(dir.path(), "Ann", &change("parents", None), None).is_err());
    }

    #[test]
    fn broken_files_are_reported_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(PEOPLE)).unwrap();
        let conflict = "---\nname: Ann\n<<<<<<< HEAD\nborn: 1900\n=======\nborn: 1901\n>>>>>>> other\n---\n";
        fs::write(person_file(dir.path(), "Ann").unwrap(), conflict).unwrap();
        fs::write(person_file(dir.path(), "Bob").unwrap(), "---\nname: [\n---\n").unwrap();
        fs::write(
            person_file(dir.path(), "Cid").unwrap(),
            "---\nborn: 1930\nparents: [\"[[ann]]\", \"[[Nobody]]\"]\n---\n",
        )
        .unwrap();
        let project = open(dir.path()).unwrap();
        assert_eq!(project.problems.len(), 3, "{:?}", project.problems);
        let cid = person(&project, "Cid");
        assert_eq!(
            (cid.name.as_str(), cid.born.as_deref(), ids(&project, &cid.parents)),
            ("Cid", Some("1930"), vec!["Ann"])
        );
        assert!(save(dir.path(), "Ann", &change("sex", Some("F")), None).is_err());
        assert_eq!(file(dir.path(), "Ann"), conflict);
    }

    #[test]
    fn links_in_every_style() {
        for link in ["[[Jonas (1902)]]", "[[people/Jonas (1902)|Jonas]]", "Jonas (1902).md", "[[Jonas (1902)#Notes]]"] {
            assert_eq!(link_target(link), "Jonas (1902)");
        }
        for front in ["partners: [[Ann]]", "partners: \"[[Ann]]\"", "partners:\n- \"[[Ann]]\"", "partners: Ann"] {
            assert_eq!(parse("x", &format!("---\n{front}\n---\n")).unwrap().1[1], ["Ann"], "{front}");
        }
    }

    #[test]
    fn pictures_stay_inside_the_project() {
        let dir = Path::new("/tree");
        assert_eq!(picture(dir, "../media/a b.jpg"), Some(dir.join("media/a b.jpg")));
        for name in ["/etc/x.png", "media/../../x.png"] {
            assert_eq!(picture(dir, name), None);
        }
    }
}
