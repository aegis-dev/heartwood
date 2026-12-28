//! GEDCOM 5.5, 5.5.1 and 7.0 reader and writer.
//!
//! `parse_tree` keeps every line of the file as a tree of nodes, whatever the tag, so nothing is
//! lost on the way to the Markdown files, and `write` makes a file of the nodes again. `read` picks out
//! what the family tree itself needs: names, dates and who is related to whom.

use encoding_rs::Encoding;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

/// Never imported, wherever they appear. Add a tag to skip it with everything below it.
const SKIP_TAGS: [&str; 3] = ["EMAIL", "EMAI", "_EMAIL"];

#[derive(Debug, Default, Clone)]
pub struct Node {
    pub tag: String,
    /// Record id, on top-level nodes only
    pub xref: Option<String>,
    pub value: Option<String>,
    /// The value is a pointer to this record ("VOID" = deliberately nobody)
    pub ptr: Option<String>,
    /// Set on import when the picture came along in a .gdz archive: its path in the project
    pub file: Option<String>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn new(tag: &str, value: &str) -> Self {
        Node { tag: tag.into(), value: some(value.into()), ..Default::default() }
    }
    pub fn link(tag: &str, id: &str) -> Self {
        Node { tag: tag.into(), ptr: Some(id.into()), ..Default::default() }
    }
    pub fn with(mut self, child: Node) -> Self {
        self.children.push(child);
        self
    }
    pub fn links_to(&self, tag: &str, id: &str) -> bool {
        self.tag == tag && self.ptr.as_deref() == Some(id)
    }
    pub fn child(&self, tag: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.tag == tag)
    }
    pub fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |c| c.tag == tag)
    }
    /// The value with its white space tidied, empty if there is none
    pub fn text(&self) -> String {
        clean(self.value.as_deref().unwrap_or_default())
    }
    fn child_text(&self, tag: &str) -> String {
        self.child(tag).map(Node::text).unwrap_or_default()
    }
    fn append(&mut self, text: &str) {
        self.value.get_or_insert_default().push_str(text);
    }
}

#[derive(Debug, Default)]
pub struct Person {
    pub id: String,
    /// Empty when the file gives no name
    pub name: String,
    pub married_name: Option<String>,
    pub sex: Option<String>,
    pub birth_date: Option<String>,
    pub birth_place: Option<String>,
    pub death_date: Option<String>,
    pub death_place: Option<String>,
    /// Known to have died, even without a date
    pub deceased: bool,
    /// The family whose parents are this person's parents in the tree
    pub family: Option<String>,
    pub node: Node,
}

#[derive(Debug, Default)]
pub struct Family {
    pub id: String,
    pub husband: Option<String>,
    pub wife: Option<String>,
    pub children: Vec<String>,
    pub node: Node,
}

impl Family {
    pub fn partners(&self) -> Vec<&str> {
        [&self.husband, &self.wife].into_iter().flatten().map(String::as_str).collect()
    }
    fn has_partner(&self, id: &str) -> bool {
        self.partners().contains(&id)
    }
}

#[derive(Debug, Default)]
pub struct Gedcom {
    pub persons: Vec<Person>,
    pub families: Vec<Family>,
    /// Every other record: file header, sources, shared notes, ...
    pub others: Vec<Node>,
}

pub fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An id that no record has yet: "I1", "I2", ...
pub fn new_id(prefix: &str, used: &mut HashSet<String>) -> String {
    let id = (used.len()..).map(|n| format!("{prefix}{n}")).find(|id| !used.contains(id)).unwrap();
    used.insert(id.clone());
    id
}

pub fn ids(records: &[Node]) -> HashSet<String> {
    records.iter().filter_map(|r| r.xref.clone()).collect()
}

