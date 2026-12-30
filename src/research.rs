//! What the agent gets to see of a tree: living people without their names, and what looks wrong.

use crate::dates::{this_year, year_of};
use crate::kin::Kin;
use crate::log::{self, Log};
use crate::progress::{self, Progress, Stage};
use crate::project::{self, PEOPLE, Person, Project, RESOURCES, SOURCES, Source};
use crate::proposals::{Proposal, State};
use crate::settings::local_dir;
use crate::tree::{display_name, years};
use crate::web;
use regex::Regex;
use serde_json::json;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// Someone born this long ago is not alive
const LONGEST_LIFE: i32 = 110;
/// Nobody becomes a parent before
const YOUNGEST_PARENT: i32 = 13;
/// Nor after, with some years to spare
const OLDEST_MOTHER: i32 = 60;
const OLDEST_FATHER: i32 = 90;

const SHOWN: &str = "shown.json";

pub struct Reader {
    pub project: Project,
    kin: Kin,
    /// Who may be alive
    alive: Vec<bool>,
    /// Who is not to be named
    hidden: Vec<bool>,
}

/// The latest year in which each can have been born, by their own birth or by the dates of their relatives
fn latest_births(people: &[Person], this_year: i32) -> Vec<i32> {
    let year = |date: &Option<String>| date.as_deref().and_then(year_of);
    let mut latest: Vec<i32> = people.iter().map(|p| year(&p.born).unwrap_or(i32::MAX)).collect();
    let died: Vec<Option<i32>> = people.iter().map(|p| year(&p.died)).collect();
    // each round goes one generation further, and a loop of ancestors must end too
    for _ in 0..people.len() {
        let mut changed = false;
        let mut limit = |latest: &mut Vec<i32>, i: usize, year: i32| {
            if people[i].born.is_none() && year < latest[i] && year > this_year - 40 * LONGEST_LIFE {
                (latest[i], changed) = (year, true);
            }
        };
        for (i, p) in people.iter().enumerate() {
            for &parent in &p.parents {
                let mother = people[parent].sex.as_deref() == Some("F");
                let own = latest[i];
                limit(&mut latest, parent, own.saturating_sub(YOUNGEST_PARENT));
                let oldest = latest[parent].saturating_add(if mother { OLDEST_MOTHER } else { OLDEST_FATHER });
                limit(&mut latest, i, oldest);
                if let Some(died) = died[parent] {
                    limit(&mut latest, i, died + 1); // a father can die before the birth
                }
            }
            for &partner in &p.partners {
                if let Some(died) = died[partner] {
                    limit(&mut latest, i, died - YOUNGEST_PARENT);
                }
            }
        }
        if !changed {
            break;
        }
    }
    latest
}

/// Without a death, everyone may be alive who is not too old for it
fn living(people: &[Person], this_year: i32) -> Vec<bool> {
    let latest = latest_births(people, this_year);
    people.iter().zip(latest).map(|(p, born)| !p.deceased && born > this_year - LONGEST_LIFE).collect()
}

/// Who may be alive and why, the oldest first: they are the likeliest to have died without the tree saying so
pub fn may_be_alive(people: &[Person]) -> Vec<(&Person, String)> {
    let now = this_year();
    let mut found: Vec<_> = people.iter().zip(latest_births(people, now)).collect();
    found.retain(|(p, latest)| !p.deceased && *latest > now - LONGEST_LIFE);
    found.sort_by_key(|(_, latest)| *latest);
    let why = |p: &Person, latest| match p.born {
        Some(_) if latest < i32::MAX => format!("No death in the tree. Would be about {} years old", now - latest),
        _ => "No death and no birth year in the tree".into(),
    };
    found.into_iter().map(|(p, latest)| (p, why(p, latest))).collect()
}

