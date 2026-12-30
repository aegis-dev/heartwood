//! One name in many spellings: the same family is Petrauskas, Piotrowski and Петровский in the records of three
//! languages. `sound` tells whether two spellings may be one name, for any language, and `spellings` makes the forms
//! to search for. The rules for making them are for Lithuania and its neighbours; another region gets its own lines.

use crate::project::fold;

/// How a surname ends for a man: Lithuanian, Polish, Russian, and Russian as it is written in English
const ENDINGS: [[&str; 4]; 5] = [
    ["iauskas", "ewski", "евский", "evsky"],
    ["auskas", "owski", "овский", "ovsky"],
    ["inskas", "iński", "инский", "insky"],
    ["avičius", "owicz", "ович", "ovich"],
    ["evičius", "ewicz", "евич", "evich"],
];
/// Beginnings that differ by more than the letters
const ROOTS: [[&str; 3]; 7] = [
    ["petr", "piotr", "петр"],
    ["kazl", "kozł", "козл"],
    ["kaval", "kowal", "ковал"],
    ["jurg", "jerz", "юрг"],
    ["step", "szczep", "степ"],
    ["grig", "grzeg", "григ"],
    ["sim", "szym", "сим"],
];
/// How a surname ends for a woman, and for a man of the same family
const WOMEN: [(&str, &str); 13] = [
    ("ičienė", "ičius"),
    ("ičiūtė", "ičius"),
    ("ienė", "as"),
    ("aitė", "as"),
    ("ytė", "is"),
    ("iūtė", "ius"),
    ("utė", "us"),
    ("ska", "ski"),
    ("ówna", ""),
    ("owa", ""),
    ("ская", "ский"),
    ("ова", "ов"),
    ("skaya", "sky"),
];
const POLISH: [(&str, &str); 14] = [
    ("sz", "š"),
    ("cz", "č"),
    ("ż", "ž"),
    ("w", "v"),
    ("ł", "l"),
    ("ń", "n"),
    ("ś", "s"),
    ("ć", "č"),
    ("ź", "z"),
    ("ó", "o"),
    ("u", "ū"),
    ("u", "ų"),
    ("e", "ė"),
    ("i", "į"),
];
const RUSSIAN: [(&str, &str); 37] = [
    ("щ", "šč"),
    ("я", "ja"),
    ("ю", "ju"),
    ("х", "ch"),
    ("ш", "š"),
    ("ч", "č"),
    ("ж", "ž"),
    ("а", "a"),
    ("б", "b"),
    ("в", "v"),
    ("г", "g"),
    ("д", "d"),
    ("е", "ie"),
    ("е", "e"),
    ("з", "z"),
    ("и", "i"),
    ("й", "j"),
    ("к", "k"),
    ("л", "l"),
    ("м", "m"),
    ("н", "n"),
    ("о", "o"),
    ("п", "p"),
    ("р", "r"),
    ("с", "s"),
    ("т", "t"),
    ("у", "u"),
    ("ф", "f"),
    ("ц", "c"),
    ("э", "e"),
    ("ы", "y"),
    ("е", "ė"),
    ("и", "y"),
    ("у", "ū"),
    ("у", "ų"),
    ("и", "į"),
    ("г", "h"),
];
const ENGLISH: [(&str, &str); 7] =
    [("sh", "š"), ("ch", "č"), ("zh", "ž"), ("u", "ū"), ("u", "ų"), ("e", "ė"), ("i", "į")];

fn is_cyrillic(text: &str) -> bool {
    text.chars().any(|c| ('\u{400}'..'\u{530}').contains(&c))
}

/// Replaces from the left the longest that fits, and keeps what is in no pair
fn replaced<'a>(text: &str, pairs: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(first) = rest.chars().next() {
        // of equal length, the first in the table
        let fits = pairs.clone().filter(|(from, _)| rest.starts_with(from));
        let best = fits.reduce(|a, b| if b.0.len() > a.0.len() { b } else { a });
        let (from, to) = best.unwrap_or((&rest[..first.len_utf8()], &rest[..first.len_utf8()]));
        out += to;
        rest = &rest[from.len()..];
    }
    out
}

/// In Lithuanian letters
fn read(text: &str) -> String {
    let pairs: &[(&str, &str)] = if is_cyrillic(text) { &RUSSIAN } else { &POLISH };
    // some letters are only there for writing
    replaced(
        text,
        pairs
            .iter()
            .copied()
            .filter(|(own, letter)| !["ie", "ū", "ų", "ė", "į", "h"].contains(letter) || own == letter),
    )
}