fn some(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

pub fn parse_tree(text: &str) -> Vec<Node> {
    // Tags are upper case, which tells "1 NAME Jonas" from a stray line of text like "1 Jonas"
    static LINE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(\d{1,2})[ \t]+(?:@([^@\s][^@]*)@[ \t]+)?([A-Z_][A-Z0-9_]*)(?:[ \t](.*))?$").unwrap()
    });
    static POINTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*@([^@#\s][^@]*)@\s*$").unwrap());
    static VERSION_7: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*1 GEDC\s+2 VERS 7").unwrap());

    // "@@" stands for "@". Version 7 escapes only the first character of a line, older ones every "@".
    let v7 = VERSION_7.is_match(text);
    let unescape =
        |v: &str| if v7 { v.replacen("@@", "@", usize::from(v.starts_with("@@"))) } else { v.replace("@@", "@") };

    let mut records: Vec<Node> = Vec::new();
    let mut used = HashSet::new();
    let mut open: Vec<(u32, Node)> = Vec::new(); // the current line and the lines above it
    let close = |open: &mut Vec<(u32, Node)>, records: &mut Vec<Node>, level: u32| {
        while open.last().is_some_and(|(l, _)| *l >= level) {
            let (_, node) = open.pop().unwrap();
            match open.last_mut() {
                Some((_, parent)) => parent.children.push(node),
                None if node.tag != "TRLR" => records.push(node),
                None => {}
            }
        }
    };

    let text = text.trim_start_matches('\u{feff}').replace('\0', "");
    let text = text.replace("\r\n", "\n").replace("\n\r", "\n").replace('\r', "\n");
    for line in text.split('\n') {
        let Some(m) = LINE.captures(line) else {
            // an unescaped line break inside the previous value
            if let Some((_, last)) = open.last_mut().filter(|_| !line.trim().is_empty()) {
                last.append("\n");
                last.append(line);
            }
            continue;
        };
        let level: u32 = m[1].parse().unwrap();
        let tag = &m[3];
        let value = m.get(4).map_or("", |v| v.as_str());
        // a skipped level still belongs to the nearest line above it
        close(&mut open, &mut records, level);

        if let (Some((_, parent)), "CONT" | "CONC") = (open.last_mut(), tag) {
            parent.append(if tag == "CONT" { "\n" } else { "" });
            parent.append(&unescape(value));
            continue;
        }
        let mut node = Node { tag: tag.to_string(), ..Default::default() };
        if let Some(p) = POINTER.captures(value) {
            node.ptr = Some(p[1].to_string());
        } else {
            node.value = some(unescape(value));
        }
        if let (true, Some(id)) = (open.is_empty(), m.get(2)) {
            let mut id = id.as_str().to_string();
            while !used.insert(id.clone()) {
                id += "#2"; // duplicate id: keep both records
            }
            node.xref = Some(id);
        }
        open.push((level, node));
    }
    close(&mut open, &mut records, 0);
    records
}

/// Removes SKIP_TAGS, and anything that held nothing else (a residence with only an email)
fn without_skipped(nodes: Vec<Node>) -> Vec<Node> {
    nodes
        .into_iter()
        .filter(|n| !SKIP_TAGS.contains(&n.tag.as_str()))
        .filter_map(|mut n| {
            let had_children = !n.children.is_empty();
            n.children = without_skipped(n.children);
            let emptied = had_children && n.children.is_empty();
            (!emptied || n.value.is_some() || n.ptr.is_some() || n.xref.is_some()).then_some(n)
        })
        .collect()
}

/// Given names, surname and suffix
pub fn read_name(n: &Node) -> [String; 3] {
    let value = n.value.as_deref().unwrap_or_default();
    let mut parts = value.split('/').map(clean);
    let mut part = || parts.next().unwrap_or_default();
    let (before, slashed, after) = (part(), part(), part());
    let (given, surname) = (n.child_text("GIVN"), n.child_text("SURN"));
    let suffix = if given.is_empty() && surname.is_empty() { after } else { String::new() };
    let surname = clean(&format!("{} {surname}", n.child_text("SPFX")));
    [some(given).unwrap_or(before), some(surname).unwrap_or(slashed), suffix]
}

pub fn read_person(id: String, node: Node) -> Person {
    let names: Vec<&Node> = node.all("NAME").collect();
    // several BIRT or DEAT: the first one is the preferred one
    let fact = |tag, part| node.all(tag).map(|e| e.child_text(part)).find(|t| !t.is_empty());
    let sex = node.child_text("SEX").to_uppercase();
    let married = || {
        let name = names.iter().skip(1).find(|n| n.child_text("TYPE").eq_ignore_ascii_case("married"))?;
        let [given, surname, _] = read_name(name);
        some(surname).or(some(given))
    };
    let person = Person {
        name: names.first().map(|n| clean(&read_name(n).join(" "))).unwrap_or_default(),
        married_name: names
            .iter()
            .copied()
            .chain([&node])
            .map(|n| n.child_text("_MARNM"))
            .find(|t| !t.is_empty())
            .or_else(married),
        sex: some(if ["", "M", "F", "X"].contains(&sex.as_str()) { sex } else { "U".into() }),
        birth_date: fact("BIRT", "DATE"),
        birth_place: fact("BIRT", "PLAC"),
        death_date: fact("DEAT", "DATE"),
        death_place: fact("DEAT", "PLAC"),
        deceased: ["DEAT", "BURI", "CREM"].iter().any(|t| node.all(t).any(|e| e.value.as_deref() != Some("N"))),
        id,
        ..Default::default()
    };
    Person { node, ..person }
}

/// How likely a family is to be the one someone was born into: lower is better
fn family_rank(link: Option<&Node>) -> u32 {
    let part = |tag| link.map(|l| l.child_text(tag).to_uppercase()).unwrap_or_default();
    let disproven = if part("STAT") == "DISPROVEN" { 10 } else { 0 };
    disproven
        + match part("PEDI").as_str() {
            "BIRTH" => 0,
            "" => 1,
            _ => 2,
        }
}

#[cfg(test)]
pub fn parse(text: &str) -> Gedcom {
    read(records(text))
}

/// What is imported of a file. Everyone has an id, and the header says UTF-8, as `write` writes.
pub fn records(text: &str) -> Vec<Node> {
    let mut records = without_skipped(parse_tree(text));
    let mut used = ids(&records);
    for r in &mut records {
        if r.xref.is_none() && ["INDI", "FAM"].contains(&r.tag.as_str()) {
            r.xref = Some(new_id(&r.tag[..1], &mut used));
        }
        if let Some(charset) = r.children.iter_mut().find(|c| r.tag == "HEAD" && c.tag == "CHAR") {
            *charset = Node::new("CHAR", "UTF-8");
        }
    }
    records
}

pub fn read(records: Vec<Node>) -> Gedcom {
    let mut g = Gedcom::default();
    for (i, node) in records.into_iter().enumerate() {
        let id = node.xref.clone().unwrap_or_else(|| format!("anonymous {i}"));
        let pointers = |tag| node.all(tag).filter_map(|c| c.ptr.clone());
        match node.tag.as_str() {
            "INDI" => g.persons.push(read_person(id, node)),
            "FAM" => {
                let (husband, wife) = (pointers("HUSB").next(), pointers("WIFE").next());
                let children = pointers("CHIL").chain(pointers("CHLD")).collect();
                g.families.push(Family { id, husband, wife, children, node });
            }
            _ => g.others.push(node),
        }
    }

    // Links are often written on one side only: complete them from the person's side.
    let family_at: HashMap<String, usize> = g.families.iter().enumerate().map(|(i, f)| (f.id.clone(), i)).collect();
    let person_at: HashMap<String, usize> = g.persons.iter().enumerate().map(|(i, p)| (p.id.clone(), i)).collect();
    let find = |link: &Node| link.ptr.as_ref().and_then(|p| family_at.get(p)).copied();
    for p in &g.persons {
        for i in p.node.all("FAMS").filter_map(find) {
            let f = &mut g.families[i];
            if f.has_partner(&p.id) {
                continue;
            }
            if f.wife.is_none() && (p.sex.as_deref() == Some("F") || f.husband.is_some()) {
                f.wife = Some(p.id.clone());
            } else if f.husband.is_none() {
                f.husband = Some(p.id.clone());
            }
        }
        for i in p.node.all("FAMC").filter_map(find) {
            g.families[i].children.push(p.id.clone());
        }
    }

    let mut best: HashMap<String, u32> = HashMap::new();
    for f in &mut g.families {
        f.husband.take_if(|h| !person_at.contains_key(h));
        f.wife.take_if(|w| !person_at.contains_key(w) || f.husband.as_ref() == Some(w));
        let mut seen = HashSet::new();
        f.children.retain(|c| person_at.contains_key(c) && seen.insert(c.clone()));
        for c in &f.children {
            let p = &mut g.persons[person_at[c]];
            let links = p.node.all("FAMC").filter(|l| l.ptr.as_ref() == Some(&f.id));
            let rank = links.map(|l| family_rank(Some(l))).min().unwrap_or_else(|| family_rank(None));
            if best.get(c).is_none_or(|b| rank < *b) {
                best.insert(c.clone(), rank);
                p.family = Some(f.id.clone());
            }
        }
    }
    g
}

// ---------- writing ----------

pub fn is_version_7(records: &[Node]) -> bool {
    let version = records.first().and_then(|head| head.child("GEDC")?.child("VERS"));
    version.is_some_and(|v| v.text().starts_with('7'))
}

/// A file that `parse_tree` reads as these same records
pub fn write(records: &[Node]) -> String {
    let v7 = is_version_7(records);
    let mut out = String::new();
    records.iter().for_each(|r| write_node(r, 0, v7, &mut out));
    out + "0 TRLR\n"
}

fn write_node(n: &Node, level: usize, v7: bool, out: &mut String) {
    let id = n.xref.as_ref().map(|id| format!("@{id}@ ")).unwrap_or_default();
    *out += &format!("{level} {id}{}", n.tag);
    if let Some(ptr) = &n.ptr {
        *out += &format!(" @{ptr}@");
    }
    for (i, line) in n.value.as_deref().unwrap_or_default().split('\n').enumerate() {
        if i > 0 {
            *out += &format!("\n{} CONT", level + 1);
        }
        for (j, part) in parts(line, v7).into_iter().enumerate() {
            // a text can go on behind a pointer in a damaged file
            if j > 0 || (i == 0 && n.ptr.is_some()) {
                *out += &format!("\n{} CONC", level + 1);
            }
            *out += " ";
            *out += &escape(part, v7);
        }
    }
    *out += "\n";
    n.children.iter().for_each(|c| write_node(c, level + 1, v7, out));
}

/// Up to version 5.5.1 a line has at most 255 characters. It is cut inside a word, as many programs drop
/// spaces at the ends of lines.
fn parts(mut line: &str, v7: bool) -> Vec<&str> {
    const LONGEST: usize = 200;
    let mut parts = Vec::new();
    while let Some((end, _)) = line.char_indices().nth(LONGEST).filter(|_| !v7) {
        let in_word = |at: &usize| {
            let (before, after) = line.split_at(*at);
            !before.ends_with([' ', '\t', '@']) && !after.starts_with([' ', '\t', '@'])
        };
        let cut = line[..end].char_indices().map(|(at, _)| at).skip(1).filter(in_word).last().unwrap_or(end);
        parts.push(&line[..cut]);
        line = &line[cut..];
    }
    parts.extend(Some(line).filter(|line| !line.is_empty()));
    parts
}

/// "@" is written twice: in version 7 at the start of a line only, before that everywhere but in "@#DJULIAN@"
fn escape(text: &str, v7: bool) -> String {
    static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@#[^@]+@|@").unwrap());
    if v7 {
        return if text.starts_with('@') { format!("@{text}") } else { text.into() };
    }
    AT.replace_all(text, |m: &regex::Captures| if m[0].len() == 1 { "@@".into() } else { m[0].to_string() }).into()
}

// ---------- character sets ----------

/// ANSEL, the library character set of older GEDCOM files, from 0xA1 on. Bytes from 0xE0 are
/// accents, written before their letter; Unicode wants them after it. Spaces are unassigned.
const ANSEL: [&str; 6] = [
    "ŁØĐÞÆŒʹ·♭®±ƠƯʼ ",
    "ʻłøđþæœʺı£ð ơư□■",
    "°ℓ℗©♯¿¡ß€    eoß",
    "                ",
    "\u{309}\u{300}\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{30c}\u{30a}\u{fe20}\u{fe21}\u{315}\u{30b}\u{310}",
    "\u{327}\u{328}\u{323}\u{324}\u{325}\u{333}\u{332}\u{326}\u{31c}\u{32e}\u{fe22}\u{fe23}\u{338} \u{313} ",
];

fn decode_ansel(bytes: &[u8]) -> String {
    let table: Vec<char> = [' '].into_iter().chain(ANSEL.iter().flat_map(|row| row.chars())).collect();
    let mut out = String::new();
    let mut accents = String::new();
    for &byte in bytes {
        let char = match byte {
            0..0x80 => byte as char,
            0x80..0xa0 => '\u{fffd}',
            _ => Some(table[byte as usize - 0xa0]).filter(|c| *c != ' ').unwrap_or('\u{fffd}'),
        };
        if byte >= 0xe0 {
            accents.push(char);
        } else {
            out.push(char);
            out.push_str(&std::mem::take(&mut accents));
        }
    }
    (out + &accents).nfc().collect()
}

/// "ANSI" only says "whatever Windows used here"; the file's language narrows it down
fn windows_codepage(language: &str) -> &'static str {
    match language.to_lowercase().as_str() {
        "lithuanian" | "latvian" | "estonian" | "lt" | "lv" | "et" => "windows-1257",
        "polish" | "czech" | "slovak" | "hungarian" | "slovene" | "croatian" | "romanian" => "windows-1250",
        "pl" | "cs" | "sk" | "hu" | "sl" | "hr" | "ro" => "windows-1250",
        "russian" | "ukrainian" | "belarusian" | "belorusian" | "bulgarian" | "serbian" | "macedonian" => {
            "windows-1251"
        }
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" => "windows-1251",
        "greek" | "el" => "windows-1253",
        "turkish" | "tr" => "windows-1254",
        "hebrew" | "yiddish" | "he" | "yi" => "windows-1255",
        _ => "windows-1252",
    }
}

