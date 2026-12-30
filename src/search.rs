//! Finding things in the whole tree: words in all of its files, and where and when the families lived.

use crate::dates::year_of;
use crate::log;
use crate::names;
use crate::parts::count as counted;
use crate::project::{self, ABOUT, PEOPLE, RESEARCH, RESOURCES, SOURCES, fold};
use crate::research::Reader;
use crate::web::wrapped;
use std::cmp::Reverse;
use std::collections::BTreeMap;

/// How many files are told at once, and how many lines of each
const FILES: usize = 20;
const LINES: usize = 4;
/// How many places and surnames are told
const PLACES: usize = 40;

/// A word that is looked for, also in other spellings if it is a name
pub struct Word {
    text: String,
    sound: Option<String>,
}

impl Word {
    pub fn all(typed: &str) -> Vec<Word> {
        let words = typed.split_whitespace().map(|word| Word { text: fold(word), sound: names::sound(word) });
        words.filter(|word| !word.text.is_empty()).collect()
    }

    pub fn is_in(&self, folded: &str) -> bool {
        folded.contains(&self.text)
    }

    /// Is there a name that may be the same in another spelling? Names have a capital letter.
    pub fn sounds_in(&self, text: &str) -> bool {
        let mut names = text.split(|c: char| !c.is_alphabetic()).filter(|w| w.starts_with(char::is_uppercase));
        self.sound.is_some() && names.any(|name| names::sound(name) == self.sound)
    }
}

/// How often something was in each half of a century
#[derive(Default)]
struct Times {
    count: usize,
    halves: BTreeMap<i32, usize>,
    names: BTreeMap<String, usize>,
}

impl Times {
    fn add(&mut self, date: &Option<String>, name: &str) {
        self.count += 1;
        if let Some(year) = date.as_deref().and_then(year_of) {
            *self.halves.entry(year.div_euclid(50) * 50).or_default() += 1;
        }
        if !name.is_empty() {
            *self.names.entry(name.into()).or_default() += 1;
        }
    }

    fn told(&self) -> String {
        let halves = self.halves.iter().map(|(from, n)| format!("{from}–{}: {n}", from + 49));
        let mut names: Vec<_> = self.names.iter().collect();
        names.sort_by_key(|(_, n)| Reverse(**n));
        let names: Vec<&str> = names.iter().take(5).map(|(name, _)| name.as_str()).collect();
        let parts = [halves.collect::<Vec<_>>().join(", "), names.join(", ")];
        let parts: Vec<String> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        format!("{}{}{}", self.count, if parts.is_empty() { "" } else { "; " }, parts.join("; "))
    }
}

/// The largest first, one on each line
fn largest(all: BTreeMap<String, Times>) -> String {
    let mut all: Vec<_> = all.into_iter().collect();
    all.sort_by_key(|(_, times)| Reverse(times.count));
    let more = all.len().saturating_sub(PLACES);
    let lines: String = all.iter().take(PLACES).map(|(name, times)| format!("\n- {name}: {}", times.told())).collect();
    if more > 0 { format!("{lines}\n- and {more} more") } else { lines }
}