/// Whom the user shows to the AI although they may be alive. It is not a fact about them, so it stays out of the tree.
pub fn shown(tree: &Path) -> Vec<String> {
    let text = local_dir(tree).ok().and_then(|dir| std::fs::read_to_string(dir.join(SHOWN)).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub fn set_shown(tree: &Path, ids: &[String]) -> Result<(), String> {
    let dir = local_dir(tree)?;
    let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(SHOWN), json!(ids).to_string()));
    written.map_err(|e| format!("Could not write to {}: {e}", dir.display()))
}

/// Who is hidden from the agent, unless the program was told to show everyone
pub fn hidden(people: &[Person], shown: &[String]) -> Vec<bool> {
    let alive = living(people, this_year());
    people.iter().zip(alive).map(|(p, alive)| alive && !shown.contains(&p.id)).collect()
}

/// A living person's name for the agent
fn token(id: &str) -> String {
    format!("living-{:08x}", hash(id) as u32)
}

/// The agent's text for the user, who may see everyone
pub fn with_living(text: &str, people: &[Person]) -> String {
    if !text.contains("living-") {
        return text.into();
    }
    people.iter().fold(text.to_string(), |text, p| {
        let token = token(&p.id);
        text.replace(&format!("[[{token}]]"), &token).replace(&token, &format!("[[{}]]", p.id))
    })
}

/// The same in every run (FNV-1a)
pub fn hash(text: impl AsRef<[u8]>) -> u64 {
    text.as_ref().iter().fold(0xcbf29ce484222325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3))
}

pub fn without_names<'a>(text: &str, names: impl Iterator<Item = &'a str>) -> String {
    let mut names: Vec<&str> = names.filter(|name| name.chars().count() > 3 && text.contains(name)).collect();
    names.sort_by_key(|name| std::cmp::Reverse(name.len())); // "Ann Reed 2" before "Ann Reed"
    names.iter().fold(text.to_string(), |text, name| text.replace(name, "(living person)"))
}

static LIVING_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[[^\[\]\n]*\(living person\)[^\[\]\n]*\]\]").unwrap());

impl Reader {
    pub fn open(dir: &Path, show_living: bool) -> Result<Self, String> {
        let project = project::open(dir)?;
        let kin = Kin::new(&project.people, |_| true);
        let alive = living(&project.people, this_year());
        let shown = shown(dir);
        let hidden = project.people.iter().zip(&alive);
        let hidden = hidden.map(|(p, alive)| *alive && !show_living && !shown.contains(&p.id)).collect();
        Ok(Reader { project, kin, alive, hidden })
    }

    fn people(&self) -> &[Person] {
        &self.project.people
    }

    /// What the agent calls someone
    pub fn refer(&self, i: usize) -> String {
        let id = &self.people()[i].id;
        if self.hidden[i] { token(id) } else { id.clone() }
    }

    /// What the agent calls a source: its title may name someone
    fn refer_source(&self, id: &str) -> String {
        if self.without_living(id) == id { id.into() } else { format!("source-{:08x}", hash(id) as u32) }
    }

    pub fn find_source(&self, name: &str) -> Option<&Source> {
        let wanted = project::key(project::link_target(name));
        self.project.sources.iter().find(|s| project::key(&self.refer_source(&s.id)) == wanted)
    }

    /// Someone by what the agent calls them
    pub fn find(&self, name: &str) -> Result<usize, String> {
        let wanted = project::key(project::link_target(name));
        let found = (0..self.people().len()).find(|i| project::key(&self.refer(*i)) == wanted);
        found.ok_or_else(|| format!("There is nobody called \"{name}\". Use find_people to get the exact id."))
    }

    /// Someone who may be written about
    pub fn find_open(&self, name: &str) -> Result<&Person, String> {
        let i = self.find(name)?;
        if self.hidden[i] {
            return Err(
                "This person may be alive and is hidden. In Heartwood, in the view Research, the user can say that \
                 they have died, or show them to you."
                    .into(),
            );
        }
        Ok(&self.people()[i])
    }

