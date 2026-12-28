//! Writes a tree as a GEDCOM file, for other programs. The records of the file that was imported are kept in
//! the project, and what the Markdown files say differently is changed in them. So whatever nobody touched goes
//! out as it came in. A text that was added becomes a note.

use crate::describe::Describer;
use crate::gedcom::{self, Gedcom, Node, clean, new_id};
use crate::import::{self, IMPORTED};
use crate::project::{self, ABOUT, Document, PEOPLE, PERSON_TEXTS, Project, SOURCE_TEXTS, SOURCES};
use crate::{dates, note, research};
use regex::{Captures, Regex};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// What was chosen in the window
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Choices {
    /// One .gdz file instead of a .ged file
    pub archive: bool,
    /// Pictures and documents too
    pub media: bool,
    pub hide_living: bool,
}

#[derive(Debug)]
pub struct Done {
    /// The file, or the folder of a .ged file and its media
    pub path: PathBuf,
    /// The import is not in the project any more, so its details went out as notes
    pub incomplete: bool,
}

/// Writes a new file or folder, named after the tree, into a folder
pub fn export(dir: &Path, folder: &Path, choices: Choices) -> Result<Done, String> {
    let (records, incomplete) = tree(dir, choices.hide_living)?;
    let mut media = Vec::new();
    if choices.media {
        records.iter().for_each(|r| files(r, &mut media));
        media.sort();
        media.dedup();
    }
    let text = gedcom::write(&records);
    let name = dir.file_name().map(|name| project::file_name(&name.to_string_lossy())).unwrap_or("Tree".into());
    let ending = match choices {
        Choices { archive: true, .. } => ".gdz",
        _ if media.is_empty() => ".ged",
        _ => "",
    };
    // never over something else
    let path = project::numbered(&name).map(|name| folder.join(name + ending)).find(|path| !path.exists()).unwrap();
    if choices.archive {
        project::write(&path, pack(dir, &text, &media)?)?;
    } else if media.is_empty() {
        project::write(&path, text)?;
    } else {
        fs::create_dir(&path).map_err(|e| format!("Could not make {}: {e}", path.display()))?;
        let copied = copy(dir, &path, &media).and_then(|()| project::write(&path.join(name + ".ged"), text));
        copied.inspect_err(|_| drop(fs::remove_dir_all(&path)))?;
    }
    Ok(Done { path, incomplete })
}

/// Media keep their places next to the .ged file, as it names them from there
fn copy(dir: &Path, to: &Path, media: &[&str]) -> Result<(), String> {
    for name in media {
        let (from, to) = (project::attachment(dir, name).unwrap(), project::attachment(to, name).unwrap());
        fs::create_dir_all(to.parent().unwrap())
            .and_then(|()| fs::copy(&from, &to))
            .map_err(|e| format!("Could not copy {}: {e}", from.display()))?;
    }
    Ok(())
}

/// Whoever may be alive stays as "Living", so that the others stay connected. Nothing else about them does.
fn hide_living(records: &mut Vec<Node>, people: &[(String, project::Person)]) {
    fn pointers(n: &Node, out: &mut HashSet<String>) {
        out.extend(n.ptr.clone());
        n.children.iter().for_each(|c| pointers(c, out));
    }
    fn clear(n: &mut Node, names: &[String]) {
        let hide = |text: &str| research::without_names(text, names.iter().map(String::as_str));
        if n.file.as_ref().is_some_and(|file| hide(file) != *file) {
            n.file = None;
        }
        n.value = n.value.take().map(|value| hide(&value));
        n.children.iter_mut().for_each(|c| clear(c, names));
    }
    let ids: HashSet<&str> = people.iter().map(|(id, _)| id.as_str()).collect();
    let names: Vec<String> = people
        .iter()
        .flat_map(|(_, p)| {
            let given = p.name.rsplit_once(' ').map_or("", |(given, _)| given);
            let married = p.married_name.as_ref().map(|married| format!("{given} {married}"));
            [Some(p.id.clone()), Some(p.name.clone()), married].into_iter().flatten()
        })
        .collect();
    let mut used = HashSet::new();
    records.iter().for_each(|r| pointers(r, &mut used));
    for r in records.iter_mut() {
        let is_hidden = |id: &Option<String>| id.as_deref().is_some_and(|id| ids.contains(id));
        let bare = |tags: &[&str], r: &mut Node| {
            r.children.retain(|c| tags.contains(&c.tag.as_str()));
            r.children.iter_mut().for_each(|c| c.children.clear());
        };
        match r.tag.as_str() {
            "INDI" if is_hidden(&r.xref) => {
                bare(&["SEX", "FAMS", "FAMC"], r);
                r.children.insert(0, Node::new("NAME", "Living"));
            }
            "FAM" if r.children.iter().any(|c| ["HUSB", "WIFE"].contains(&c.tag.as_str()) && is_hidden(&c.ptr)) => {
                bare(&MEMBERS, r);
            }
            // who made the file, and what it was called
            "SUBM" => r.children = vec![Node::new("NAME", "Unknown")],
            "HEAD" => r.children.retain(|c| !(c.tag == "FILE" || c.tag.starts_with('_'))),
            _ => {}
        }
        clear(r, &names);
    }
    // pictures, notes and sources that only they had
    loop {
        let mut left = HashSet::new();
        records.iter().for_each(|r| pointers(r, &mut left));
        let before = records.len();
        records.retain(|r| {
            r.xref
                .as_ref()
                .is_none_or(|id| ["INDI", "FAM"].contains(&r.tag.as_str()) || left.contains(id) || !used.contains(id))
        });
        if records.len() == before {
            return;
        }
    }
}

fn files<'a>(n: &'a Node, out: &mut Vec<&'a str>) {
    out.extend(n.file.as_deref());
    n.children.iter().for_each(|c| files(c, out));
}

fn pack(dir: &Path, text: &str, media: &[&str]) -> Result<Vec<u8>, String> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let failed = |e: zip::result::ZipError| format!("Could not make the archive: {e}");
    let mut add = |name: &str, content: &[u8]| {
        zip.start_file(name, SimpleFileOptions::default()).map_err(failed)?;
        zip.write_all(content).map_err(|e| failed(e.into()))
    };
    add("gedcom.ged", text.as_bytes())?;
    for name in media {
        let path = project::attachment(dir, name).unwrap();
        add(name, &fs::read(&path).map_err(|e| format!("Could not read {}: {e}", path.display()))?)?;
    }
    Ok(zip.finish().map_err(failed)?.into_inner())
}

