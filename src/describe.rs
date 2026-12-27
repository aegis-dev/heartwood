//! Turns GEDCOM records into Markdown lists for people to read. Works from the record tree
//! itself, so a field nobody has thought of still shows up, under its tag name.

use crate::gedcom::{Family, Gedcom, Node, Person, clean};
use regex::{Captures, Regex};
use std::collections::HashMap;
use std::sync::LazyLock;

type Labels = LazyLock<HashMap<&'static str, &'static str>>;

fn table(text: &'static str) -> HashMap<&'static str, &'static str> {
    text.split(['\n', ';']).filter_map(|entry| entry.trim().split_once(": ")).collect()
}

/// Things that happen or hold true at some time: listed as a timeline
static EVENTS: Labels = LazyLock::new(|| {
    table(
        "BIRT: Birth; CHR: Christening; BAPM: Baptism; ADOP: Adoption; BRIS: Brit milah; BARM: Bar mitzvah
        BASM: Bat mitzvah; BLES: Blessing; CHRA: Adult christening; CONF: Confirmation; FCOM: First communion
        ORDN: Ordination; GRAD: Graduation; EMIG: Emigration; IMMI: Immigration; NATU: Naturalisation
        CENS: Census; RETI: Retirement; WILL: Will; PROB: Probate; DEAT: Death; BURI: Burial; CREM: Cremation
        EVEN: Event; ENGA: Engagement; MARB: Marriage banns; MARC: Marriage contract; MARL: Marriage licence
        MARS: Marriage settlement; MARR: Marriage; DIVF: Divorce filed; DIV: Divorce; ANUL: Annulment
        BAPL: Baptism (LDS); CONL: Confirmation (LDS); INIL: Initiatory (LDS); ENDL: Endowment (LDS)
        SLGC: Sealing to parents (LDS); SLGS: Sealing to spouse (LDS); WAC: Initiatory (LDS); OCCU: Occupation
        EDUC: Education; RESI: Residence; RELI: Religion; TITL: Title; NATI: Nationality; CAST: Caste
        DSCR: Description; PROP: Possessions; IDNO: ID number; SSN: Social security number
        NCHI: Number of children; NMR: Number of marriages; FACT: Fact; NO: Did not happen
        _MILT: Military service; _DEG: Degree; _MEDC: Medical; _FNRL: Funeral; _SEPR: Separation",
    )
});

static LABELS: Labels = LazyLock::new(|| {
    table(
        "ABBR: Short title; ADDR: Address; ADR1: Address line 1; ADR2: Address line 2; ADR3: Address line 3
        AGE: Age; AGNC: Agency; ALIA: Possibly the same as; ANCE: Generations of ancestors
        ASSO: Associated person; AUTH: Author; BLOB: Embedded file; CALN: Call number; CAUS: Cause
        CHAR: Character set; CHIL: Child; CITY: City; COPR: Copyright; CORP: Company; CROP: Crop area
        CTRY: Country; DATA: Data; DATE: Date; DESC: Generations of descendants; DEST: Made for; FAM: Family
        FAMC: Child of; FAMF: Family file; FAMS: Partner in; FAX: Fax; FILE: File; FONE: Phonetic spelling
        FORM: Format; GEDC: GEDCOM; GIVN: Given name; HEAD: File header; HEIGHT: Height; HUSB: Husband
        INDI: Person; LANG: Language; LATI: Latitude; LEFT: Left; LEGA: Legatee; LONG: Longitude
        MAP: Map position; MEDI: Medium; MIME: Text type; NAME: Name; NICK: Nickname; NOTE: Note
        NPFX: Name prefix; NSFX: Name suffix; OBJE: Media; ORDI: Ordinance; PAGE: Where in the source
        PEDI: Relationship; PHON: Phone; PHRASE: In words; PLAC: Place; POST: Postcode; PUBL: Published
        QUAY: Reliability; RELA: Relationship; REPO: Kept at; RESN: Restriction; ROLE: Role
        ROMN: Romanised spelling; SCHMA: Extensions; SDATE: Sort date; SEX: Sex; SNOTE: Note; SOUR: Source
        SPFX: Surname prefix; STAE: State; STAT: Status; SUBM: Submitter; SUBN: Submission; SURN: Surname
        TAG: Tag; TEMP: Temple; TEXT: Text; TIME: Time; TOP: Top; TRAN: Translation; TYPE: Type; URL: Website
        VERS: Version; WIDTH: Width; WIFE: Wife; WWW: Website; _MARNM: Married name; _AKA: Also known as
        _RTLSAVE: Right-to-left text; _PROJECT_GUID: Project ID; _EXPORTED_FROM_SITE_ID: Exported from site
        _PRIM: Main picture; _LOC: Location; _RUFNAME: Everyday name",
    )
});

