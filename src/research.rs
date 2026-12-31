//! What the agent gets to see of a tree: the people, how far the research is, and what looks wrong.

use crate::dates::{this_year, year_of};
use crate::kin::Kin;
use crate::log::{self, Log};
use crate::progress::{self, Progress, Stage};
use crate::project::{self, PEOPLE, Person, Project, RESOURCES, SOURCES, Source};
use crate::proposals::{Proposal, State};
use crate::search::Word;
use crate::tree::{display_name, years};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Nobody gets older
const LONGEST_LIFE: i32 = 110;
/// Nobody becomes a parent before
const YOUNGEST_PARENT: i32 = 13;
/// Records of births stay closed for about as long
const CLOSED: i32 = 100;
/// Properties of a person that are told in words of our own
const TOLD: [&str; 12] = [
    "name",
    "married_name",
    "sex",
    "born",
    "birthplace",
    "died",
    "deathplace",
    "deceased",
    "verified",
    "parents",
    "partners",
    "person",
];

pub struct Reader {
    pub project: Project,
    kin: Kin,
}

/// The same in every run (FNV-1a)
pub fn hash(text: impl AsRef<[u8]>) -> u64 {
    text.as_ref().iter().fold(0xcbf29ce484222325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3))
}

impl Reader {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let project = project::open(dir)?;
        let kin = Kin::new(&project.people, |_| true);
        Ok(Reader { project, kin })
    }

    fn people(&self) -> &[Person] {
        &self.project.people
    }

    pub fn find_source(&self, name: &str) -> Option<&Source> {
        let wanted = project::key(project::link_target(name));
        self.project.sources.iter().find(|s| project::key(&s.id) == wanted)
    }

    /// Someone by what the agent calls them
    pub fn find(&self, name: &str) -> Result<usize, String> {
        let wanted = project::key(project::link_target(name));
        let found = self.people().iter().position(|p| project::key(&p.id) == wanted);
        found.ok_or_else(|| format!("There is nobody called \"{name}\". Use find_people to get the exact id."))
    }

    pub fn find_person(&self, name: &str) -> Result<&Person, String> {
        self.find(name).map(|i| &self.people()[i])
    }

    fn line(&self, i: usize) -> String {
        let p = &self.people()[i];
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
            None if people.is_empty() => Vec::new(),
            None => vec![self.kin.home(people)],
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
        let open = line.into_iter().chain(others).filter(|i| !people[*i].verified);
        open.map(|i| (i, above[i])).collect()
    }

    /// The same in the order in which to go on: first who was left in the middle or has an answer from the user, and
    /// last those who wait for the user or have nothing left to search
    fn in_turn(&self, from: Option<usize>, proposals: &[Proposal]) -> Vec<(usize, Option<usize>, Progress)> {
        let progress = progress::all(&self.project, proposals);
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
        // recent records are mostly closed, so they come after the older ones
        let recent = |i: usize| self.people()[i].born.as_deref().and_then(year_of) > Some(this_year() - CLOSED);
        next.sort_by_key(|(i, _)| (rank(*i), from != Some(*i) && recent(*i)));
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
                missing if missing.is_empty() => {
                    format!("everything is proven in the file: propose the badge{}", left_open(&now.gaps))
                }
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
                about.push(format!("next: {}", log.next));
            }
            about.join("; ")
        });
        let lines: Vec<String> = lines.collect();
        Ok(format!("{} people are not verified. Next:\n{}", next.len(), lines.join("\n")))
    }

    /// Where the research stands, for an agent that knows nothing of earlier conversations
    pub fn progress(&self, proposals: &[Proposal]) -> Result<String, String> {
        let logs = &self.project.logs;
        let name = |log: &Log| match log.person {
            Some(i) => self.people()[i].id.clone(),
            None if log.about.is_empty() => "The whole tree".into(),
            None => log.about.clone(),
        };
        let day = progress::last_day(logs);
        let mut text = self.overview();
        if day.is_empty() {
            text += "\n\nNobody has researched this tree yet.";
        } else {
            text += &format!("\n\nLast worked on, {day}:");
            for log in logs.iter().filter(|log| log.updated == day) {
                let next =
                    if log.next.is_empty() { "nothing left to search".into() } else { format!("next: {}", log.next) };
                text += &format!("\n- {}: {}", name(log), next);
            }
        }
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                text += &format!("\n\n{title}:");
                lines.iter().take(40).for_each(|line| text += &format!("\n- {}", line));
            }
        };
        let answered = logs.iter().filter(|log| log.answered).flat_map(|log| {
            let settled = log.questions.iter().filter_map(|q| Some((q.text.clone(), q.answer.clone()?)));
            settled.map(|(question, answer)| format!("{}: {question} Answer: {answer}", name(log))).collect::<Vec<_>>()
        });
        part("The user has answered", answered.collect());
        let asked = logs
            .iter()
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
            "{}: {} people, {} of them verified. {} sources.\n\
             Without a birth date: {}. Without parents: {}.",
            self.project.name,
            people.len(),
            count(|p| p.verified),
            sources.len(),
            count(|p| p.born.is_none()),
            count(|p| p.parents.is_empty()),
        )
    }

    pub fn find_people(&self, typed: &str) -> String {
        let people = self.people().iter().enumerate();
        let found = people.filter(|(_, p)| project::found(typed, &p.name, &p.married_name)).map(|(i, _)| i);
        let found: Vec<usize> = found.collect();
        let lines: Vec<String> = found.iter().take(100).map(|i| self.line(*i)).collect();
        let words = Word::all(typed);
        let similar = self.people().iter().enumerate().filter(|(i, p)| {
            let name = format!("{} {}", p.name, p.married_name.as_deref().unwrap_or_default());
            let has = |word: &Word| word.is_in(&project::fold(&name)) || word.sounds_in(&name);
            !words.is_empty() && !found.contains(i) && words.iter().all(has)
        });
        let similar: Vec<String> = similar.take(30).map(|(i, _)| self.line(i)).collect();
        let text = match found.len() {
            0 => "Nobody has these words in their name.".into(),
            n if n > 100 => format!("{}\n… and {} more. Search for a part of a name.", lines.join("\n"), n - 100),
            _ => lines.join("\n"),
        };
        if similar.is_empty() {
            return text;
        }
        format!("{text}\n\nPerhaps the same name in another spelling:\n{}", similar.join("\n"))
    }

    /// Relatives further away, generation by generation
    fn wider(&self, i: usize, generations: usize) -> String {
        const MOST: usize = 300;
        let (kin, mut seen) = (&self.kin, HashSet::from([i]));
        let mut text = String::new();
        let mut tell = |title: String, group: &[usize]| {
            // each with the parents, so that it is clear how they are related
            let line = |q: &usize| {
                let parents: Vec<&str> = kin.parents(*q).iter().map(|p| self.people()[*p].id.as_str()).collect();
                let of =
                    if parents.is_empty() { String::new() } else { format!("; child of {}", parents.join(" and ")) };
                format!("\n- {}{of}", self.line(*q))
            };
            if !group.is_empty() {
                let more = group.len().saturating_sub(MOST);
                text += &format!("\n\n{title}:{}", group.iter().take(MOST).map(line).collect::<String>());
                text += &if more > 0 { format!("\n- and {more} more") } else { String::new() };
            }
        };
        let step = |from: &[usize], to: &dyn Fn(usize) -> Vec<usize>, seen: &mut HashSet<usize>| -> Vec<usize> {
            from.iter().flat_map(|q| to(*q)).filter(|q| seen.insert(*q)).collect()
        };
        let (mut above, mut aunts) = (vec![i], Vec::new());
        for n in 1..=generations {
            above = step(&above, &|q| kin.parents(q).to_vec(), &mut seen);
            tell(format!("Ancestors, generation {n}"), &above);
            if n == 1 {
                aunts.clone_from(&above);
            }
        }
        let mut below = vec![i];
        for n in 1..=generations {
            below = step(&below, &|q| kin.children(q), &mut seen);
            tell(format!("Descendants, generation {n}"), &below);
        }
        let siblings = step(&[i], &|q| kin.siblings(q), &mut seen);
        tell("Brothers and sisters".into(), &siblings);
        if generations > 1 {
            tell("Their children".into(), &step(&siblings, &|q| kin.children(q), &mut seen));
            let aunts = step(&aunts, &|q| kin.siblings(q), &mut seen);
            tell("Uncles and aunts".into(), &aunts);
            tell("Cousins".into(), &step(&aunts, &|q| kin.children(q), &mut seen));
        }
        text
    }

    pub fn person(&self, name: &str, generations: usize, proposals: &[Proposal]) -> Result<String, String> {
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
        text += &match (p.verified, p.proven) {
            (true, _) => "verified: yes\n".into(),
            (_, [true, true, true]) => format!(
                "verified: no, but the file has evidence for the name, the birth and the parents. If it holds, propose the \
                 badge now with `verify`{}.\n",
                left_open(&progress::gaps(p, self.people()))
            ),
            _ => "verified: no\n".to_string(),
        };
        let file = project::document(&project::file(&self.project.path, PEOPLE, &p.id)?)?;
        // what the user or another program has added
        for (key, value) in file.properties.iter().filter(|(key, value)| !TOLD.contains(&&**key) && !value.is_empty()) {
            text += &format!("{key}: {value}\n");
        }
        let about = proposals.iter().filter(|q| progress::about(q, self.people()).contains(&i));
        let about: Vec<String> = about.map(|q| format!("#{} ({})", q.number, q.state.told())).collect();
        if !about.is_empty() {
            text += &format!("proposals, see `list_proposals`: {}\n", about.join(", "));
        }
        let (note, log) = (file.body.trim(), self.log(i));
        let wider = if generations > 0 { self.wider(i, generations.min(10)) } else { String::new() };
        Ok(format!("{text}{family}{wider}\n\nNotes in the file:\n{note}{log}"))
    }

    pub fn sources(&self) -> String {
        let lines = self.project.sources.iter().map(|s| {
            let url = s.url.as_ref().map(|url| format!(", {url}")).unwrap_or_default();
            format!("[[{}]], {}{url}, cited by {}", s.id, s.title, s.cited_by.len())
        });
        let lines: Vec<String> = lines.collect();
        if lines.is_empty() { "The tree has no sources yet.".into() } else { lines.join("\n") }
    }

    /// Attachments of the sources
    pub fn source_files(&self) -> impl Iterator<Item = &String> {
        self.project.sources.iter().filter_map(|s| s.file.as_ref())
    }

    pub fn resources(&self) -> Result<String, String> {
        let resources = &self.project.resources;
        let lines = resources.iter().map(|r| {
            let note = project::note(&project::file(&self.project.path, RESOURCES, &r.id)?)?;
            let url = r.url.as_deref().unwrap_or("no web address");
            let covers = r.covers.as_deref().unwrap_or("not said what");
            let login = if r.login {
                "\nIt needs the user's account, so it works only in the user's browser where they are signed in."
            } else {
                ""
            };
            Ok(format!("{}: {url}\nCovers: {covers}{login}\n{}", r.title, note))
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
            let titles: Vec<String> = files.iter().map(name).collect();
            return Ok(if titles.is_empty() { "There are no notes yet.".into() } else { titles.join("\n") });
        }
        // titles begin with a date, which is easily left out
        let like: Vec<&PathBuf> = files.iter().filter(|p| project::found(title, &name(p), &None)).collect();
        let path = files.iter().find(|path| name(path) == title).or(if like.len() == 1 { Some(like[0]) } else { None });
        let path = path.ok_or_else(|| {
            let titles: Vec<String> = files.iter().map(name).collect();
            format!(
                "There is no single note \"{title}\". `search_tree` finds words in all notes, and these are the titles:\n{}",
                titles.join("\n")
            )
        })?;
        project::note(path)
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
        Ok(text)
    }

    /// What can't be right, or hardly
    pub fn check(&self) -> String {
        let people = self.people();
        let year = |date: &Option<String>| date.as_deref().and_then(year_of);
        let named = |i: usize| people[i].id.clone();
        let (mut wrong, mut unlikely) = (Vec::new(), Vec::new());
        for (i, p) in people.iter().enumerate() {
            let (born, died) = (year(&p.born), year(&p.died));
            if let (Some(born), Some(died)) = (born, died) {
                if died < born {
                    wrong.push(format!("{}: died {died}, before the birth in {born}", named(i)));
                } else if died - born > LONGEST_LIFE {
                    unlikely.push(format!("{}: would have lived {} years", named(i), died - born));
                }
            }
            for &parent in &p.parents {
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
        for (i, p) in people.iter().enumerate().filter(|(_, p)| p.name.contains(' ')) {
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
        let bare: Vec<String> = (0..people.len()).filter(|i| !cited[*i]).map(named).collect();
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
            part("Files that need attention", &self.project.problems, 40),
            part("People without a source", &bare, 20),
        ]
        .concat()
    }
}

/// What to say in a proposal of the badge, which can be given all the same
fn left_open(gaps: &[&str]) -> String {
    if gaps.is_empty() { String::new() } else { format!(", and say in the reason: {}", gaps.join(", ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_verified_next() {
        let dir = tempfile::tempdir().unwrap();
        crate::import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged")))
            .unwrap();
        let reader = Reader::open(dir.path()).unwrap();
        let next = reader.next(None);
        assert!(next.iter().any(|(_, above)| *above == Some(1)));
        assert!(next.is_sorted_by_key(|(_, above)| above.unwrap_or(usize::MAX)));
        let rose = reader.find("Rose Oakley").unwrap();
        assert_eq!(reader.next(Some(rose))[0], (rose, Some(0)));
        assert_eq!(reader.next(Some(rose)).len(), 17);
        let text = reader
            .next_people("", &[Proposal { person: "Thomas Oakley (1921)".into(), ..Default::default() }])
            .unwrap();
        assert!(!text.lines().nth(1).unwrap().contains("Thomas Oakley (1921)"), "waits: {text}");
    }
}