impl Reader {
    /// The files that have all of the words, with the lines where they are
    pub fn search(&self, typed: &str) -> Result<String, String> {
        let words = Word::all(typed);
        if words.is_empty() {
            return Err("Give the words to search for.".into());
        }
        let dir = &self.project.path;
        let files = [PEOPLE, SOURCES, RESOURCES, RESEARCH]
            .into_iter()
            .flat_map(|folder| project::markdown_files(&dir.join(folder)).into_iter().map(move |path| (folder, path)));
        let mut found = Vec::new();
        let mut alone = vec![0; words.len()];
        for (folder, path) in files.chain([("", dir.join(ABOUT))]) {
            // a file that can't be read is told by check_tree
            let Ok(text) = std::fs::read_to_string(&path) else { continue };
            let id = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let lines: Vec<(String, String)> = std::iter::once(id.clone())
                .chain(wrapped(&text).into_iter().filter(|line| line != "---"))
                .map(|line| (fold(&line), line))
                .collect();
            let exact: Vec<bool> = words.iter().map(|w| lines.iter().any(|(folded, _)| w.is_in(folded))).collect();
            let has: Vec<bool> = (words.iter().zip(&exact))
                .map(|(w, exact)| *exact || lines.iter().any(|(_, line)| w.sounds_in(line)))
                .collect();
            has.iter().zip(&mut alone).for_each(|(has, n)| *n += usize::from(*has));
            if has.contains(&false) {
                continue;
            }
            let count = |(folded, line): &(String, String)| {
                words.iter().filter(|w| w.is_in(folded) || w.sounds_in(line)).count()
            };
            let mut best: Vec<(usize, usize)> =
                lines.iter().enumerate().skip(1).map(|(i, line)| (i, count(line))).filter(|(_, n)| *n > 0).collect();
            best.sort_by_key(|(_, n)| Reverse(*n));
            let together = best.first().is_some_and(|(_, n)| *n == words.len()) || count(&lines[0]) == words.len();
            let more = best.len().saturating_sub(LINES);
            best.truncate(LINES);
            best.sort();
            let mut told = match folder {
                PEOPLE => format!("Person [[{id}]]"),
                SOURCES => format!("Source [[{id}]]"),
                RESOURCES => format!("Resource {id}, in `list_resources`"),
                RESEARCH if log::is_log(&path) => {
                    let log = self.project.logs.iter().find(|log| log.id == id);
                    match log.map(|log| log.about.as_str()).filter(|about| !about.is_empty()) {
                        Some(about) => format!("Research about [[{about}]], in `read_person`"),
                        None => "Research about the whole tree, in `read_progress`".into(),
                    }
                }
                RESEARCH => format!("Note \"{id}\", in `read_notes`"),
                _ => "About the tree".into(),
            };
            best.iter().for_each(|(i, _)| told += &format!("\n  {}", lines[*i].1.trim()));
            if more > 0 {
                told += &format!("\n  … and {more} more lines");
            }
            found.push(((exact.contains(&false), !together), told));
        }
        if found.is_empty() {
            let alone: Vec<String> =
                typed.split_whitespace().zip(alone).map(|(word, n)| format!("{word}: {n}")).collect();
            return Ok(format!("No file has all of these words. Files with each alone: {}.", alone.join(", ")));
        }
        found.sort_by_key(|(rank, _)| *rank);
        let other = found.iter().filter(|((other, _), _)| *other).count();
        let mut text = format!("{}.", counted(found.len(), "file", "files"));
        if other > 0 {
            text +=
                &format!(" Of these, {other} at the end only with a name that may be the same in another spelling.");
        }
        if found.len() > FILES {
            text += &format!(" The first {FILES} are below, more words give fewer.");
        }
        found.iter().take(FILES).for_each(|(_, told)| text += &format!("\n\n{told}"));
        Ok(text)
    }