/// The records of a tree. True if the imported file is missing though there was one.
fn tree(dir: &Path, without_living: bool) -> Result<(Vec<Node>, bool), String> {
    let project = project::open(dir)?;
    let (people, sources) = (project::documents(dir, PEOPLE)?, project::documents(dir, SOURCES)?);
    if people.len() != project.people.len() {
        return Err("The files have just changed. Try again.".into());
    }
    let imported = match fs::read(dir.join(IMPORTED)) {
        Ok(bytes) => gedcom::records(&gedcom::decode(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("Could not read {IMPORTED}: {e}")),
    };
    let incomplete = imported.is_empty() && people.iter().any(|d| d.property("gedcom").is_some());
    let mut export = Export::new(dir, imported, &people, &sources);
    export.relate(&project);
    for (i, document) in people.iter().enumerate() {
        export.person(i, &project.people[i], document);
    }
    export.sources(&sources);
    export.texts(&project, &people, &sources);
    if without_living {
        let living: HashSet<&str> =
            research::may_be_alive(&project.people).iter().map(|(p, _)| p.id.as_str()).collect();
        let people = export.people.iter().cloned().zip(project.people.iter().cloned());
        let living: Vec<_> = people.filter(|(_, p)| living.contains(p.id.as_str())).collect();
        hide_living(&mut export.records, &living);
    }
    Ok((export.records, incomplete))
}

struct Export<'a> {
    dir: &'a Path,
    records: Vec<Node>,
    v7: bool,
    used: HashSet<String>,
    /// GEDCOM ids, in the order of the files
    people: Vec<String>,
    sources: Vec<String>,
    /// What the records said before anything was changed in them
    before: Gedcom,
}

/// Which record each file belongs to. Files without one get an empty record.
fn pair(records: &mut Vec<Node>, tag: &str, files: &[Document], names: &HashMap<String, String>) -> Vec<String> {
    let mut used = gedcom::ids(records);
    let mut free: HashSet<String> = records.iter().filter(|r| r.tag == tag).filter_map(|r| r.xref.clone()).collect();
    // trees that were imported before there was a property for it are told by their names
    let named = files.iter().all(|d| d.property("gedcom").is_none());
    let by_name: HashMap<String, &String> = names.iter().map(|(id, name)| (project::key(name), id)).collect();
    let mut pair = |d: &Document| {
        let known = if named { by_name.get(&project::key(&d.id)).map(|id| id.as_str()) } else { d.property("gedcom") };
        known.and_then(|id| free.take(id)).unwrap_or_else(|| {
            let id = new_id(&tag[..1], &mut used);
            records.push(Node { xref: Some(id.clone()), ..Node::new(tag, "") });
            id
        })
    };
    let ids = files.iter().map(&mut pair).collect();
    // their files were removed
    drop_records(records, free);
    ids
}

/// Takes records out, everything that points to them, and families in which nobody is left
fn drop_records(records: &mut Vec<Node>, mut gone: HashSet<String>) {
    fn unlink(n: &mut Node, gone: &HashSet<String>) {
        n.children.retain(|c| !c.ptr.as_ref().is_some_and(|ptr| gone.contains(ptr)));
        n.children.iter_mut().for_each(|c| unlink(c, gone));
    }
    while !gone.is_empty() {
        let mut empty = HashSet::new();
        records.retain(|r| !r.xref.as_ref().is_some_and(|id| gone.contains(id)));
        for r in records.iter_mut() {
            let was_empty = !has_members(r);
            unlink(r, &gone);
            if r.tag == "FAM" && !was_empty && !has_members(r) {
                empty.extend(r.xref.clone());
            }
        }
        gone = empty;
    }
}

const MEMBERS: [&str; 4] = ["HUSB", "WIFE", "CHIL", "CHLD"];

fn has_members(family: &Node) -> bool {
    family.children.iter().any(|c| MEMBERS.contains(&c.tag.as_str()))
}

impl<'a> Export<'a> {
    fn new(dir: &'a Path, mut records: Vec<Node>, people: &[Document], sources: &[Document]) -> Self {
        let original = gedcom::read(records.clone());
        let mut taken = HashSet::new();
        let person_names = import::file_names(&original.persons, &mut taken);
        let source_names = import::source_names(&original, &mut taken);
        if records.first().is_none_or(|r| r.tag != "HEAD") {
            let program = Node::new("SOUR", "HEARTWOOD").with(Node::new("VERS", env!("CARGO_PKG_VERSION")));
            let format =
                Node::new("GEDC", "").with(Node::new("VERS", "5.5.1")).with(Node::new("FORM", "LINEAGE-LINKED"));
            let id = new_id("U", &mut gedcom::ids(&records));
            let head = Node::new("HEAD", "").with(program).with(Node::link("SUBM", &id)).with(format);
            records.insert(0, head.with(Node::new("CHAR", "UTF-8")));
            // whoever hands the file on: the format wants one
            records.push(Node { xref: Some(id), ..Node::new("SUBM", "") }.with(Node::new("NAME", "Unknown")));
        }
        let people = pair(&mut records, "INDI", people, &person_names);
        let sources = pair(&mut records, "SOUR", sources, &source_names);
        records.iter_mut().for_each(|r| find_files(r, dir));
        let (v7, used) = (gedcom::is_version_7(&records), gedcom::ids(&records));
        let before = gedcom::read(records.clone());
        Export { dir, records, v7, used, people, sources, before }
    }

    fn record(&mut self, id: &str) -> &mut Node {
        self.records.iter_mut().find(|r| r.xref.as_deref() == Some(id)).unwrap()
    }

    fn add(&mut self, prefix: &str, record: Node) -> String {
        let id = new_id(prefix, &mut self.used);
        self.records.push(Node { xref: Some(id.clone()), ..record });
        id
    }

    // ---------- who is related to whom ----------

