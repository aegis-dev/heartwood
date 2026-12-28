//! Turns a GEDCOM file into the Markdown files of a new project.

use crate::describe::{self, Describer};
use crate::gedcom::{self, Gedcom, Node, Person};
use crate::project::{self, PEOPLE, SOURCES, file_name};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::LazyLock;
use zip::ZipArchive;

/// What was imported, kept in the project so that an export has every detail of it
pub const IMPORTED: &str = "Imported.ged";

const MAX_UNPACKED: u64 = 500 * 1024 * 1024; // stops a small file from unpacking to fill the disk

/// Relative path -> content
type Files = Vec<(String, Vec<u8>)>;

pub fn import(dir: &Path, gedcom: &Path) -> Result<(), String> {
    if project::has_people(dir) {
        return Err("This folder already holds a family tree. Import into an empty folder.".into());
    }
    let files = convert(&fs::read(gedcom).map_err(|e| e.to_string())?)?;
    // checked before anything is written, so that a refused import leaves the folder as it was
    if let Some((path, _)) = files.iter().find(|(path, _)| dir.join(path).exists()) {
        return Err(format!("{path} is already in this folder. Import into an empty folder."));
    }
    let mut written = Vec::new();
    for (path, content) in &files {
        let path = dir.join(path);
        let result = fs::create_dir_all(path.parent().unwrap()).and_then(|()| fs::write(&path, content));
        written.push(path);
        if let Err(e) = result {
            written.iter().for_each(|p| drop(fs::remove_file(p)));
            return Err(format!("Could not write the project: {e}"));
        }
    }
    Ok(())
}

fn convert(bytes: &[u8]) -> Result<Files, String> {
    let mut files = Files::new();
    let mut archive = match bytes.starts_with(b"PK\x03\x04") {
        true => Some(ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Not a valid .gdz archive: {e}"))?),
        false => None,
    };
    let mut budget = MAX_UNPACKED;
    let mut records = match &mut archive {
        Some(zip) => {
            let name = zip
                .file_names()
                .flatten()
                .filter(|n| n.to_lowercase().ends_with(".ged"))
                .min_by_key(|n| n != "gedcom.ged");
            let name = name.ok_or("No GEDCOM file found in the archive")?.to_string();
            gedcom::records(&gedcom::decode(&unpack(zip, &name, &mut budget)?))
        }
        None => gedcom::records(&gedcom::decode(bytes)),
    };
    if !records.iter().any(|r| r.tag == "INDI") {
        return Err("No people found in this file. Is it a GEDCOM file?".into());
    }
    if let Some(zip) = &mut archive {
        unpack_media(&mut records, zip, &mut budget, &mut files)?;
    }
    files.push((IMPORTED.into(), gedcom::write(&records).into_bytes()));
    let g = gedcom::read(records);

    let mut taken = HashSet::new();
    let names = file_names(&g.persons, &mut taken);
    let sources = source_names(&g, &mut taken);
    let describer = Describer::new(&g, &names, &sources);
    for p in &g.persons {
        let text = front_matter(p, &g, &names) + "\n" + &describer.person(p);
        files.push((format!("{PEOPLE}/{}.md", names[&p.id]), (text.trim_end().to_string() + "\n").into_bytes()));
    }
    for (id, mut front, text) in describer.sources() {
        front.push(("gedcom", id.into()));
        let name = &sources[id];
        let front: String = front.iter().map(|(key, value)| format!("{key}: {}\n", project::scalar(value))).collect();
        let text = format!("---\n{front}---\n\n{text}").trim_end().to_string() + "\n";
        files.push((format!("{SOURCES}/{name}.md"), text.into_bytes()));
    }
    let about = format!("# About this tree\n\n{}", describer.about());
    files.push((project::ABOUT.into(), (about.trim_end().to_string() + "\n").into_bytes()));
    Ok(files)
}

fn unpack(zip: &mut ZipArchive<Cursor<&[u8]>>, name: &str, budget: &mut u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let file = zip.by_name(name).map_err(|e| e.to_string())?;
    let size = file.take(*budget + 1).read_to_end(&mut out).map_err(|e| format!("Damaged .gdz archive: {e}"))? as u64;
    *budget = budget.checked_sub(size).ok_or(".gdz archive is too large")?;
    Ok(out)
}

/// Pictures and documents go to media/
fn unpack_media(
    records: &mut [Node],
    zip: &mut ZipArchive<Cursor<&[u8]>>,
    budget: &mut u64,
    files: &mut Files,
) -> Result<(), String> {
    fn each_file(n: &mut Node, visit: &mut impl FnMut(&mut Node)) {
        if n.tag == "FILE" {
            visit(n);
        }
        n.children.iter_mut().for_each(|c| each_file(c, visit));
    }
    let entries: HashSet<String> = zip.file_names().flatten().map(String::from).collect();
    let mut found: HashMap<String, String> = HashMap::new(); // entry -> path in the project
    let mut taken = HashSet::new();
    let v7 = gedcom::is_version_7(records);
    for record in records {
        each_file(record, &mut |n| {
            let Some(value) = &n.value else { return };
            let plain = percent_decode(value.trim_start_matches("file:").trim_start_matches('/'));
            let Some(entry) = [value, &plain].into_iter().find(|e| entries.contains(*e)) else { return };
            let path = Path::new(entry);
            let Some(stem) = path.file_stem().filter(|_| !entry.ends_with('/')) else { return };
            let ending = match project::ending(path) {
                none if none.is_empty() => none,
                ending => format!(".{}", file_name(&ending)),
            };
            let name = || format!("media/{}{ending}", unique(&file_name(&stem.to_string_lossy()), &mut taken));
            let path = found.entry(entry.clone()).or_insert_with(name);
            n.value = Some(if v7 { path.replace('%', "%25").replace(' ', "%20") } else { path.clone() });
            n.file = Some(path.clone());
        });
    }
    for (entry, path) in found {
        files.push((path, unpack(zip, &entry, budget)?));
    }
    Ok(())
}

pub fn percent_decode(text: &str) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new("%([0-9a-fA-F]{2})").unwrap());
    let mut out = Vec::new();
    let mut at = 0;
    for m in CODE.captures_iter(text) {
        let whole = m.get(0).unwrap();
        out.extend(&text.as_bytes()[at..whole.start()]);
        out.push(u8::from_str_radix(&m[1], 16).unwrap());
        at = whole.end();
    }
    out.extend(&text.as_bytes()[at..]);
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