fn write(text: &str, pairs: &[(&'static str, &'static str)]) -> String {
    // an accent that the name may not have is not made up
    let sure = pairs.iter().filter(|(own, letter)| own.is_ascii() || !letter.is_ascii() || is_cyrillic(own));
    replaced(text, sure.map(|(own, letter)| (*letter, *own)))
}

/// Russian letters in Latin ones, without accents and in lower case
fn latin(name: &str) -> String {
    let text = fold(name).replace('ł', "l").replace('ß', "ss").replace(['ъ', 'ь'], "").replace(['і', 'ї'], "i");
    let text = text.replace('ѣ', "e").replace('є', "je").replace('ґ', "g");
    if is_cyrillic(&text) { fold(&read(&text)).replace("ch", "h") } else { text }
}

/// The same for spellings that may be one name, whatever the language: the consonants without the ending
pub fn sound(name: &str) -> Option<String> {
    let mut text = latin(name);
    let endings = ["iene", "aite", "iute", "yte", "ute", "owna", "ovna", "owa", "s"];
    if let Some(end) = endings.iter().find(|end| text.ends_with(**end) && text.len() >= end.len() + 3) {
        text.truncate(text.len() - end.len());
    }
    let pairs = [
        ("tsch", "c"),
        ("sch", "s"),
        ("shch", "sc"),
        ("sh", "s"),
        ("sz", "s"),
        ("cz", "c"),
        ("tch", "c"),
        ("ch", "h"),
        ("zh", "z"),
        ("rz", "r"),
        ("ph", "f"),
        ("th", "t"),
        ("au", "av"),
        ("w", "v"),
        ("x", "ks"),
        ("q", "k"),
    ];
    let mut text = replaced(&text, pairs.into_iter());
    if let Some(rest) = text.strip_prefix('y') {
        text = format!("j{rest}");
    }
    let mut whole: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    whole.dedup();
    let short = whole.iter().rposition(|c| !"aeiouy".contains(*c)).map_or(0, |last| last + 1);
    let mut bones: Vec<char> = whole
        .iter()
        .copied()
        .enumerate()
        .filter_map(|(i, c)| match c {
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' => (i == 0).then_some('a'),
            'j' if i > 0 => None,
            c => Some(c),
        })
        .collect();
    bones.dedup();
    // too few to tell names apart
    let bones: String =
        if bones.len() < 3 { whole.into_iter().take(short.max(3)).collect() } else { bones.into_iter().collect() };
    (bones.chars().count() >= 3).then_some(bones)
}