    /// Text without the names of living people
    fn without_living(&self, text: &str) -> String {
        let hidden = self.people().iter().zip(&self.hidden).filter(|(_, hidden)| **hidden);
        let text = without_names(text, hidden.flat_map(|(p, _)| [p.id.as_str(), p.name.as_str()]));
        // [[Ann Reed|our Annie]]
        LIVING_LINK.replace_all(&text, "(living person)").into_owned()
    }

    fn line(&self, i: usize) -> String {
        let p = &self.people()[i];
        if self.hidden[i] {
            return self.refer(i);
        }
        let name =
            if project::key(&p.id) == project::key(&p.name) { String::new() } else { format!(", {}", display_name(p)) };
        let years = Some(years(p)).filter(|y| !y.is_empty()).map(|y| format!(" ({y})")).unwrap_or_default();
        format!("[[{}]]{name}{years}{}", p.id, if p.verified { ", verified" } else { "" })
    }

    /// Who is not verified yet, with the generations above the one who was named, or above the youngest. First come
    /// their ancestors, generation by generation, then the others from the latest birth to the earliest.
    pub fn next(&self, from: Option<usize>) -> Vec<(usize, Option<usize>)> {
        let people = self.people();
        let mut above: Vec<Option<usize>> = vec![None; people.len()];
        let mut line: Vec<usize> = match from {
            Some(i) => vec![i],
            None if self.alive.contains(&true) => (0..people.len()).filter(|i| self.alive[*i]).collect(),
            None => (0..people.len()).filter(|i| self.kin.children(*i).is_empty()).collect(),
        };
        line.iter().for_each(|i| above[*i] = Some(0));
        let mut at = 0;
        while let Some(&i) = line.get(at) {
            for &parent in &people[i].parents {
                if above[parent].is_none() {
                    above[parent] = above[i].map(|above| above + 1);
                    line.push(parent);
                }
            }
            at += 1;
        }
        let mut others: Vec<usize> = (0..people.len()).filter(|i| above[*i].is_none()).collect();
        others.sort_by_key(|i| std::cmp::Reverse(people[*i].born.as_deref().and_then(year_of)));
        let open = line.into_iter().chain(others).filter(|i| !self.hidden[*i] && !people[*i].verified);
        open.map(|i| (i, above[i])).collect()
    }

    /// The same in the order in which to go on: first who was left in the middle or has an answer from the user, and
    /// last those who wait for the user or have nothing left to search
    fn in_turn(&self, from: Option<usize>, proposals: &[Proposal]) -> Vec<(usize, Option<usize>, Progress)> {
        let progress = progress::all(&self.project, proposals, &self.hidden);
        let last = progress::last_day(&self.project.logs);
        let rank = |i: usize| match (progress::log_of(&self.project, i), &progress[i]) {
            (Some(log), _) if log.answered => 0,
            (_, now) if now.is_ready() => 0,
            (_, now) if now.stage == Stage::Waiting => 2,
            (Some(log), _) if log.next.is_empty() => 3,
            (Some(log), _) if log.updated == last => 0,
            _ => 1,
        };
        let mut next = self.next(from);
        next.sort_by_key(|(i, _)| rank(*i));
        next.into_iter().map(|(i, above)| (i, above, progress[i].clone())).collect()
    }