    /// Where and when the families lived, to choose places to search
    pub fn origins(&self) -> String {
        let (mut regions, mut places, mut families) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let (mut without, mut spelled) = (0, BTreeMap::<String, BTreeMap<&str, usize>>::new());
        // women's and foreign forms count for the same family
        let surname = |name: &'_ str| {
            let (_, last) = name.rsplit_once(' ')?;
            Some((names::sound(last).unwrap_or_else(|| fold(last)), last.to_string()))
        };
        for p in &self.project.people {
            if let Some((sound, _)) = surname(&p.name) {
                let last = p.name.rsplit(' ').next().unwrap_or_default();
                *spelled.entry(sound).or_default().entry(last).or_default() += 1;
            }
        }
        let family = |sound: &str| {
            let mut forms: Vec<_> = spelled.get(sound).into_iter().flatten().collect();
            forms.sort_by_key(|(_, n)| Reverse(**n));
            forms.iter().take(4).map(|(name, _)| **name).collect::<Vec<_>>().join("/")
        };
        for p in &self.project.people {
            let name = surname(&p.name).map(|(sound, _)| family(&sound)).unwrap_or_default();
            if !name.is_empty() {
                let date = if p.born.is_some() { &p.born } else { &p.died };
                families.entry(name.clone()).or_insert_with(Times::default).add(date, "");
            }
            let known = [(&p.birthplace, &p.born), (&p.deathplace, &p.died)];
            without += usize::from(known.iter().all(|(place, _)| place.is_none()));
            for (place, date) in known {
                let parts = place.as_deref().unwrap_or_default().split(',').map(str::trim);
                let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
                let Some(region) = parts.last() else { continue };
                regions.entry(region.to_string()).or_insert_with(Times::default).add(date, "");
                places.entry(parts.join(", ")).or_insert_with(Times::default).add(date, &name);
            }
        }
        if places.is_empty() && families.is_empty() {
            return "The tree has no places and no surnames yet. Ask the user where the family comes from.".into();
        }
        format!(
            "Where and when the families lived, from births and deaths, with how many in each half of a century.\n\n\
             Last part of the place, mostly the country:{}\n\nPlaces, with surnames:{}\n\nSurnames, with their \
             spellings:{}\n\nPeople without any place: {without} of {}.",
            largest(regions),
            largest(places),
            largest(families),
            self.project.people.len()
        )
    }

    /// The spellings of a name that are in the tree, and those that a record could have
    pub fn variants(&self, name: &str) -> Result<String, String> {
        let name = name.split_whitespace().last().ok_or("Give a surname.")?;
        let sound = names::sound(name);
        let mut known = BTreeMap::<&str, usize>::new();
        for p in &self.project.people {
            let all = [Some(&p.name), p.married_name.as_ref()].into_iter().flatten();
            let words = all.flat_map(|name| name.split(|c: char| !c.is_alphabetic()));
            words
                .filter(|w| sound.is_some() && names::sound(w) == sound)
                .for_each(|w| *known.entry(w).or_default() += 1);
        }
        let known: Vec<String> = known.iter().map(|(name, n)| format!("{name} ({n})")).collect();
        let known = if known.is_empty() { "none".into() } else { known.join(", ") };
        let made = match names::spellings(name) {
            Some(made) => {
                let lines = made.iter().map(|(language, names)| format!("\n- {language}: {}", names.join(", ")));
                format!(
                    "Forms that records of Lithuania, Poland and Russia may have, for men and women. They are made by \
                     rules, so some never existed:{}",
                    lines.collect::<String>()
                )
            }
            None => "Heartwood has no rules for the language of this name. Think of the spellings yourself: without \
                     accents, by ear, translated, and with letters that are easily misread."
                .into(),
        };
        Ok(format!(
            "Like this in the tree, perhaps the same name: {known}\n\n{made}\n\nIf an index can search for the beginning of \
             a name, that finds most of them at once. A similar name is no evidence for the same family."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn tree() -> (tempfile::TempDir, Reader) {
        let dir = tempfile::tempdir().unwrap();
        crate::import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged")))
            .unwrap();
        let person = "---\nname: Ona Petrauskienė\nborn: 1880\nbirthplace: Simnas, Lithuania\n---\nWeaver in Hull.\n";
        std::fs::write(dir.path().join("people/Ona.md"), person).unwrap();
        let person = "---\nname: Jan Piotrowski\nborn: 1845\nbirthplace: Simnas , Lithuania\n---\n";
        std::fs::write(dir.path().join("people/Jan.md"), person).unwrap();
        std::fs::create_dir_all(dir.path().join("research")).unwrap();
        std::fs::write(dir.path().join("research/Hull.md"), "Registers of Hull begin in 1837.\n").unwrap();
        let log = "---\nperson: \"[[Ona]]\"\n---\n## Notes\n- Registers of Hull were wet.\n";
        std::fs::write(dir.path().join("research/Ona - research.md"), log).unwrap();
        let reader = Reader::open(dir.path()).unwrap();
        (dir, reader)
    }

    #[test]
    fn words_in_all_files() {
        let (_dir, reader) = tree();
        let found = reader.search("hull registers").unwrap();
        assert!(found.starts_with("2 files."), "{found}");
        assert!(found.contains("Note \"Hull\"") && found.contains("Research about [[Ona]]"), "{found}");
        let found = reader.search("petrausk simnas").unwrap();
        assert!(found.contains("Person [[Ona]]\n  name: Ona Petrauskienė"), "{found}");
        let found = reader.search("Петровский").unwrap();
        assert!(found.contains("[[Ona]]") && found.contains("[[Jan]]") && found.contains("Of these, 2"), "{found}");
        let none = reader.search("weaver 1837").unwrap();
        assert!(none.contains("weaver: 1, 1837: 1"), "{none}");
        assert!(reader.search(" ").is_err());
    }

    #[test]
    fn where_families_lived() {
        let (_dir, reader) = tree();
        let text = reader.origins();
        assert!(text.contains("- Lithuania: 2; 1800–1849: 1, 1850–1899: 1"), "{text}");
        assert!(text.contains("- Simnas, Lithuania: 2; 1800–1849: 1, 1850–1899: 1; Petrauskienė/Piotrowski"), "{text}");
        assert!(text.contains("- France: 1") && text.contains("- Arras, France: 1"), "{text}");
    }

    #[test]
    fn spellings_in_the_tree() {
        let (_dir, reader) = tree();
        let text = reader.variants("Petrauskas").unwrap();
        assert!(text.contains("Petrauskienė (1), Piotrowski (1)") && text.contains("Петровский"), "{text}");
        assert!(reader.variants("Oakley").unwrap().contains("no rules"));
        assert!(reader.variants("").is_err());
        assert!(reader.find_people("Petrauskas").contains("another spelling"));
        assert!(reader.find_people("Jan Petrauskas").contains("[[Jan]]"));
    }
}