fn capital(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// The forms of a surname by language, with those of women. None if it does not look like one of the region.
pub fn spellings(name: &str) -> Option<Vec<(&'static str, Vec<String>)>> {
    let name = name.trim().to_lowercase();
    // a woman's form leads to the man's
    let man = WOMEN.iter().find_map(|(woman, man)| {
        let stem = name.strip_suffix(woman).filter(|stem| stem.chars().count() > 1)?;
        Some(format!("{stem}{man}"))
    });
    let name = man.unwrap_or(name);
    let known = ENDINGS.iter().find_map(|row| {
        let end = row.iter().find(|end| fold(&name).ends_with(&fold(end)))?;
        // the same letters with and without accents
        let letters = name.chars().count().checked_sub(fold(end).chars().count()).filter(|left| *left > 1)?;
        Some((name.chars().take(letters).collect::<String>(), Some(row)))
    });
    let (stem, row) = known.or_else(|| {
        let end = ["as", "is", "ys", "us", "ė"].iter().find(|end| name.ends_with(**end));
        let foreign = is_cyrillic(&name) || name.contains(|c| "łńśćźżščžėųū".contains(c));
        let stem = end.map_or(&*name, |end| &name[..name.len() - end.len()]);
        ((end.is_some() || foreign) && stem.chars().count() > 1).then(|| (stem.to_string(), None))
    })?;
    let stem = read(&stem);
    let root = ROOTS.iter().find_map(|row| {
        let rest = row.iter().find_map(|root| stem.strip_prefix(&read(root)))?;
        Some((row, rest))
    });
    let tables: [(&str, &[(&str, &str)]); 4] =
        [("Lithuanian", &[]), ("Polish", &POLISH), ("Russian", &RUSSIAN), ("Russian in English letters", &ENGLISH)];
    let forms = tables.iter().enumerate().map(|(i, (language, table))| {
        let mut stems = vec![write(&stem, table)];
        if let Some((row, rest)) = root {
            let own = row.get(i).map_or_else(|| write(&read(row[2]), table), |own| own.to_string());
            stems.insert(0, format!("{own}{}", write(rest, table)));
        }
        stems.dedup();
        let all = stems.iter().flat_map(|stem| {
            let end = row.map_or(if i == 0 { "as" } else { "" }, |row| row[i]);
            // Polish has an i between k or g and e, the others do not
            let soft = end.starts_with(['e', 'е']);
            let stem = match stem.strip_suffix(['i', 'и']).filter(|hard| soft && hard.ends_with(['k', 'g', 'к', 'г']))
            {
                Some(hard) if i != 1 => hard,
                _ if end.starts_with('i') => stem.trim_end_matches(['i', 'j']),
                _ => stem,
            };
            let i_between = if i == 1 && soft && stem.ends_with(['k', 'g']) { "i" } else { "" };
            let man = format!("{stem}{i_between}{end}");
            let women = match (i, row) {
                (0, _) => {
                    let bare = man.trim_end_matches("ius").trim_end_matches("as");
                    vec![format!("{bare}ienė"), format!("{bare}{}", if man.ends_with("ius") { "iūtė" } else { "aitė" })]
                }
                (1, _) if man.ends_with("ski") => vec![format!("{}a", man.trim_end_matches('i'))],
                (1, _) => vec![format!("{man}owa"), format!("{man}ówna")],
                (2, _) if man.ends_with("ский") => vec![man.replace("ский", "ская")],
                (3, _) if man.ends_with("sky") => vec![man.replace("sky", "skaya")],
                _ => Vec::new(),
            };
            [man].into_iter().chain(women).map(|name| capital(&name)).collect::<Vec<_>>()
        });
        (*language, all.collect())
    });
    Some(forms.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_name_in_many_spellings() {
        let same = |names: &[&str]| {
            let sounds: Vec<_> = names.iter().map(|name| sound(name)).collect();
            assert!(sounds[0].is_some() && sounds.iter().all(|s| *s == sounds[0]), "{names:?} {sounds:?}");
        };
        same(&["Petrauskas", "Petrauskienė", "Petrauskaitė", "Piotrowski", "Piotrowska", "Петровский", "Petrovsky"]);
        same(&["Kazlauskas", "Kozłowski", "Козловская", "Kozlovskaya"]);
        same(&["Jankauskas", "Jankowski", "Yankovsky", "Янковский"]);
        same(&["Mickevičius", "Mickevičiūtė", "Mickiewicz", "Мицкевич"]);
        same(&["Žukas", "Żuk", "Жук"]);
        same(&["Schmidt", "Šmidt", "Шмидт"]);
        same(&["Paulauskas", "Pawłowski", "Павловский"]);
        assert_ne!(sound("Petrauskas"), sound("Petraitis"));
        assert_ne!(sound("Marsh"), sound("Morris"));
        assert_eq!(sound("Li"), None);
        assert_eq!(sound(""), None);
    }

    #[test]
    fn forms_to_search_for() {
        for name in ["Petrauskas", "Piotrowski", "Петровский", "Petrovsky"] {
            let all = spellings(name).unwrap_or_default();
            for (i, form) in ["Petrauskienė", "Piotrowska", "Петровский", "Petrovsky"].iter().enumerate() {
                assert!(all[i].1.contains(&form.to_string()), "{name}: {form} in {all:?}");
            }
        }
        let all = spellings("Žukas").unwrap();
        assert_eq!((&*all[0].1[0], &*all[1].1[0], &*all[2].1[0]), ("Žukas", "Żuk", "Жук"));
        let all = spellings("Mickiewicz").unwrap();
        assert!(all[0].1.contains(&"Mickevičius".into()) && all[2].1.contains(&"Мицкевич".into()), "{all:?}");
        for (woman, man) in [("Žukaitė", "Žukas"), ("Mickevičiūtė", "Mickevičius"), ("Piotrowska", "Petrauskas")]
        {
            assert_eq!(spellings(woman).unwrap()[0].1[0], man);
        }
        assert_eq!(spellings("Mickevičius").unwrap()[1].1[0], "Mickiewicz");
        assert_eq!(spellings("Oakley"), None);
        assert_eq!(spellings("Müller"), None);
        assert_eq!(spellings(""), None);
        assert_eq!(spellings("as"), None);
    }
}