    /// The same for the agent, who learns what was done about each
    pub fn next_people(&self, from: &str, proposals: &[Proposal]) -> Result<String, String> {
        let from = if from.is_empty() { None } else { Some(self.find(from)?) };
        let next = self.in_turn(from, proposals);
        let lines = next.iter().take(12).map(|(i, above, now)| {
            let above = above.filter(|above| *above > 0).map(|n| format!(", generation {n} above")).unwrap_or_default();
            let log = progress::log_of(&self.project, *i);
            let state = match now.missing() {
                missing if missing.is_empty() => "everything is proven in the file: propose the badge".into(),
                missing => format!("no evidence yet for: {}", missing.join(", ")),
            };
            let mut about = vec![format!("{}{above}", self.line(*i)), state];
            if self.people()[*i].parents.is_empty() {
                about.push("no parents in the tree".into());
            }
            if now.searched > 0 {
                about.push(format!("{} searches", now.searched));
            }
            if now.proposals + now.questions > 0 {
                about.push(format!("waits for the user ({})", now.caption()));
            }
            match log {
                Some(log) if log.answered => about.push("THE USER HAS ANSWERED, see read_person".into()),
                Some(log) if log.next.is_empty() && !log.updated.is_empty() => {
                    about.push("nothing more to search was left".into());
                }
                _ => {}
            }
            if let Some(log) = log.filter(|log| !log.next.is_empty()) {
                about.push(format!("next: {}", self.without_living(&log.next)));
            }
            about.join("; ")
        });
        let lines: Vec<String> = lines.collect();
        let hidden = self.hidden.iter().filter(|hidden| **hidden).count();
        Ok(format!(
            "{} people are not verified, {hidden} more may be alive and are hidden. Next:\n{}",
            next.len(),
            lines.join("\n")
        ))
    }