    /// Changes families where `parents` and `partners` say something else than the records
    fn relate(&mut self, project: &Project) {
        let place: HashMap<&str, usize> = self.people.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        let sorted = |mut ids: Vec<usize>| {
            ids.sort();
            ids.dedup();
            ids
        };
        let mut families: Vec<Family> = Vec::new();
        for f in &self.before.families {
            let own = |c: &&String| self.before.persons.iter().any(|p| p.id == **c && p.family.as_ref() == Some(&f.id));
            families.push(Family {
                id: f.id.clone(),
                partners: sorted(f.partners().iter().map(|id| place[id]).collect()),
                children: f.children.iter().filter(own).map(|c| place[c.as_str()]).collect(),
                childless: f.children.is_empty(),
            });
        }
        let people = &project.people;
        let parents: Vec<Vec<usize>> = people.iter().map(|p| sorted(p.parents.clone())).collect();
        let sex = |p: usize| people[p].sex.as_deref();

        for (child, wanted) in parents.iter().enumerate() {
            let own = families.iter().position(|f| f.children.contains(&child));
            if own.map_or(&vec![], |f| &families[f].partners) == wanted {
                continue;
            }
            let known = families.iter().position(|f| !wanted.is_empty() && f.partners == *wanted);
            // a parent who was not known before joins the family, if that is so for every child in it
            let grown = own.filter(|f| {
                let f = &families[*f];
                known.is_none()
                    && f.partners.iter().all(|p| wanted.contains(p))
                    && f.children.iter().all(|c| parents[*c] == *wanted)
            });
            if let Some(f) = grown {
                let new: Vec<usize> = wanted.iter().copied().filter(|p| !families[f].partners.contains(p)).collect();
                new.into_iter().for_each(|p| self.join(&families[f].id, p, sex(p)));
                families[f].partners = wanted.clone();
                continue;
            }
            let id = self.people[child].clone();
            if let Some(f) = known
                && self.record(&id).all("FAMC").any(|link| link.ptr.as_ref() == Some(&families[f].id))
            {
                continue; // among several families of a child, such as an adoption, another one was chosen
            }
            if let Some(f) = own {
                families[f].children.retain(|c| *c != child);
                let family = families[f].id.clone();
                self.record(&family).children.retain(|c| !(c.links_to("CHIL", &id) || c.links_to("CHLD", &id)));
                self.record(&id).children.retain(|c| !c.links_to("FAMC", &family));
                families[f].childless = families[f].children.is_empty()
                    && !self.record(&family).children.iter().any(|c| ["CHIL", "CHLD"].contains(&c.tag.as_str()));
                self.drop_if_bare(&family);
            }
            if wanted.is_empty() {
                continue;
            }
            let f = known.unwrap_or_else(|| {
                families.push(self.family(wanted, sex));
                families.len() - 1
            });
            families[f].children.push(child);
            families[f].childless = false;
            let family = families[f].id.clone();
            if !self.records.iter().any(|r| r.xref.as_ref() == Some(&family)) {
                self.records.push(Node { xref: Some(family.clone()), ..Node::new("FAM", "") });
                wanted.iter().for_each(|p| self.join(&family, *p, sex(*p)));
            }
            self.record(&family).children.push(Node::link("CHIL", &id));
            let mut link = Node::link("FAMC", &family);
            if self.record(&id).child("FAMC").is_some() {
                link = link.with(Node::new("PEDI", if self.v7 { "BIRTH" } else { "birth" })); // before the others
            }
            self.record(&id).children.push(link);
        }

        let mut couples: Vec<Vec<usize>> = Vec::new();
        for (i, p) in people.iter().enumerate() {
            couples.extend(p.partners.iter().map(|q| sorted(vec![i, *q])));
        }
        for couple in &couples {
            if !families.iter().any(|f| f.partners == *couple) {
                families.push(self.family(couple, sex));
            }
        }
        let apart = |f: &&Family| f.partners.len() == 2 && f.childless && !couples.contains(&f.partners);
        let apart = families.iter().filter(apart).map(|f| f.id.clone()).collect();
        drop_records(&mut self.records, apart);
    }