/// Values from a fixed list, written in capitals in the file
const CODED: [&str; 6] = ["PEDI", "ROLE", "MEDI", "STAT", "RESN", "ADOP"];
static CODES: Labels = LazyLock::new(|| {
    table(
        "BIC: Born in the covenant; DNS: Not to be done; DNS_CAN: Not to be done, cancelled; NGHBR: Neighbour
        WITN: Witness; GODP: Godparent; FATH: Father; MOTH: Mother; SPOU: Spouse; CHIL: Child; HUSB: Husband
        WIFE: Wife; PRE_1970: Before 1970",
    )
});
const RELIABILITY: [&str; 4] = ["Unreliable", "Questionable", "Secondary evidence", "Primary evidence"];

/// Record keeping rather than family history: ids, change dates, submitters, researchers
const HIDDEN: [&str; 13] =
    ["RIN", "REFN", "RFN", "AFN", "EXID", "UID", "_UID", "CHAN", "CREA", "_UPD", "SUBM", "ANCI", "DESI"];

static WORDS: Labels = LazyLock::new(|| {
    table(
        "ABT: about; EST: about; CAL: about; BET: between; AND: and; FROM: from; TO: to; BEF: before; AFT: after
        BCE: BC; BC: BC; TSH: Tishrei; CSH: Marcheshvan; KSL: Kislev; TVT: Tevet; SHV: Shevat; ADR: Adar I
        ADS: Adar; NSN: Nisan; IYR: Iyar; SVN: Sivan; TMZ: Tammuz; AAV: Av; ELL: Elul; VEND: Vendémiaire
        BRUM: Brumaire; FRIM: Frimaire; NIVO: Nivôse; PLUV: Pluviôse; VENT: Ventôse; GERM: Germinal
        FLOR: Floréal; PRAI: Prairial; MESS: Messidor; THER: Thermidor; FRUC: Fructidor
        COMP: jour complémentaire",
    )
});

fn sentence(text: &str) -> String {
    let text = text.replace('_', " ").trim().to_lowercase();
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn label(tag: &str) -> String {
    let known = EVENTS.get(tag).or_else(|| LABELS.get(tag));
    known.map(|l| l.to_string()).unwrap_or_else(|| if tag.starts_with('_') { sentence(tag) } else { tag.into() })
}

/// "BET 24 JUN 1958 AND ..." -> "between 24 Jun 1958 and ..."
fn readable_date(date: &str) -> String {
    static CALENDAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"@#D([A-Z ]+)@|\b(JULIAN|HEBREW|FRENCH_R)\b").unwrap());
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{2,9}\b").unwrap());
    // leave a phrase in brackets alone
    let (coded, phrase) = date.split_at(date.find('(').unwrap_or(date.len()));
    let mut calendar = "";
    let text = CALENDAR.replace_all(coded, |m: &Captures| {
        calendar = match m.get(1).or(m.get(2)).unwrap().as_str() {
            "JULIAN" => "(Julian calendar)",
            "HEBREW" => "(Hebrew calendar)",
            name if name.starts_with("FRENCH") => "(French Republican calendar)",
            _ => calendar,
        };
        ""
    });
    let text = WORD.replace_all(&text, |m: &Captures| match &m[0] {
        "INT" | "GREGORIAN" | "UNKNOWN" => String::new(),
        word => WORDS.get(word).map_or_else(|| sentence(word), |w| w.to_string()),
    });
    clean(&format!("{text} {calendar} {phrase}"))
}