    /// Where the research stands, for an agent that knows nothing of earlier conversations
    pub fn progress(&self, proposals: &[Proposal]) -> Result<String, String> {
        let logs = &self.project.logs;
        let open = |log: &&Log| log.person.is_none_or(|i| !self.hidden[i]);
        let name = |log: &Log| match log.person {
            Some(i) => self.refer(i),
            None if log.about.is_empty() => "The whole tree".into(),
            None => self.without_living(&log.about),
        };
        let day = progress::last_day(logs);
        let mut text = self.overview();
        if day.is_empty() {
            text += "\n\nNobody has researched this tree yet.";
        } else {
            text += &format!("\n\nLast worked on, {day}:");
            for log in logs.iter().filter(open).filter(|log| log.updated == day) {
                let next =
                    if log.next.is_empty() { "nothing left to search".into() } else { format!("next: {}", log.next) };
                text += &format!("\n- {}: {}", name(log), self.without_living(&next));
            }
        }
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                text += &format!("\n\n{title}:");
                lines.iter().take(40).for_each(|line| text += &format!("\n- {}", self.without_living(line)));
            }
        };
        let answered = logs.iter().filter(open).filter(|log| log.answered).flat_map(|log| {
            let settled = log.questions.iter().filter_map(|q| Some((q.text.clone(), q.answer.clone()?)));
            settled.map(|(question, answer)| format!("{}: {question} Answer: {answer}", name(log))).collect::<Vec<_>>()
        });
        part("The user has answered", answered.collect());
        let asked = logs
            .iter()
            .filter(open)
            .flat_map(|log| log.open_questions().map(|q| format!("{}: {}", name(log), q.text)).collect::<Vec<_>>());
        part("Questions that wait for the user", asked.collect());
        let waiting = proposals.iter().filter(|p| p.state == State::Waiting).count();
        text += &format!("\n\nProposals that wait for the user: {waiting}. `list_proposals` has all of them.\n\n");
        Ok(text + &self.next_people("", proposals)?)
    }

    /// What was done about someone so far
    fn log(&self, i: usize) -> String {
        let Some(log) = progress::log_of(&self.project, i) else { return String::new() };
        let mut text = format!("\n\nResearch so far, last on {}:", log.updated);
        for s in &log.searched {
            let url = if s.url.is_empty() { String::new() } else { format!(" {}", s.url) };
            text += &format!("\n- searched {}: {}{url}, {}: {}. {}", s.date, s.place, s.what, s.result, s.note);
        }
        for q in &log.questions {
            let answer =
                q.answer.as_ref().map_or("not answered yet".into(), |answer| format!("the user's answer: {answer}"));
            text += &format!("\n- question: {} ({answer})", q.text);
        }
        log.notes.iter().for_each(|note| text += &format!("\n- note: {note}"));
        if !log.next.is_empty() {
            text += &format!("\n- next: {}", log.next);
        }
        text
    }

    pub fn overview(&self) -> String {
        let (people, sources) = (self.people(), &self.project.sources);
        let count = |test: fn(&Person) -> bool| people.iter().filter(|p| test(p)).count();
        format!(
            "{}: {} people, {} of them verified, {} hidden because they may be alive. {} sources.\n\
             Without a birth date: {}. Without parents: {}.",
            self.project.name,
            people.len(),
            count(|p| p.verified),
            self.hidden.iter().filter(|h| **h).count(),
            sources.len(),
            count(|p| p.born.is_none()),
            count(|p| p.parents.is_empty()),
        )
    }

    pub fn find_people(&self, typed: &str) -> String {
        let found = (0..self.people().len()).filter(|i| {
            let p = &self.people()[*i];
            if self.hidden[*i] { typed.trim().is_empty() } else { project::found(typed, &p.name, &p.married_name) }
        });
        let found: Vec<usize> = found.collect();
        let lines: Vec<String> = found.iter().take(100).map(|i| self.line(*i)).collect();
        match found.len() {
            0 => "Nobody has these words in their name.".into(),
            n if n > 100 => format!("{}\n… and {} more. Search for a part of a name.", lines.join("\n"), n - 100),
            _ => lines.join("\n"),
        }
    }

    pub fn person(&self, name: &str) -> Result<String, String> {
        let i = self.find(name)?;
        let relatives = |label: &str, group: &[usize]| {
            let group: Vec<String> = group.iter().map(|q| self.line(*q)).collect();
            (!group.is_empty()).then(|| format!("{label}: {}", group.join("; ")))
        };
        let kin = &self.kin;
        let family = [
            relatives("parents", kin.parents(i)),
            relatives("partners", &kin.partners(i)),
            relatives("children", &kin.children(i)),
            relatives("siblings", &kin.siblings(i)),
        ];
        let family = family.into_iter().flatten().collect::<Vec<_>>().join("\n");
        if self.hidden[i] {
            return Ok(format!("{}: may be alive, so names and dates are hidden.\n{family}", self.refer(i)));
        }
        let p = &self.people()[i];
        let mut text = format!("id: {}\nname: {}\n", p.id, display_name(p));
        let facts = [
            ("married_name", &p.married_name),
            ("sex", &p.sex),
            ("born", &p.born),
            ("birthplace", &p.birthplace),
            ("died", &p.died),
            ("deathplace", &p.deathplace),
        ];
        for (key, value) in facts {
            if let Some(value) = value {
                text += &format!("{key}: {value}\n");
            }
        }
        if p.deceased && p.died.is_none() {
            text += "deceased: true\n";
        }
        text += match (p.verified, p.proven) {
            (true, _) => "verified: yes\n",
            (_, [true, true, true]) => {
                "verified: no, but the file has evidence for the name, the birth and the parents. If it holds, propose the \
                 badge now with `verify`.\n"
            }
            _ => "verified: no\n",
        };
        let note = project::note(&project::file(&self.project.path, PEOPLE, &p.id)?)?;
        let log = self.log(i);
        Ok(format!("{text}{family}\n\nNotes in the file:\n{}", self.without_living(&format!("{note}{log}"))))
    }

    pub fn sources(&self) -> String {
        let lines = self.project.sources.iter().map(|s| {
            let url = s.url.as_ref().map(|url| format!(", {url}")).unwrap_or_default();
            format!(
                "[[{}]], {}{url}, cited by {}",
                self.refer_source(&s.id),
                self.without_living(&s.title),
                s.cited_by.len()
            )
        });
        let lines: Vec<String> = lines.collect();
        if lines.is_empty() { "The tree has no sources yet.".into() } else { lines.join("\n") }
    }

    /// Attachments of the sources that may be shown
    pub fn source_files(&self) -> impl Iterator<Item = &String> {
        let named = |text: &str| self.without_living(text) != text;
        let open = self.project.sources.iter().filter(move |s| !named(&s.id) && !named(&s.title));
        open.filter_map(|s| s.file.as_ref())
    }

    pub fn resources(&self) -> Result<String, String> {
        let lines = self.project.resources.iter().map(|r| {
            let note = project::note(&project::file(&self.project.path, RESOURCES, &r.id)?)?;
            let url = r.url.as_deref().unwrap_or("no web address");
            let covers = r.covers.as_deref().unwrap_or("not said what");
            let login = match r.login || web::by_hand(url) {
                true if web::signs_in(r) => "\nIt needs the user's account: `open_page` says what to do.",
                true => "\nOnly the user can open it.",
                false => "",
            };
            Ok(format!("{}: {url}\nCovers: {covers}{login}\n{}", r.title, self.without_living(&note)))
        });
        let lines = lines.collect::<Result<Vec<_>, String>>()?;
        if lines.is_empty() {
            return Ok(
                "The user has listed no resources yet. Ask for some, or propose some with suggest_resource.".into()
            );
        }
        Ok(lines.join("\n\n"))
    }

    /// What was found in earlier research, or the titles
    pub fn notes(&self, title: &str) -> Result<String, String> {
        let name = |path: &PathBuf| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let files = log::notes(&self.project.path);
        if title.is_empty() {
            let titles: Vec<String> = files.iter().map(|path| self.without_living(&name(path))).collect();
            return Ok(if titles.is_empty() { "There are no notes yet.".into() } else { titles.join("\n") });
        }
        let path = files.iter().find(|path| self.without_living(&name(path)) == title);
        let path = path.ok_or_else(|| format!("There is no note \"{title}\"."))?;
        Ok(self.without_living(&project::note(path)?))
    }

    pub fn source(&self, name: &str) -> Result<String, String> {
        let s = self.find_source(name).ok_or_else(|| format!("There is no source \"{name}\"."))?;
        let texts = [
            ("author", &s.author),
            ("published", &s.published),
            ("kept at", &s.repository),
            ("url", &s.url),
            ("file", &s.file),
        ];
        let texts = texts.iter().filter_map(|(key, value)| Some(format!("{key}: {}\n", value.as_ref()?)));
        let cited: Vec<String> = s.cited_by.iter().map(|i| self.line(*i)).collect();
        let note = project::note(&project::file(&self.project.path, SOURCES, &s.id)?)?;
        let text = format!("title: {}\n{}cited by: {}\n\n{note}", s.title, texts.collect::<String>(), cited.join("; "));
        Ok(self.without_living(&text))
    }

    /// What can't be right, or hardly
    pub fn check(&self) -> String {
        let people = self.people();
        let year = |date: &Option<String>| date.as_deref().and_then(year_of);
        let named = |i: usize| self.refer(i);
        let (mut wrong, mut unlikely) = (Vec::new(), Vec::new());
        for (i, p) in people.iter().enumerate().filter(|(i, _)| !self.hidden[*i]) {
            let (born, died) = (year(&p.born), year(&p.died));
            if let (Some(born), Some(died)) = (born, died) {
                if died < born {
                    wrong.push(format!("{}: died {died}, before the birth in {born}", named(i)));
                } else if died - born > LONGEST_LIFE {
                    unlikely.push(format!("{}: would have lived {} years", named(i), died - born));
                }
            }
            for &parent in p.parents.iter().filter(|q| !self.hidden[**q]) {
                let q = &people[parent];
                let Some(born) = born else { continue };
                let mother = q.sex.as_deref() == Some("F");
                if let Some(age) = year(&q.born).map(|parent| born - parent) {
                    if age < YOUNGEST_PARENT {
                        wrong.push(format!("{}: born when {} was {age}", named(i), named(parent)));
                    } else if age > if mother { 50 } else { 75 } {
                        unlikely.push(format!("{}: born when {} was {age}", named(i), named(parent)));
                    }
                }
                // a father can die before the birth
                if let Some(died) = year(&q.died).filter(|died| born > died + i32::from(!mother)) {
                    wrong.push(format!("{}: born {born}, after {} died in {died}", named(i), named(parent)));
                }
            }
        }

        let mut same: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, p) in people.iter().enumerate().filter(|(i, p)| !self.hidden[*i] && p.name.contains(' ')) {
            same.entry(project::fold(&p.name)).or_default().push(i);
        }
        let mut twice = Vec::new();
        for group in same.values() {
            for (at, &a) in group.iter().enumerate() {
                for &b in &group[at + 1..] {
                    let near = |a: Option<i32>, b: Option<i32>| a.zip(b).is_none_or(|(a, b)| (a - b).abs() <= 2);
                    let (p, q) = (&people[a], &people[b]);
                    if near(year(&p.born), year(&q.born)) && near(year(&p.died), year(&q.died)) {
                        twice.push(format!("{} and {}", self.line(a), self.line(b)));
                    }
                }
            }
        }
        twice.sort();

        let mut cited = vec![false; people.len()];
        self.project.sources.iter().flat_map(|s| &s.cited_by).for_each(|i| cited[*i] = true);
        let bare: Vec<String> = (0..people.len()).filter(|i| !cited[*i] && !self.hidden[*i]).map(named).collect();
        let files: Vec<String> = self.project.problems.iter().map(|text| self.without_living(text)).collect();
        let part = |title: &str, lines: &[String], most: usize| {
            let more = lines.len().saturating_sub(most);
            let list: String = lines.iter().take(most).map(|line| format!("- {line}\n")).collect();
            let more = if more > 0 { format!("- and {more} more\n") } else { String::new() };
            format!("{title}: {}\n{list}{more}\n", lines.len())
        };
        [
            part("Impossible", &wrong, 100),
            part("Unlikely", &unlikely, 60),
            part("Perhaps in the tree twice", &twice, 60),
            part("Files that need attention", &files, 40),
            part("People without a source", &bare, 20),
        ]
        .concat()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn born(year: Option<&str>, parents: &[usize]) -> Person {
        Person { born: year.map(String::from), parents: parents.to_vec(), ..Default::default() }
    }

    #[test]
    fn who_may_be_alive() {
        let dead = Person { deceased: true, ..born(Some("1990"), &[]) };
        let people = [
            born(Some("1990"), &[3]),
            dead,
            born(Some("1900"), &[]),
            born(None, &[4]), // could be 60
            born(None, &[]),
            born(Some("1925"), &[6]),
            born(None, &[7]), // born in 1912 at the latest, so 114 or more
            born(None, &[6]), // a loop
            born(None, &[]),
            born(None, &[2]),  // a father of 90 at the most, so 1990
            born(None, &[11]), // the mother died in 1910
            Person { died: Some("1910".into()), deceased: true, ..born(None, &[]) },
            Person { partners: vec![11], ..born(None, &[]) }, // married to her
        ];
        let alive = living(&people, 2026);
        assert_eq!(alive, [true, false, false, true, true, true, false, false, true, true, false, false, false]);
        let listed = may_be_alive(&people);
        assert!(listed[0].0.born.as_deref() == Some("1925") && listed[0].1.contains("years old"));
    }

    #[test]
    fn who_is_verified_next() {
        let dir = tempfile::tempdir().unwrap();
        crate::import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged")))
            .unwrap();
        let reader = Reader::open(dir.path(), false).unwrap();
        let next = reader.next(None);
        assert!(next.iter().all(|(i, _)| !reader.hidden[*i]) && next.iter().any(|(_, above)| *above == Some(1)));
        assert!(next.is_sorted_by_key(|(_, above)| above.unwrap_or(usize::MAX)));
        let everyone = Reader::open(dir.path(), true).unwrap();
        let rose = everyone.find("Rose Oakley").unwrap();
        assert_eq!(everyone.next(Some(rose))[0], (rose, Some(0)));
        assert_eq!(everyone.next(Some(rose)).len(), 17);
        let text = reader
            .next_people("", &[Proposal { person: "Thomas Oakley (1921)".into(), ..Default::default() }])
            .unwrap();
        assert!(!text.lines().nth(1).unwrap().contains("Thomas Oakley (1921)"), "waits: {text}");
    }
}