    fn family<'s>(&mut self, partners: &[usize], sex: impl Fn(usize) -> Option<&'s str>) -> Family {
        let id = self.add("F", Node::new("FAM", ""));
        partners.iter().for_each(|p| self.join(&id, *p, sex(*p)));
        Family { id, partners: partners.to_vec(), children: Vec::new(), childless: true }
    }

    fn join(&mut self, family: &str, person: usize, sex: Option<&str>) {
        let id = self.people[person].clone();
        let record = self.record(family);
        let (husband, wife) = (record.child("HUSB").is_some(), record.child("WIFE").is_some());
        // whoever is there already keeps the place, and two of the same sex get one each
        let tag = if husband || (sex == Some("F") && !wife) { "WIFE" } else { "HUSB" };
        record.children.push(Node::link(tag, &id));
        self.record(&id).children.push(Node::link("FAMS", family));
    }

    /// A family that lost its last child says nothing any more, unless there are two partners or events in it
    fn drop_if_bare(&mut self, family: &str) {
        let children = &self.record(family).children;
        if children.len() < 2 && children.iter().all(|c| ["HUSB", "WIFE"].contains(&c.tag.as_str())) {
            drop_records(&mut self.records, [family.to_string()].into());
        }
    }

    // ---------- properties ----------

    fn person(&mut self, i: usize, now: &project::Person, document: &Document) {
        let id = self.people[i].clone();
        let v7 = self.v7;
        let before = gedcom::read_person(id.clone(), self.record(&id).clone());
        let record = self.record(&id);
        if now.name != before.name {
            rename(record, &now.name, &before);
        }
        if now.married_name != before.married_name {
            set_married_name(record, now.married_name.as_deref(), &now.name, v7);
        }
        if now.sex != before.sex {
            record.children.retain(|c| c.tag != "SEX");
            record.children.extend(now.sex.as_deref().map(|sex| Node::new("SEX", sex)));
        }
        for (tag, part, now, before) in [
            ("BIRT", "DATE", &now.born, &before.birth_date),
            ("BIRT", "PLAC", &now.birthplace, &before.birth_place),
            ("DEAT", "DATE", &now.died, &before.death_date),
            ("DEAT", "PLAC", &now.deathplace, &before.death_place),
        ] {
            if now.as_deref().map(clean) != *before {
                let new =
                    now.as_deref().map(|text| if part == "DATE" { date(text, v7) } else { Node::new(part, text) });
                set_fact(record, tag, part, new);
            }
        }
        let has_died = |r: &Node| gedcom::read_person(String::new(), r.clone()).deceased;
        if now.deceased && !has_died(record) {
            record.children.retain(|c| c.tag != "DEAT");
            record.children.push(Node::new("DEAT", "Y"));
        } else if !now.deceased && before.deceased {
            record.children.retain(|c| c.tag != "DEAT");
        }

        let portrait = self.before.persons.iter().find(|p| p.id == id).and_then(|p| import::portrait(p, &self.before));
        if let Some(photo) = now.photo.as_ref().filter(|photo| Some(*photo) != portrait.as_ref()) {
            let link = self.media(photo);
            let children = &mut self.record(&id).children;
            let first = children.iter().position(|c| c.tag == "OBJE").unwrap_or(children.len());
            children.insert(first, link);
        }
        let own = own_properties(document, &PERSON_TEXTS);
        let facts = own.map(|(key, value)| Node::new("FACT", value).with(Node::new("TYPE", key)));
        self.record(&id).children.extend(facts);
    }

    /// A link to a new record of a picture or a document. A file in the project goes along.
    fn media(&mut self, path: &str) -> Node {
        let ending = project::ending(path.as_ref());
        let form = match ending.as_str() {
            _ if !self.v7 => ending,
            "jpg" | "jpeg" => "image/jpeg".into(),
            "png" | "gif" | "webp" => format!("image/{ending}"),
            "pdf" => "application/pdf".into(),
            _ => "application/octet-stream".into(),
        };
        let value = if self.v7 { path.replace('%', "%25").replace(' ', "%20") } else { path.to_string() };
        let mut file = Node::new("FILE", &value).with(Node::new("FORM", &form));
        let known =
            self.records.iter().find(|r| r.tag == "OBJE" && r.child("FILE").is_some_and(|f| f.value == file.value));
        if let Some(id) = known.and_then(|r| r.xref.clone()) {
            return Node::link("OBJE", &id);
        }
        find_files(&mut file, self.dir);
        let id = self.add("O", Node::new("OBJE", "").with(file));
        Node::link("OBJE", &id)
    }

    fn sources(&mut self, files: &[Document]) {
        let none = HashMap::new();
        let ids: HashMap<String, String> = self.sources.iter().map(|id| (id.clone(), String::new())).collect();
        let describer = Describer::new(&self.before, &none, &ids);
        let before: HashMap<String, Vec<(&str, String)>> =
            describer.sources().into_iter().map(|(id, front, _)| (id.to_string(), front)).collect();
        for (id, document) in self.sources.clone().iter().zip(files) {
            let title = document.property("title").filter(|title| !title.is_empty()).unwrap_or(&document.id);
            for (key, tag) in [("title", "TITL"), ("author", "AUTH"), ("published", "PUBL"), ("repository", "REPO")] {
                let now = if key == "title" { Some(title) } else { document.property(key) };
                let now = now.filter(|now| !now.is_empty());
                let before = before[id].iter().find(|(known, _)| *known == key).map(|(_, text)| text.as_str());
                if now == before {
                    continue;
                }
                let new =
                    now.map(|text| if key == "repository" { self.repository(text) } else { Node::new(tag, text) });
                put(&mut self.record(id).children, tag, before.is_some(), new);
            }
            if let Some(file) = document.property("file") {
                let link = self.media(file.trim_start_matches("[[").trim_end_matches("]]"));
                self.record(id).children.push(link);
            }
            let own: Vec<_> = own_properties(document, &SOURCE_TEXTS).collect();
            let url = document.property("url").filter(|url| !url.is_empty()).map(|url| ("Website", url));
            let notes = url.into_iter().chain(own).map(|(key, value)| Node::new("NOTE", &format!("{key}: {value}")));
            self.record(id).children.extend(notes);
        }
    }

    fn repository(&mut self, name: &str) -> Node {
        let known = self.records.iter().find(|r| r.tag == "REPO" && r.child("NAME").is_some_and(|n| n.text() == name));
        let id = known.and_then(|r| r.xref.clone());
        let id = id.unwrap_or_else(|| self.add("R", Node::new("REPO", "").with(Node::new("NAME", name))));
        Node::link("REPO", &id)
    }

    // ---------- texts ----------

    /// What the texts have beyond what an import would write for the records as they are now
    fn texts(&mut self, project: &Project, people: &[Document], sources: &[Document]) {
        let files = |ids: &[String], documents: &[Document]| -> HashMap<String, String> {
            ids.iter().cloned().zip(documents.iter().map(|d| d.id.clone())).collect()
        };
        let (person_files, source_files) = (files(&self.people, people), files(&self.sources, sources));
        let mut names: HashMap<String, &str> =
            project.sources.iter().map(|s| (project::key(&s.id), s.title.as_str())).collect();
        names.extend(project.people.iter().map(|p| (project::key(&p.id), p.name.as_str())));
        let now = gedcom::read(self.records.clone());
        let describer = Describer::new(&now, &person_files, &source_files);

        let mut texts: Vec<(&String, &str, String)> = Vec::new();
        for p in &now.persons {
            let i = self.people.iter().position(|id| *id == p.id).unwrap();
            texts.push((&self.people[i], &people[i].body, describer.person(p)));
        }
        for (id, _, text) in describer.sources() {
            let i = self.sources.iter().position(|known| known == id).unwrap();
            texts.push((&self.sources[i], &sources[i].body, text));
        }
        let source_ids: HashMap<String, &String> =
            sources.iter().map(|d| project::key(&d.id)).zip(&self.sources).collect();
        let mut new = Vec::new();
        for (id, body, known) in texts {
            let added = added(body, &known);
            let cited: Vec<&String> =
                project::linked(&added).filter_map(|link| source_ids.get(&project::key(&link)).copied()).collect();
            new.push((
                id.clone(),
                plain(&added, &names),
                cited.into_iter().cloned().collect::<Vec<_>>(),
                attached(&added),
            ));
        }
        let about = fs::read_to_string(self.dir.join(ABOUT)).unwrap_or_default();
        let about = added(&about.replace("\r\n", "\n"), &format!("# About this tree\n{}", describer.about()));
        let about = plain(&about, &names);

        for (id, text, cited, media) in new {
            let mut children = Vec::new();
            if !text.is_empty() {
                children.push(Node::new("NOTE", &text));
            }
            for source in cited.iter().filter(|source| **source != id) {
                if !cites(self.record(&id), source) && !children.iter().any(|c| c.links_to("SOUR", source)) {
                    children.push(Node::link("SOUR", source));
                }
            }
            for path in media {
                if project::attachment(self.dir, &path).is_some_and(|path| path.is_file()) {
                    let link = self.media(&path);
                    let known = |c: &Node| c.links_to("OBJE", link.ptr.as_ref().unwrap());
                    if !self.record(&id).children.iter().chain(&children).any(known) {
                        children.push(link);
                    }
                }
            }
            // a source can't cite another one
            children.retain(|c| c.tag != "SOUR" || self.people.contains(&id));
            self.record(&id).children.extend(children);
        }
        if !about.is_empty() {
            let head = &mut self.records[0].children;
            match head.iter_mut().find(|c| c.tag == "NOTE" && c.ptr.is_none()) {
                Some(note) => note.value = Some(format!("{}\n\n{about}", note.value.take().unwrap_or_default())),
                None => head.push(Node::new("NOTE", &about)),
            }
        }
    }
}

struct Family {
    id: String,
    /// Places in the list of people, sorted
    partners: Vec<usize>,
    /// Those who have their parents from this family
    children: Vec<usize>,
    /// Without adopted children too
    childless: bool,
}

/// Notes which media are files in the project
fn find_files(n: &mut Node, dir: &Path) {
    if let ("FILE", Some(value)) = (n.tag.as_str(), &n.value) {
        let names = [value.clone(), import::percent_decode(value)];
        n.file = names.into_iter().find(|name| project::attachment(dir, name).is_some_and(|path| path.is_file()));
    }
    n.children.iter_mut().for_each(|c| find_files(c, dir));
}