pub fn portrait(p: &Person, g: &Gedcom) -> Option<String> {
    fn picture(n: &Node) -> Option<String> {
        n.file.clone().filter(|file| project::is_picture(file.as_ref())).or_else(|| n.children.iter().find_map(picture))
    }
    p.node.all("OBJE").find_map(|o| match &o.ptr {
        Some(id) => g.others.iter().find(|r| r.xref.as_ref() == Some(id)).and_then(picture),
        None => picture(o),
    })
}

// ---------- file names ----------

/// Adds a number if the name is taken. Windows and macOS do not tell upper from lower case.
pub fn unique(name: &str, taken: &mut HashSet<String>) -> String {
    let key = project::key(name); // only once, as many people can be unnamed
    let mut names = project::numbered(name).zip(project::numbered(&key));
    names.find(|(_, key)| !taken.contains(key) && taken.insert(key.clone())).unwrap().0
}

/// GEDCOM id -> file name without ".md". People of the same name are told apart by birth year.
pub fn file_names(persons: &[Person], taken: &mut HashSet<String>) -> HashMap<String, String> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{4}\b").unwrap());
    let mut count: HashMap<String, u32> = HashMap::new();
    for p in persons {
        *count.entry(project::key(&file_name(&p.name))).or_default() += 1;
    }
    let mut name = |p: &Person| {
        let name = file_name(&p.name);
        let year = p.birth_date.as_deref().and_then(|d| YEAR.find(d));
        match year {
            Some(year) if count[&project::key(&name)] > 1 => unique(&format!("{name} ({})", year.as_str()), taken),
            _ => unique(&name, taken),
        }
    };
    persons.iter().map(|p| (p.id.clone(), name(p))).collect()
}

/// The same for sources
pub fn source_names(g: &Gedcom, taken: &mut HashSet<String>) -> HashMap<String, String> {
    let sources = g.others.iter().filter(|r| r.tag == "SOUR");
    let mut name = |r: &Node| unique(&file_name(&describe::source_title(r)), taken);
    sources.filter_map(|r| Some((r.xref.clone()?, name(r)))).collect()
}

// ---------- front matter ----------

fn front_matter(p: &Person, g: &Gedcom, names: &HashMap<String, String>) -> String {
    let mut out = format!("---\nname: {}\n", project::scalar(&p.name));
    let mut field = |key: &str, value: &Option<String>| {
        if let Some(value) = value {
            out += &format!("{key}: {}\n", project::scalar(value));
        }
    };
    field("married_name", &p.married_name);
    field("sex", &p.sex);
    field("born", &p.birth_date);
    field("birthplace", &p.birth_place);
    field("died", &p.death_date);
    field("deathplace", &p.death_place);
    field("deceased", &(p.deceased && p.death_date.is_none()).then(|| "true".into()));
    field("photo", &portrait(p, g));

    let own = |f: &&gedcom::Family| Some(&f.id) == p.family.as_ref();
    let parents = g.families.iter().find(own).map(|f| f.partners()).unwrap_or_default();
    let families = g.families.iter().map(|f| f.partners()).filter(|f| f.contains(&p.id.as_str()));
    let mut partners: Vec<&str> = families.flatten().filter(|id| *id != p.id).collect();
    let mut seen = HashSet::new();
    partners.retain(|id| seen.insert(*id));
    for (key, ids) in [("parents", parents), ("partners", partners)] {
        let links = ids.iter().filter(|id| **id != p.id).map(|id| format!("  - \"[[{}]]\"\n", names[*id]));
        let links: String = links.collect();
        if !links.is_empty() {
            out += &format!("{key}:\n{links}");
        }
    }
    out + &format!("gedcom: {}\n---\n", project::scalar(&p.id))
}

/// Copies a file into media/, named after what it belongs to
pub fn add_file(dir: &Path, name: &str, source: &Path) -> Result<String, String> {
    let ext = source.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    add_file_as(&dir.join("media"), name, &ext, open(source)?).map(|name| format!("media/{name}"))
}

pub fn open(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|e| format!("Could not read {}: {e}", path.display()))
}

/// The same from anywhere into any folder. Returns the name, which gets a number if it is taken.
pub fn add_file_as(folder: &Path, name: &str, ext: &str, mut from: impl Read) -> Result<String, String> {
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    for name in project::numbered(name).map(|name| name + ext) {
        // never over an existing file
        match File::create_new(folder.join(&name)) {
            Ok(mut file) => {
                std::io::copy(&mut from, &mut file).map_err(|e| e.to_string())?;
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    unreachable!()
}