/// For sorting only: the first year in a date
fn year_of(date: &str) -> Option<i32> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{3,4})\b(?:/\d+)?\s*(B\.?\s?C)?").unwrap());
    let m = YEAR.captures(date)?;
    let year: i32 = m[1].parse().ok()?;
    Some(if m.get(2).is_some() {
        -year
    } else if date.contains("HEBREW") {
        year - 3761
    } else {
        year
    })
}

/// Some programs (MyHeritage) store texts as HTML
fn plain_text(text: &str) -> String {
    static HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?[a-z][^>]*>|&[a-z]+;|&#\d+;").unwrap());
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<br\s*/?>|</(p|div|li|tr|h\d)>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?[a-z][^>]*>").unwrap());
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(?:#(\d{1,7})|([a-zA-Z]+));").unwrap());
    if !HTML.is_match(text) {
        return text.trim().to_string();
    }
    let text = BREAK.replace_all(text, "\n");
    let text = TAG.replace_all(&text, "");
    let text = ENTITY.replace_all(&text, |m: &Captures| {
        let char = match m.get(1) {
            Some(code) => code.as_str().parse().ok().and_then(char::from_u32),
            None => match m[2].to_lowercase().as_str() {
                "nbsp" => Some(' '),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "amp" => Some('&'),
                _ => None,
            },
        };
        char.map_or_else(|| m[0].to_string(), String::from)
    });
    text.lines().map(clean).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Text from the file, so that Markdown shows it as it is, with web addresses as links
fn escape(text: &str) -> String {
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>"]+"#).unwrap());
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\\`*_\[\]<~]").unwrap());
    let special = |t: &str| SPECIAL.replace_all(t, r"\$0").into_owned();
    let text = plain_text(text);
    let mut out = String::new();
    let mut at = 0;
    for url in URL.find_iter(&text) {
        out += &special(&text[at..url.start()]);
        out += &format!("<{}>", url.as_str());
        at = url.end();
    }
    out += &special(&text[at..]);
    out.lines().map(|l| escape_line_start(l.trim())).collect::<Vec<_>>().join("\n")
}

/// No accidental headings, lists, quotes, tables or rulers
fn escape_line_start(line: &str) -> String {
    let (marker, digits) = (line.trim_start_matches(|c: char| c.is_ascii_digit()), line.len());
    let digits = digits - marker.len();
    let first = marker.chars().next().unwrap_or(' ');
    let word = marker.split_whitespace().next().unwrap_or_default();
    let special = match first {
        '>' | '|' | '=' => digits == 0,
        '#' | '-' => digits == 0 && word.chars().all(|c| c == first),
        '+' => digits == 0 && word == "+",
        '.' | ')' => digits > 0 && word.len() == 1,
        _ => false,
    };
    if special { format!("{}\\{marker}", &line[..digits]) } else { line.to_string() }
}

fn join(parts: impl IntoIterator<Item = String>, separator: &str) -> String {
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(separator)
}

/// "- **Label:** text" with whatever belongs to it indented below, or nothing if it is empty
fn bullet(label: &str, text: &str, nested: &str) -> String {
    if text.is_empty() && nested.is_empty() {
        return String::new();
    }
    let label = if label.is_empty() { String::new() } else { format!("**{}:** ", escape(label)) };
    // an empty line would end the list
    let text = text.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n  ");
    let mut out = format!("- {label}{text}").trim_end().to_string() + "\n";
    for line in nested.lines() {
        out += &format!("  {line}\n");
    }
    out
}

fn section(title: &str, body: String) -> String {
    if body.is_empty() { body } else { format!("## {title}\n\n{}\n\n", body.trim_end()) }
}

const MAX_DEPTH: u32 = 8; // records can cite each other in circles

pub struct Describer<'a> {
    records: HashMap<&'a str, &'a Node>,
    /// GEDCOM id of each person -> name of their file
    files: &'a HashMap<String, String>,
    gedcom: &'a Gedcom,
}

impl<'a> Describer<'a> {
    pub fn new(gedcom: &'a Gedcom, files: &'a HashMap<String, String>) -> Self {
        let nodes = gedcom.others.iter().chain(gedcom.families.iter().map(|f| &f.node));
        let records = nodes.filter_map(|n| Some((n.xref.as_deref()?, n))).collect();
        Describer { records, files, gedcom }
    }

    fn target(&self, n: &Node) -> Option<&'a Node> {
        self.records.get(n.ptr.as_deref()?).copied()
    }

    fn people<'b>(&self, ids: impl IntoIterator<Item = &'b str>) -> String {
        join(ids.into_iter().filter_map(|id| Some(format!("[[{}]]", self.files.get(id)?))), ", ")
    }

    fn value(&self, n: &Node) -> String {
        if let Some(ptr) = &n.ptr {
            if self.files.contains_key(ptr) {
                return self.people([ptr.as_str()]);
            }
            if let Some(f) = self.gedcom.families.iter().find(|f| &f.id == ptr) {
                return self.people(f.partners());
            }
            return match self.target(n) {
                Some(record) => escape(record.value.as_deref().unwrap_or_default()),
                None if ptr == "VOID" => String::new(),
                None => format!("{} (not in the file)", escape(ptr)),
            };
        }
        let value = n.value.as_deref().unwrap_or_default();
        match n.tag.as_str() {
            "QUAY" => match value.trim().parse().ok().and_then(|i: usize| RELIABILITY.get(i)) {
                Some(text) => format!("{text} ({} of 3)", value.trim()),
                None => escape(value),
            },
            "NO" => label(value),
            "NAME" => escape(&clean(&value.replace('/', " "))),
            tag if CODED.contains(&tag) => {
                let word = |code: &str| match CODES.get(code) {
                    Some(text) => text.to_string(),
                    None if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => sentence(code),
                    None => escape(code),
                };
                value.split(',').map(|c| word(c.trim())).collect::<Vec<_>>().join(", ")
            }
            _ => escape(value),
        }
    }

    fn list<'b>(&self, nodes: impl IntoIterator<Item = &'b Node>, depth: u32) -> String {
        nodes.into_iter().map(|n| self.field(n, depth)).collect()
    }

    /// Anything at all, as a list item
    fn field(&self, n: &Node, depth: u32) -> String {
        if HIDDEN.contains(&n.tag.as_str()) || depth > MAX_DEPTH {
            return String::new();
        }
        let inside = self.target(n).into_iter().flat_map(|r| &r.children);
        let everything = inside.chain(&n.children);
        match n.tag.as_str() {
            "DATE" | "SDATE" => {
                let rest = n.children.iter().filter(|c| !["TIME", "PHRASE"].contains(&c.tag.as_str()));
                bullet(&label(&n.tag), &date_text(n), &self.list(rest, depth + 1))
            }
            "SOUR" => self.citation(n, "Source", depth),
            "NOTE" | "SNOTE" => {
                let rest = everything.filter(|c| !["MIME", "LANG"].contains(&c.tag.as_str()));
                bullet("Note", &self.value(n), &self.list(rest, depth + 1))
            }
            "OBJE" => self.media(n, "Media", depth),
            // everything about them is in About.md
            "REPO" if n.ptr.is_some() => {
                let name = self.target(n).and_then(|r| r.child("NAME")).map(|c| self.value(c));
                bullet(&label("REPO"), &name.unwrap_or_else(|| self.value(n)), &self.list(&n.children, depth + 1))
            }
            tag if EVENTS.contains_key(tag) => self.event(n, "", depth),
            // a family is described by the people in it
            tag => {
                let family = self.target(n).is_some_and(|r| r.tag == "FAM");
                let nested = if family { self.list(&n.children, depth + 1) } else { self.list(everything, depth + 1) };
                bullet(&label(tag), &self.value(n), &nested)
            }
        }
    }

    fn event(&self, n: &Node, partner: &str, depth: u32) -> String {
        let date = n.child("DATE");
        let place = n.child("PLAC").filter(|p| p.children.is_empty() && p.ptr.is_none());
        let kind = n.child("TYPE").filter(|t| ["EVEN", "FACT"].contains(&n.tag.as_str()) && t.children.is_empty());
        let shown = [date, place, kind];
        let is_shown = |c: &Node| shown.iter().flatten().any(|s| std::ptr::eq(*s, c));
        let about_date = date.into_iter().flat_map(|d| &d.children);
        let rest = about_date
            .filter(|c| !["TIME", "PHRASE"].contains(&c.tag.as_str()))
            .chain(n.children.iter().filter(|c| !is_shown(c)));
        let nested = self.list(rest, depth + 1);
        // "1 BIRT Y" only says that it happened
        let value = if n.value.as_deref() == Some("Y") { String::new() } else { self.value(n) };
        let with = if partner.is_empty() { String::new() } else { format!("with {partner}") };
        let when = date.map(date_text).unwrap_or_default();
        let text = join([value, with, when, place.map(|p| self.value(p)).unwrap_or_default()], ", ");
        let text = if text.is_empty() && nested.is_empty() { "yes, no details".into() } else { text };
        let kind = kind.map(Node::text).filter(|t| !t.is_empty()).unwrap_or_else(|| label(&n.tag));
        bullet(&kind, &text, &nested)
    }

    /// The source's title only: the rest is in About.md, once
    fn citation(&self, n: &Node, name: &str, depth: u32) -> String {
        let title = self.target(n).map(|s| {
            let title = ["TITL", "ABBR", "TEXT"].iter().find_map(|t| s.child(t)?.value.as_deref());
            escape(&clean(title.unwrap_or("Untitled source")))
        });
        // quoted text sits at different depths in the versions of the format
        let (data, rest): (Vec<&Node>, Vec<&Node>) =
            n.children.iter().partition(|c| c.tag == "DATA" && c.value.is_none());
        let rest = data.iter().flat_map(|d| &d.children).chain(rest);
        bullet(name, &title.unwrap_or_else(|| self.value(n)), &self.list(rest, depth + 1))
    }

    fn media(&self, n: &Node, name: &str, depth: u32) -> String {
        let about: Vec<&Node> = n.children.iter().chain(self.target(n).into_iter().flat_map(|r| &r.children)).collect();
        let title = about.iter().find(|c| c.tag == "TITL").map(|t| t.text()).unwrap_or_default();
        let mut out = String::new();
        for f in about.iter().filter(|c| c.tag == "FILE") {
            let own_title = f.child("TITL").map(Node::text).unwrap_or_else(|| title.clone());
            let shown = match &f.file {
                Some(path) => format!("![{}](<../{path}>)", escape(&own_title)),
                None => join([escape(&own_title), self.value(f)], ": "),
            };
            out += &bullet(name, &shown, &self.list(f.children.iter().filter(|c| c.tag != "TITL"), depth + 1));
        }
        let rest = about.into_iter().filter(|c| !["FILE", "TITL"].contains(&c.tag.as_str()));
        let rest = self.list(rest, depth + 1);
        if out.is_empty() { bullet(name, &escape(&title), &rest) } else { out + &indent_under(&rest) }
    }

    /// Everything known about a person, minus what the top of their file already says
    pub fn person(&self, p: &Person) -> String {
        // a link to a relative without anything to say about it
        let bare_link = |n: &Node| {
            ["FAMS", "FAMC", "HUSB", "WIFE", "CHIL", "CHLD"].contains(&n.tag.as_str()) && n.children.is_empty()
        };
        let same = |n: &Node, text: &Option<String>| n.children.is_empty() && Some(n.text()) == *text;

        let mut names = Vec::new();
        let mut own = Vec::new();
        let mut first = std::collections::HashSet::new();
        for n in &p.node.children {
            if bare_link(n) || (n.tag == "SEX" && n.children.is_empty()) {
                continue;
            }
            let mut n = n.clone();
            let is_first = first.insert(n.tag.clone());
            match n.tag.as_str() {
                "NAME" => {
                    let name = clean(&n.value.clone().unwrap_or_default().replace('/', " "));
                    if is_first && (name.is_empty() || name == p.name) {
                        n.value = None;
                        n.children.retain(|c| {
                            !(["GIVN", "SURN", "SPFX"].contains(&c.tag.as_str()) && c.children.is_empty())
                                && !(c.tag == "_MARNM" && same(c, &p.married_name))
                        });
                        names.append(&mut n.children);
                    } else {
                        names.push(n);
                    }
                    continue;
                }
                "FAMC" => {
                    n.children.retain(|c| c.tag != "PEDI" || !c.children.is_empty()); // see undrawn_family
                    if n.children.is_empty() {
                        continue;
                    }
                }
                "BIRT" | "DEAT" => {
                    let birth = n.tag == "BIRT";
                    let (date, place) =
                        if birth { (&p.birth_date, &p.birth_place) } else { (&p.death_date, &p.death_place) };
                    n.children.retain(|c| !(c.tag == "DATE" && same(c, date) || c.tag == "PLAC" && same(c, place)));
                    if n.children.is_empty() {
                        continue;
                    }
                }
                _ => {}
            }
            own.push(n);
        }

        let is_event = |n: &Node| EVENTS.contains_key(n.tag.as_str());
        let mut timeline: Vec<(&Node, String)> =
            own.iter().filter(|n| is_event(n)).map(|n| (n, String::new())).collect();
        let mut families = String::new();
        let mut other_parents = String::new();
        for f in &self.gedcom.families {
            if f.partners().contains(&p.id.as_str()) {
                let partner = self.people(f.partners().into_iter().filter(|id| *id != p.id));
                let items = f.node.children.iter().filter(|n| !bare_link(n));
                let (events, rest): (Vec<&Node>, Vec<&Node>) = items.partition(|n| is_event(n));
                timeline.extend(events.into_iter().map(|n| (n, partner.clone())));
                let title = if partner.is_empty() { "Family".into() } else { format!("Family with {partner}") };
                families += &section(&title, self.list(rest, 0));
            }
            if f.children.contains(&p.id) {
                other_parents += &self.undrawn_family(f, p);
            }
        }
        let when = |n: &Node| n.child("DATE").and_then(|d| year_of(d.value.as_deref()?)).unwrap_or(i32::MAX);
        timeline.sort_by_key(|(n, _)| when(n));
        let events: String = timeline.iter().map(|(n, partner)| self.event(n, partner, 0)).collect();

        let pick = |tags: &'static [&str]| own.iter().filter(|n| tags.contains(&n.tag.as_str()));
        // short remarks as a list would do too, but notes can be pages long
        let notes = pick(&["NOTE", "SNOTE"]).map(|n| {
            let inside = self.target(n).into_iter().flat_map(|r| &r.children);
            let rest = inside.chain(&n.children).filter(|c| !["MIME", "LANG"].contains(&c.tag.as_str()));
            join([self.value(n), self.list(rest, 1)], "\n\n") + "\n\n"
        });
        let rest = own.iter().filter(|n| !is_event(n) && !["NOTE", "SNOTE", "SOUR", "OBJE"].contains(&n.tag.as_str()));
        [
            section("Names", self.list(&names, 0)),
            section("Life events", events),
            section("Notes", notes.collect()),
            section("Sources", pick(&["SOUR"]).map(|n| self.citation(n, "", 0)).collect()),
            section("Media", pick(&["OBJE"]).map(|n| self.media(n, "", 0)).collect()),
            section("Other parents", other_parents),
            section("More", self.list(rest, 0)),
            families,
        ]
        .concat()
    }

    /// Adoptive or foster parents, and siblings of unknown parents: families the tree does not draw
    fn undrawn_family(&self, f: &Family, p: &Person) -> String {
        let siblings = || self.people(f.children.iter().map(String::as_str).filter(|c| *c != p.id));
        if f.partners().is_empty() {
            return bullet("Siblings", &siblings(), "");
        }
        if p.family.as_ref() == Some(&f.id) {
            return String::new();
        }
        let link = p.node.all("FAMC").find(|l| l.ptr.as_ref() == Some(&f.id));
        let kind = link.and_then(|l| l.child("PEDI")).map(|n| self.value(n)).unwrap_or_default();
        let kind = if kind.is_empty() { "Parents".into() } else { sentence(&format!("{kind} parents")) };
        bullet(&kind, &self.people(f.partners()), &bullet("Siblings", &siblings(), ""))
    }

    /// Records that belong to no person: file header, sources, unused notes, ...
    pub fn about(&self) -> String {
        fn pointers<'b>(n: &'b Node, out: &mut std::collections::HashSet<&'b str>) {
            out.extend(n.ptr.as_deref());
            n.children.iter().for_each(|c| pointers(c, out));
        }
        let mut used = std::collections::HashSet::new();
        let people = self.gedcom.persons.iter().map(|p| &p.node);
        people.chain(self.gedcom.families.iter().map(|f| &f.node)).for_each(|n| pointers(n, &mut used));

        let lost_families = self.gedcom.families.iter().filter(|f| f.partners().is_empty() && f.children.is_empty());
        let mut out = String::new();
        for r in self.gedcom.others.iter().chain(lost_families.map(|f| &f.node)) {
            let shared = ["NOTE", "SNOTE", "OBJE"].contains(&r.tag.as_str());
            if shared && r.xref.as_deref().is_some_and(|x| used.contains(x)) {
                continue; // written out in full where it is used
            }
            let title = r.child("TITL").or(r.child("NAME")).filter(|t| t.children.is_empty());
            let name = title.map(|t| escape(&t.text())).filter(|t| !t.is_empty());
            let heading = name.map_or_else(|| label(&r.tag), |n| format!("{}: {n}", label(&r.tag)));
            let rest = r.children.iter().filter(|c| !title.is_some_and(|t| std::ptr::eq(t, *c)));
            out += &section(&heading, join([self.value(r), self.list(rest, 0)], "\n\n"));
        }
        out
    }
}

fn indent_under(nested: &str) -> String {
    nested.lines().map(|l| format!("  {l}\n")).collect()
}

fn date_text(n: &Node) -> String {
    let part = |tag| n.child(tag).map(|c| escape(&c.text())).unwrap_or_default();
    let phrase = part("PHRASE");
    let phrase = if phrase.is_empty() { phrase } else { format!("({phrase})") };
    let date = escape(&readable_date(n.value.as_deref().unwrap_or_default()));
    join([join([date, part("TIME")], ", "), phrase], " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_well() {
        for (date, text) in [
            ("BET 1 JAN 1890 AND 1899", "between 1 Jan 1890 and 1899"),
            ("@#DJULIAN@ 25 DEC 1899", "25 Dec 1899 (Julian calendar)"),
            ("HEBREW 2 TVT 5758", "2 Tevet 5758 (Hebrew calendar)"),
            ("INT 1900 (WWI era)", "1900 (WWI era)"),
        ] {
            assert_eq!(readable_date(date), text);
        }
        assert_eq!(year_of("44 BCE"), None);
        assert_eq!(year_of("100 B.C."), Some(-100));
        assert_eq!(year_of("BET 24 JUN 1958 AND 1960"), Some(1958));
    }

    #[test]
    fn texts_stay_as_written() {
        assert_eq!(escape("*Not* a [[link]]"), r"\*Not\* a \[\[link\]\]");
        assert_eq!(escape("# no heading\n- no list\n1. no list"), "\\# no heading\n\\- no list\n1\\. no list");
        assert_eq!(escape("3.5 ha\n+1 555\n-- x"), "3.5 ha\n+1 555\n\\-- x");
        assert_eq!(escape("see https://example.com/a_b"), "see <https://example.com/a_b>");
        assert_eq!(escape("<p>One &amp; two</p><p>three</p>"), "One & two\nthree");
    }
}