fn cites(n: &Node, source: &str) -> bool {
    n.children.iter().any(|c| c.links_to("SOUR", source) || cites(c, source))
}

/// Properties that the app does not show
fn own_properties<'d>(document: &'d Document, known: &'d [&str]) -> impl Iterator<Item = (&'d str, &'d str)> {
    let properties = document.properties.iter().map(|(key, value)| (key.as_str(), value.as_str()));
    let checked = |key: &str| key == "verified"; // no other program has a badge for it
    properties.filter(move |(key, value)| {
        !value.is_empty() && (checked(key) || !known.contains(key) && !["parents", "partners", "gedcom"].contains(key))
    })
}

/// Replaces the first line with a tag, or adds one
fn put(children: &mut Vec<Node>, tag: &str, replace: bool, new: Option<Node>) {
    let old = children.iter().position(|c| c.tag == tag).filter(|_| replace);
    match (old, new) {
        (Some(at), Some(new)) => children[at] = new,
        (Some(at), None) => drop(children.remove(at)),
        (None, Some(new)) => children.push(new),
        (None, None) => {}
    }
}

fn rename(record: &mut Node, name: &str, before: &gedcom::Person) {
    let old = record.children.iter().position(|c| c.tag == "NAME");
    if name.is_empty() {
        old.map(|at| record.children.remove(at));
        return;
    }
    // the surname is what it was, or the last word
    let surname = old.map(|at| gedcom::read_name(&record.children[at])[1].clone()).filter(|s| !s.is_empty());
    let surname = surname.filter(|surname| before.name.ends_with(surname.as_str()));
    let known = surname.and_then(|s| Some((name.strip_suffix(s.as_str())?.to_string(), s)));
    let (given, surname) = known.unwrap_or_else(|| match name.rsplit_once(' ') {
        Some((given, surname)) => (format!("{given} "), surname.to_string()),
        None => (name.to_string(), String::new()),
    });
    let value = if surname.is_empty() { given } else { format!("{given}/{surname}/") };
    match old {
        Some(at) => {
            let old = &mut record.children[at];
            old.value = Some(value);
            old.children.retain(|c| !["GIVN", "SURN", "SPFX", "FONE", "ROMN", "TRAN"].contains(&c.tag.as_str()));
        }
        None => record.children.insert(0, Node::new("NAME", &value)),
    }
}

fn set_married_name(record: &mut Node, married: Option<&str>, name: &str, v7: bool) {
    let is_married =
        |c: &Node| c.tag == "NAME" && c.child("TYPE").is_some_and(|t| t.text().eq_ignore_ascii_case("married"));
    record.children.retain(|c| c.tag != "_MARNM");
    record.children.iter_mut().filter(|c| c.tag == "NAME").for_each(|c| c.children.retain(|c| c.tag != "_MARNM"));
    let first = record.children.iter().position(|c| c.tag == "NAME");
    let mut at = 0..;
    record.children.retain(|c| at.next() == first || !is_married(c));
    let Some(married) = married else { return };
    if first.is_none() {
        record.children.insert(0, Node::new("NAME", name)); // the first name is never the married one
    }
    let kind = Node::new("TYPE", if v7 { "MARRIED" } else { "married" });
    let given = name.rsplit_once(' ').map_or("", |(given, _)| given);
    let after = record.children.iter().position(|c| c.tag == "NAME").unwrap() + 1;
    record.children.insert(after, Node::new("NAME", &format!("{given} /{married}/")).with(kind));
}

/// The date or the place of a birth or a death. What was said about the old one goes with it.
fn set_fact(record: &mut Node, tag: &str, part: &str, new: Option<Node>) {
    let has_part = |c: &Node| c.tag == tag && c.child(part).is_some_and(|c| !c.text().is_empty());
    let known = record.children.iter().position(has_part);
    let at = known.or_else(|| record.children.iter().position(|c| c.tag == tag)).unwrap_or_else(|| {
        record.children.push(Node::new(tag, ""));
        record.children.len() - 1
    });
    let event = &mut record.children[at];
    if new.is_some() {
        event.value = None; // "N", it did not happen, or "Y" without details
    }
    put(&mut event.children, part, true, new);
    if tag == "DEAT" && event.children.is_empty() {
        event.value = Some("Y".into());
    }
    if tag == "BIRT" && event.children.is_empty() {
        record.children.remove(at);
    }
}

fn date(text: &str, v7: bool) -> Node {
    match dates::gedcom(text) {
        Some(date) => Node::new("DATE", &date),
        None if v7 => Node::new("DATE", "").with(Node::new("PHRASE", text)),
        None => Node::new("DATE", &format!("({text})")),
    }
}

/// The lines of a text that are not in another one, with the headings and list items they stand under
fn added(text: &str, known: &str) -> String {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for line in known.lines() {
        *left.entry(line.trim()).or_default() += 1;
    }
    let mut above: Vec<(usize, &str)> = Vec::new(); // known lines over this one that are not written yet
    let mut out = String::new();
    let mut gap = false;
    for line in text.lines() {
        let words = line.trim();
        if words.is_empty() {
            gap = true;
            continue;
        }
        let heading = line.starts_with('#');
        let depth = if heading { 0 } else { 1 + line.len() - line.trim_start().len() };
        above.retain(|(over, _)| *over < depth);
        let is_known = left.get_mut(words).filter(|n| **n > 0).map(|n| *n -= 1).is_some();
        // these say nothing by themselves
        if is_known || words == "## Notes" || words == "# About this tree" {
            if heading && !is_known {
                gap = true;
            } else if heading || words.starts_with("- ") {
                above.push((depth, line));
            }
            continue;
        }
        for (depth, line) in above.drain(..).filter(|(_, line)| *line != "## Notes") {
            out += if depth == 0 && !out.is_empty() { "\n" } else { "" };
            out += &format!("{line}\n");
            gap = false;
        }
        out += if (gap || heading) && !out.is_empty() { "\n" } else { "" };
        out += &format!("{line}\n");
        gap = false;
    }
    out
}

/// Files in the project that a text shows or links to
fn attached(text: &str) -> Vec<String> {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]\(<?([^()<>\n]+)>?\)").unwrap());
    let text = note::standard(text);
    let names = LINK.captures_iter(&text).map(|link| import::percent_decode(&link[1]));
    names.map(|name| name.trim_start_matches("../").trim_start_matches("./").to_string()).collect()
}