pub fn decode(bytes: &[u8]) -> String {
    let with = |label: &str| {
        let encoding = Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252);
        encoding.decode(bytes).0.into_owned()
    };
    match bytes {
        [0xff, 0xfe, ..] => return with("utf-16le"),
        [0xfe, 0xff, ..] => return with("utf-16be"),
        [a, 0, ..] if *a != 0 => return with("utf-16le"),
        [0, b, ..] if *b != 0 => return with("utf-16be"),
        _ => {}
    }
    // tried first whatever the header says: other encodings practically never pass as UTF-8
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    let head = encoding_rs::mem::decode_latin1(&bytes[..bytes.len().min(4096)]).replace('\r', "\n");
    let header = |tag: &str| {
        let line = head.lines().find_map(|l| l.trim().strip_prefix("1 ")?.strip_prefix(tag)?.strip_prefix(' '));
        line.unwrap_or_default().trim().to_string()
    };
    match header("CHAR").to_uppercase().as_str() {
        "ANSEL" => decode_ansel(bytes),
        "UTF-8" => with("utf-8"), // a few damaged bytes: keep the rest readable
        "MACINTOSH" => with("macintosh"),
        "IBM866" => with("ibm866"),
        charset => match charset.find("125") {
            Some(at) => with(&format!("windows-{}", charset[at..].chars().take(4).collect::<String>())),
            None => with(windows_codepage(&header("LANG"))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person<'a>(g: &'a Gedcom, id: &str) -> &'a Person {
        g.persons.iter().find(|p| p.id == id).unwrap()
    }

    /// Nothing may get lost: every line of the file has to come back out of the tree.
    #[test]
    fn keeps_every_line() {
        fn flat(v: &str) -> String {
            v.split_whitespace().collect::<String>().replace('@', "")
        }
        fn walk(n: &Node, out: &mut String) {
            *out += &flat(&n.tag);
            *out += &flat(n.ptr.as_deref().or(n.value.as_deref()).unwrap_or_default());
            n.children.iter().for_each(|c| walk(c, out));
        }
        let line = Regex::new(r"(?m)^\s*\d+ (?:@[^@]+@ )?(?:CON[TC]\b)?").unwrap();
        for text in [include_str!("../tests/data/maximal70.ged"), include_str!("../tests/data/maximal551.ged")] {
            let mut out = String::new();
            parse_tree(text).iter().for_each(|n| walk(n, &mut out));
            let source = line.replace_all(text.trim_start_matches('\u{feff}'), "");
            assert_eq!(out, flat(source.trim_end().trim_end_matches("TRLR")));
        }
    }

    #[test]
    fn reads_names() {
        let g = parse(include_str!("../tests/data/maximal70.ged"));
        assert_eq!(person(&g, "I1").name, "Joseph de Allen");
        assert_eq!(person(&g, "I2").married_name.as_deref(), Some("Married Name"));
        let note = person(&g, "I1").node.child("NOTE").unwrap().value.as_deref().unwrap();
        assert!(note.contains("\n@me and @I are"), "version 7 escapes only the first @");
    }

    #[test]
    fn skips_emails() {
        let g = parse("0 @I1@ INDI\n1 RESI\n2 EMAIL a@@b.c\n1 BIRT\n2 PLAC Vilnius\n2 EMAIL a@@b.c\n1 DEAT");
        let tags: Vec<_> = g.persons[0].node.children.iter().map(|n| (n.tag.as_str(), n.children.len())).collect();
        assert_eq!(tags, [("BIRT", 1), ("DEAT", 0)]);
    }

    #[test]
    fn links_families() {
        let g = parse(
            "0 @A@ INDI\n1 FAMC @F1@\n2 PEDI adopted\n1 FAMC @F2@\n2 PEDI birth\n0 @B@ INDI\n1 SEX F\n1 FAMS @F2@\n\
             0 @F1@ FAM\n1 CHIL @A@\n0 @F2@ FAM",
        );
        assert_eq!(person(&g, "A").family.as_deref(), Some("F2"), "birth family preferred over adoption");
        assert_eq!(g.families[1].wife.as_deref(), Some("B"), "one-sided links completed");
        assert_eq!(g.families[1].children, ["A"]);
        assert_eq!(parse("0 @A@ INDI\n1 NAME One\n0 @A@ INDI\n1 NAME Two").persons.len(), 2, "duplicate ids");
    }

    #[test]
    fn joins_continued_lines() {
        let g = parse("0 @I1@ INDI\n1 NAME Jo\u{e3}\n2 CONC o\n1 BIRT\n2 PLAC Vilnius,\n3 CONT LT");
        assert_eq!(g.persons[0].name, "João");
        assert_eq!(g.persons[0].birth_place.as_deref(), Some("Vilnius, LT"));
    }

    #[test]
    fn decodes_character_sets() {
        let file = |charset: &str, name: &[u8]| {
            let head = format!("0 HEAD\r1 CHAR {charset}\r1 LANG Lithuanian\r0 @I1@ INDI\r1 NAME ");
            [head.as_bytes(), name].concat()
        };
        let name = |bytes: &[u8]| parse(&decode(bytes)).persons[0].name.clone();
        assert_eq!(name(&file("ANSEL", &[0xe9, 0x5a, 0x75, 0xe5, 0x75, 0xb1, 0xc7])), "Žuūłß");
        assert_eq!(name(&file("ANSI", &[0xde, 0x75, 0xfb])), "Žuū");
        assert_eq!(name(&file("WINDOWS-1251", &[0xc6])), "Ж");
        let text = String::from_utf8(file("UNICODE", "Žuū".as_bytes())).unwrap();
        let utf16 = |to: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(to).collect::<Vec<u8>>();
        assert_eq!(name(&utf16(u16::to_le_bytes)), "Žuū");
        assert_eq!(name(&utf16(u16::to_be_bytes)), "Žuū");
        assert_eq!(decode(b"1 NAME \xca\xdb"), "1 NAME ÊÛ");
    }
}