/// A text for programs that don't know Markdown
fn plain(text: &str, names: &HashMap<String, &str>) -> String {
    static MARKS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?m)\\([[:punct:]])|\*\*|^#+ +(.+)$|<(https?://[^<>\s]+)>|\[\[([^\[\]|\n]+)(?:\|([^\[\]\n]*))?\]\]|!?\[([^\[\]\n]*)\]\(<?([^()<>\n]+)>?\)",
        )
        .unwrap()
    });
    let text = MARKS.replace_all(text, |m: &Captures| {
        let part = |i| m.get(i).map(|m| m.as_str());
        if let Some(text) = part(1).or(part(3)) {
            return text.to_string();
        }
        if let Some(heading) = part(2) {
            return format!("{heading}:");
        }
        if let Some(link) = part(4) {
            let name = names.get(&project::key(project::link_target(link))).filter(|name| !name.is_empty());
            return match (part(5), name) {
                (Some(text), None) => format!("{text} ({link})"), // a file, which a reader has to find
                (Some(text), Some(_)) => text.to_string(),
                (None, name) => name.map_or(link, |name| name).to_string(),
            };
        }
        match (part(6), part(7)) {
            (Some(""), Some(link)) => link.to_string(),
            (Some(text), Some(link)) => format!("{text} ({link})"),
            _ => String::new(),
        }
    });
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Choices = Choices { archive: false, media: false, hide_living: false };

    fn data(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
    }

    /// Every line with the ones above it, as the order of the lines in a record means little
    fn lines(records: &[Node]) -> Vec<String> {
        fn walk(n: &Node, above: &str, out: &mut Vec<String>) {
            let value = n.ptr.as_ref().map(|ptr| format!("@{ptr}@")).or(n.value.clone()).unwrap_or_default();
            let line = format!("{above}/{} {value}", n.tag);
            n.children.iter().for_each(|c| walk(c, &line, out));
            out.push(line);
        }
        let mut out = Vec::new();
        records.iter().for_each(|r| walk(r, r.xref.as_deref().unwrap_or_default(), &mut out));
        out.sort();
        out
    }

    /// What is only in the first and what is only in the second
    fn compare(before: &[Node], after: &[Node]) -> (Vec<String>, Vec<String>) {
        let (before, after) = (lines(before), lines(after));
        let without = |all: &[String], others: &[String]| {
            let mut left: HashMap<&str, usize> = HashMap::new();
            others.iter().for_each(|line| *left.entry(line).or_default() += 1);
            let mut is_new =
                |line: &&String| left.get_mut(line.as_str()).filter(|n| **n > 0).map(|n| *n -= 1).is_none();
            all.iter().filter(&mut is_new).cloned().collect()
        };
        (without(&before, &after), without(&after, &before))
    }

    struct Tree(tempfile::TempDir);

    impl Tree {
        fn new(file: &Path) -> Self {
            let dir = tempfile::tempdir().unwrap();
            import::import(dir.path(), file).unwrap();
            Tree(dir)
        }
        fn edit(&self, file: &str, from: &str, to: &str) {
            let path = self.0.path().join(file);
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains(from), "{text}");
            fs::write(path, text.replacen(from, to, 1)).unwrap();
        }
        fn export(&self) -> Vec<Node> {
            let out = tempfile::tempdir().unwrap();
            let file = export(self.0.path(), out.path(), PLAIN).unwrap().path;
            gedcom::parse_tree(&fs::read_to_string(file).unwrap())
        }
        /// What an export has more and less than the imported file
        fn changes(&self) -> (Vec<String>, Vec<String>) {
            let before = gedcom::parse_tree(&fs::read_to_string(self.0.path().join(IMPORTED)).unwrap());
            compare(&before, &self.export())
        }
        /// The tree of an export of this tree is the same
        fn comes_back(&self) -> Tree {
            let out = tempfile::tempdir().unwrap();
            let file = export(self.0.path(), out.path(), PLAIN).unwrap().path;
            let again = Tree::new(&file);
            let facts = |tree: &Tree| {
                let project = project::open(tree.0.path()).unwrap();
                let id = |p: &usize| project.people[*p].name.clone();
                let mut facts: Vec<_> = project
                    .people
                    .iter()
                    .map(|p| {
                        let place = project.people.iter().position(|q| q.id == p.id).unwrap();
                        // one of a couple has to list the other, and parents of a child are one anyway
                        let is_partner = |q: &&project::Person| {
                            q.partners.contains(&place)
                                || p.partners.iter().any(|i| project.people[*i].id == q.id)
                                || project.people.iter().any(|c| {
                                    c.parents.contains(&place)
                                        && c.parents.iter().any(|i| project.people[*i].id == q.id)
                                })
                        };
                        let partners = project.people.iter().filter(|q| q.id != p.id).filter(is_partner);
                        let mut relatives =
                            [p.parents.iter().map(id).collect::<Vec<_>>(), partners.map(|q| q.name.clone()).collect()];
                        relatives.iter_mut().for_each(|r| r.sort());
                        let person = project::Person {
                            id: String::new(),
                            verified: false,
                            photo: None,
                            parents: Vec::new(),
                            partners: Vec::new(),
                            ..p.clone()
                        };
                        format!("{person:?} {relatives:?}")
                    })
                    .collect();
                facts.sort();
                facts
            };
            assert_eq!(facts(self), facts(&again));
            again
        }
    }

    fn assert_changes(tree: &Tree, less: &[&str], more: &[&str]) {
        let (gone, new) = tree.changes();
        assert_eq!(
            (gone, new),
            (less.iter().map(|s| s.to_string()).collect(), more.iter().map(|s| s.to_string()).collect())
        );
    }

    #[test]
    fn what_nobody_touched_goes_out_as_it_came_in() {
        for name in ["oakley.ged", "maximal551.ged", "maximal70.ged"] {
            let tree = Tree::new(&data(name));
            let original = gedcom::parse_tree(&gedcom::decode(&fs::read(data(name)).unwrap()));
            let (gone, new) = compare(&original, &tree.export());
            let is_email = |line: &String| ["/EMAIL ", "/EMAI ", "/_EMAIL "].iter().any(|tag| line.contains(tag));
            let gone: Vec<_> = gone.into_iter().filter(|line| !is_email(line) && !line.contains("/CHAR ")).collect();
            // someone without an id gets one
            let (nameless, gone): (Vec<_>, Vec<_>) = gone.into_iter().partition(|line| line.starts_with("/INDI"));
            let nameless = nameless.len();
            // a residence with nothing but an email address goes too
            assert!(gone.iter().all(|line| line.ends_with("/RESI ")), "{name}: {gone:#?}");
            let new: Vec<_> = new.into_iter().filter(|line| !line.ends_with("/CHAR UTF-8")).collect();
            assert_eq!(new.len(), nameless, "{name}: {new:#?}");
            assert_changes(&tree, &[], &[]);
            assert_changes(&tree.comes_back(), &[], &[]);
        }
    }

    /// For a file that can't be in the repository: HEARTWOOD_GEDCOM=file cargo test compare_a_file -- --ignored --nocapture
    #[test]
    #[ignore = "needs a file"]
    fn compare_a_file() {
        let file = PathBuf::from(std::env::var_os("HEARTWOOD_GEDCOM").unwrap());
        let original = gedcom::parse_tree(&gedcom::decode(&fs::read(&file).unwrap()));
        let tree = Tree::new(&file);
        let exported = tree.export();
        if let Some(to) = std::env::var_os("HEARTWOOD_EXPORT") {
            fs::write(to, gedcom::write(&exported)).unwrap();
        }
        let (gone, new) = compare(&original, &exported);
        println!("{} lines in the original, {} in the export", lines(&original).len(), lines(&exported).len());
        println!("only in the original: {gone:#?}\nonly in the export: {new:#?}");
        tree.comes_back();
    }

    #[test]
    fn changed_properties() {
        let tree = Tree::new(&data("oakley.ged"));
        tree.edit(
            "people/Rose Oakley.md",
            "born: 4 MAY 1985\n",
            "born: 1985-05-06\ntags: [a, b]\nverified: 2026-12-28\n",
        );
        tree.edit("people/Rose Oakley.md", "name: Rose Oakley", "name: Rose Ann Oakley");
        tree.edit("people/Martin Oakley.md", "born: 19 SEP 1952\n", "born: after the war\ndied: 2001\n");
        tree.edit("people/Helen Reed.md", "married_name: Oakley\n", "");
        assert_changes(
            &tree,
            &[
                "I1/INDI /BIRT /DATE 4 MAY 1985",
                "I1/INDI /NAME Rose /Oakley/",
                "I1/INDI /NAME Rose /Oakley//GIVN Rose",
                "I1/INDI /NAME Rose /Oakley//SURN Oakley",
                "I2/INDI /BIRT /DATE 19 SEP 1952",
                "I3/INDI /NAME Helen /Reed//_MARNM Oakley",
            ],
            &[
                "I1/INDI /BIRT /DATE 6 MAY 1985",
                "I1/INDI /FACT 2026-12-28",
                "I1/INDI /FACT 2026-12-28/TYPE verified",
                "I1/INDI /FACT a, b",
                "I1/INDI /FACT a, b/TYPE tags",
                "I1/INDI /NAME Rose Ann /Oakley/",
                "I2/INDI /BIRT /DATE (after the war)",
                "I2/INDI /DEAT ",
                "I2/INDI /DEAT /DATE 2001",
            ],
        );
    }

    #[test]
    fn changed_relatives() {
        let tree = Tree::new(&data("oakley.ged"));
        let dir = tree.0.path();
        // removed with the relations to them
        project::remove(dir, PEOPLE, "Walter Marsh").unwrap();
        // no longer a couple, and nobody is their child
        project::remove(dir, PEOPLE, "Clara Oakley").unwrap();
        project::link(dir, "Thomas Oakley (1921)", "partners", "Vera Holt", false).unwrap();
        project::link(dir, "Vera Holt", "partners", "Thomas Oakley (1921)", false).unwrap();
        // a new couple with a child of only one of them, and a parent of someone who had none
        for name in ["Ann Lee", "Bob Lee", "Cid Lee"] {
            project::create(dir, PEOPLE, name).unwrap();
        }
        project::link(dir, "Ann Lee", "partners", "Bob Lee", true).unwrap();
        project::link(dir, "Cid Lee", "parents", "Ann Lee", true).unwrap();
        project::link(dir, "Vera Holt", "parents", "Ann Lee", true).unwrap();
        // another mother for one of several children
        project::link(dir, "Rose Oakley", "parents", "Helen Reed", false).unwrap();
        project::link(dir, "Rose Oakley", "parents", "Vera Holt", true).unwrap();
        // a file with a new name
        fs::rename(dir.join("people/Lucy Penn.md"), dir.join("people/Lucy.md")).unwrap();
        for person in ["Helen Reed", "George Reed"] {
            let path = dir.join(format!("people/{person}.md"));
            fs::write(&path, fs::read_to_string(&path).unwrap().replace("[[Lucy Penn]]", "[[Lucy]]")).unwrap();
        }
        let again = tree.comes_back();
        assert_changes(&again, &[], &[]);
        let records = tree.export();
        let has = |id: &str| records.iter().any(|r| r.xref.as_deref() == Some(id));
        assert!(has("I10") && !has("I11") && !has("F4") && has("F5"));
        let text = gedcom::write(&records);
        assert!(!text.contains("@I11@") && !text.contains("@F4@"), "nothing points nowhere");
    }

    #[test]
    fn a_parent_joins_the_family() {
        let tree = Tree::new(&data("oakley.ged"));
        let dir = tree.0.path();
        project::remove(dir, PEOPLE, "Unknown").unwrap();
        project::create(dir, PEOPLE, "Ada Holm").unwrap();
        project::link(dir, "Edith Marsh", "parents", "Ada Holm", true).unwrap();
        let (_, new) = tree.changes();
        let new: Vec<_> = new.iter().filter(|line| !line.contains("/NAME ") && !line.ends_with("/INDI ")).collect();
        assert_eq!(new.len(), 2, "one family with one more partner: {new:?}");
        assert!(new[0].starts_with("F5/FAM /HUSB") || new[0].starts_with("F5/FAM /WIFE"), "{new:?}");
        tree.comes_back();
    }

    #[test]
    fn added_texts_become_notes() {
        let tree = Tree::new(&data("oakley.ged"));
        let dir = tree.0.path();
        fs::create_dir(dir.join("media")).unwrap();
        fs::write(dir.join("media/page 1.jpg"), "picture").unwrap();
        let source = project::create(dir, SOURCES, "Hull register").unwrap();
        let changes = vec![
            ("title", Some("Hull: register".to_string())),
            ("repository", Some("Hull archive".into())),
            ("url", Some("https://example.org/hull".into())),
        ];
        project::save(&project::file(dir, SOURCES, &source).unwrap(), &changes, Some("Faded *ink*.")).unwrap();
        let vera = project::file(dir, PEOPLE, "Vera Holt").unwrap();
        let line = "Born: [[Hull register]], p. 3, [[media/page 1.jpg|scan]]".to_string();
        project::add_lines(&vera, project::EVIDENCE, &[line]).unwrap();
        project::save(&vera, &vec![("photo", Some("media/page 1.jpg".into()))], None).unwrap();
        tree.edit("people/Thomas Oakley (1921).md", "Remembered", "Told by [[Vera Holt|her]].\n\nRemembered");
        fs::write(dir.join(ABOUT), fs::read_to_string(dir.join(ABOUT)).unwrap() + "\nFor **everyone**\n").unwrap();

        let (gone, new) = tree.changes();
        assert_eq!(gone, Vec::<String>::new());
        let text = new.join("\n");
        for line in [
            "I6/INDI /NOTE Evidence:\n\n- Born: Hull: register, p. 3, scan (media/page 1.jpg)",
            "/TITL Hull: register",
            "/NAME Hull archive",
            "/NOTE Website: https://example.org/hull",
            "/NOTE Faded *ink*.",
            "/FILE media/page 1.jpg",
            "I4/INDI /NOTE Told by her.",
            "/HEAD /NOTE File header:\nFor everyone",
        ] {
            assert!(text.contains(line), "{line}\n---\n{text}");
        }
        assert_eq!(new.iter().filter(|line| line.contains("I6/INDI /SOUR @")).count(), 1);
        assert_eq!(new.iter().filter(|line| line.contains("I6/INDI /OBJE @")).count(), 1, "{text}");

        // an archive takes the picture along
        let out = tempfile::tempdir().unwrap();
        let archive = export(dir, out.path(), Choices { archive: true, media: true, ..PLAIN }).unwrap().path;
        let again = Tree::new(&archive);
        assert_eq!(fs::read(again.0.path().join("media/page 1.jpg")).unwrap(), b"picture");
        assert!(
            fs::read_to_string(again.0.path().join("people/Vera Holt.md")).unwrap().contains("photo: media/page 1.jpg")
        );
        assert_changes(&again, &[], &[]);
    }

    #[test]
    fn a_tree_that_was_never_imported() {
        let tree = Tree::new(&data("oakley.ged"));
        fs::remove_file(tree.0.path().join(IMPORTED)).unwrap();
        let out = tempfile::tempdir().unwrap();
        assert!(export(tree.0.path(), out.path(), PLAIN).unwrap().incomplete);
        let again = tree.comes_back();
        let thomas = fs::read_to_string(again.0.path().join("people/Thomas Oakley (1921).md")).unwrap();
        assert!(thomas.contains("Occupation: Clockmaker, from 1946 to 1980"), "{thomas}");
        // imported before there was a property that tells the records
        let tree = Tree::new(&data("oakley.ged"));
        for file in
            tree.0.path().join(PEOPLE).read_dir().unwrap().chain(tree.0.path().join(SOURCES).read_dir().unwrap())
        {
            let path = file.unwrap().path();
            let text = fs::read_to_string(&path).unwrap();
            let lines = text.split_inclusive('\n').filter(|line| !line.starts_with("gedcom: "));
            fs::write(&path, lines.collect::<String>()).unwrap();
        }
        assert_changes(&tree, &[], &[]);
    }

    #[test]
    fn a_file_that_cannot_be_read_stops_it() {
        let tree = Tree::new(&data("oakley.ged"));
        fs::write(tree.0.path().join("people/Vera Holt.md"), "---\nname: [\n---\n").unwrap();
        let out = tempfile::tempdir().unwrap();
        assert!(export(tree.0.path(), out.path(), PLAIN).unwrap_err().contains("Vera Holt.md"));
        assert_eq!(out.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn long_lines_and_at_signs() {
        let long = "word ".repeat(100) + &"@é".repeat(300);
        for version in ["5.5.1", "7.0"] {
            let texts = [long.as_str(), "@me and a@b.c", "@#DJULIAN@ 1 JAN 1700", " two\n\n lines ", "@ID@", "@@"];
            let mut records = vec![Node::new("HEAD", "").with(Node::new("GEDC", "").with(Node::new("VERS", version)))];
            records.extend(texts.map(|text| Node::new("NOTE", text)));
            let text = gedcom::write(&records);
            assert_eq!(lines(&gedcom::parse_tree(&text)), lines(&records));
            assert!(version == "7.0" || text.lines().all(|line| line.chars().count() <= 255 * 2));
        }
    }

    #[test]
    fn nothing_is_written_over() {
        let tree = Tree::new(&data("oakley.ged"));
        let dir = tree.0.path();
        fs::create_dir(dir.join("media")).unwrap();
        fs::write(dir.join("media/a 1.jpg"), "picture").unwrap();
        let photo = vec![("photo", Some("media/a 1.jpg".to_string()))];
        project::save(&project::file(dir, PEOPLE, "Vera Holt").unwrap(), &photo, None).unwrap();
        let out = tempfile::tempdir().unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().trim_matches('.').to_string();
        let export = |choices| export(dir, out.path(), choices).unwrap().path;
        assert_eq!(export(PLAIN), out.path().join(format!("{name}.ged")));
        assert_eq!(export(PLAIN), out.path().join(format!("{name} 2.ged")));
        // with media it is a folder, which can be imported somewhere else
        let folder = export(Choices { media: true, ..PLAIN });
        assert_eq!(folder, out.path().join(&name));
        assert!(fs::read_to_string(folder.join(format!("{name}.ged"))).unwrap().contains("FILE media/a 1.jpg"));
        assert_eq!(fs::read(folder.join("media/a 1.jpg")).unwrap(), b"picture");
        assert_eq!(export(Choices { media: true, ..PLAIN }), out.path().join(format!("{name} 2")));
    }

    #[test]
    fn living_people_are_hidden() {
        let tree = Tree::new(&data("oakley.ged"));
        let dir = tree.0.path();
        fs::create_dir(dir.join("media")).unwrap();
        fs::write(dir.join("media/face.jpg"), "picture").unwrap();
        let rose = project::file(dir, PEOPLE, "Rose Oakley").unwrap();
        project::save(&rose, &vec![("photo", Some("media/face.jpg".into()))], Some("Likes tea")).unwrap();
        tree.edit(
            "people/Thomas Oakley (1921).md",
            "Remembered",
            "His granddaughter [[Rose Oakley]] wrote this.\n\nRemembered",
        );
        let out = tempfile::tempdir().unwrap();
        let all = Choices { media: true, hide_living: true, archive: false };
        let path = export(dir, out.path(), all).unwrap().path;
        assert!(path.is_file(), "the only picture shows someone who is hidden");
        let text = fs::read_to_string(&path).unwrap();
        for hidden in ["Rose", "Leeds", "1985", "Likes tea", "face.jpg", "Žukas"] {
            assert!(!text.contains(hidden), "{hidden}\n{text}");
        }
        assert!(text.contains("granddaughter (living person) wrote") && text.contains("2 DATE 2 FEB 1921"), "{text}");
        assert!(text.contains("York parish registers"), "the source of someone who died");
        // nobody is missing and the families are the same
        let (gone, new) = compare(&tree.export(), &gedcom::parse_tree(&text));
        assert!(
            !gone.iter().chain(&new).any(|line| ["/HUSB @", "/WIFE @", "/CHIL @"].iter().any(|tag| line.contains(tag)))
        );
        assert_eq!(gedcom::parse(&text).persons.len(), 17);
    }
}
