//! What happens with files that are damaged, half-written, contradictory or made to do harm: they are
//! reported, everyone else is still shown, and nothing is written over what is not understood.

use crate::app::tests::Test;
use crate::import::import;
use crate::kin::Kin;
use crate::layout::layout;
use crate::project::{self, PEOPLE, Person, Project};
use crate::tree::{Go, years};
use gpui_kit::TestAppContext;
use gpui_kit::test::TestWindowExt;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::{TempDir, tempdir};

const FAMILY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged");

fn write(dir: &Path, id: &str, text: impl AsRef<[u8]>) -> PathBuf {
    fs::create_dir_all(dir.join(PEOPLE)).unwrap();
    let path = dir.join(PEOPLE).join(format!("{id}.md"));
    fs::write(&path, text).unwrap();
    path
}

fn tree(files: &[(&str, &str)]) -> (TempDir, Project) {
    let dir = tempdir().unwrap();
    files.iter().for_each(|(id, text)| drop(write(dir.path(), id, text)));
    let project = project::open(dir.path()).unwrap();
    (dir, project)
}

fn oakleys() -> TempDir {
    let dir = tempdir().unwrap();
    import(dir.path(), Path::new(FAMILY)).unwrap();
    dir
}

fn born(year: &str) -> project::Changes {
    vec![("born", Some(year.to_string()))]
}

/// The same numbers in every run
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    /// Cut off, overwritten, with holes, with parts twice or lines swapped
    fn damage(&mut self, file: &[u8]) -> Vec<u8> {
        let mut file = file.to_vec();
        for _ in 0..1 + self.roll(4) {
            if file.is_empty() {
                break;
            }
            let from = self.roll(file.len());
            let to = (from + self.roll(200)).min(file.len());
            match self.roll(6) {
                0 => file.truncate(from),
                1 => file[from] = self.roll(256) as u8,
                2 => drop(file.drain(from..to)),
                3 => file[from..to].fill(0),
                4 => {
                    let (part, at) = (file[from..to].to_vec(), self.roll(file.len()));
                    file.splice(at..at, part);
                }
                _ => {
                    let mut lines: Vec<&[u8]> = file.split(|byte| *byte == b'\n').collect();
                    let (a, b) = (self.roll(lines.len()), self.roll(lines.len()));
                    lines.swap(a, b);
                    file = lines.join(&b'\n');
                }
            }
        }
        file
    }
}

#[test]
fn damaged_files_are_reported_and_never_written_to() {
    let bomb: String =
        (1..12).map(|i| format!("a{i}: &a{i} [{}]\n", vec![format!("*a{}", i - 1); 9].join(","))).collect();
    let bomb = format!("---\na0: &a0 [x]\n{bomb}---\n");
    let deep = format!("---\nname: {}\n---\n", "[".repeat(200_000));
    let cases: [(&str, &[u8]); 16] = [
        ("zero bytes, as after a power cut", &[0; 64]),
        ("cut off in the properties", b"---\nname: Ann\nborn: 1900\n"),
        ("cut off in a letter", b"---\nname: Ann\n---\nJon\xc5"),
        ("UTF-16", b"\xff\xfe-\0-\0-\0\n\0"),
        ("Windows letters", b"---\nname: \xdeuk\n---\n"),
        ("a space after the line", b"---\nname: Ann\n--- \nText"),
        ("an empty line first", b"\n---\nname: Ann\n---\n"),
        ("old Mac line ends", b"---\rname: Ann\r---\rText"),
        ("a property twice", b"---\nname: Ann\nname: Bob\n---\n"),
        ("a list", b"---\n- Ann\n---\n"),
        ("ended early", b"---\nname: Ann\n...\nborn: 1900\n---\n"),
        ("an unknown alias", b"---\nname: *ann\n---\n"),
        ("a conflict", b"---\nname: Ann\n<<<<<<< HEAD\nborn: 1\n=======\nborn: 2\n>>>>>>> x\n---\n"),
        ("half a conflict", b"---\nname: Ann\n=======\nborn: 2\n>>>>>>> x\n---\n"),
        ("aliases that fill the memory", bomb.as_bytes()),
        ("brackets that fill the stack", deep.as_bytes()),
    ];
    for (what, content) in cases {
        let dir = tempdir().unwrap();
        let path = write(dir.path(), "Ann", content);
        write(dir.path(), "Bob", "---\nborn: 1930\nparents: [[Ann]]\n---\n");
        let project = project::open(dir.path()).unwrap();
        assert_eq!(project.problems.len(), 1, "{what}: {:?}", project.problems);
        assert!(project.problems[0].starts_with("Ann.md: "), "{what}: {:?}", project.problems);
        assert_eq!(project.people[1].parents, [0], "{what}: the others are still there");
        assert!(project::save(&path, &born("1901"), Some("New")).is_err(), "{what}");
        assert!(project::link(dir.path(), "Ann", "partners", "Bob", true).is_err(), "{what}");
        assert_eq!(fs::read(&path).unwrap(), content, "{what}");
        assert_eq!(fs::read_dir(dir.path().join(PEOPLE)).unwrap().count(), 2, "{what}: nothing is left behind");
    }
}

#[test]
fn links_that_lead_nowhere_or_in_circles() {
    let (_dir, project) = tree(&[
        ("Ann", "---\nparents: [\"[[Bob]]\", \"[[Bob]]\", \"[[Cid]]\"]\n---\n"),
        ("Bob", "---\nparents: [[Nobody]]\npartners: [[Bob]]\n---\n"),
        ("Cid", "---\nparents: {Ann: Bob}\nborn: [1900]\n---\n"),
        ("Dan", "---\nparents: [[Eve]]\n---\n"),
        ("Eve", "---\nparents: [[Fay]]\n---\n"),
        ("Fay", "---\nparents: [\"[[Dan]]\", \"[[Ann]]\"]\n---\n"),
        ("Gil", "---\nparents: [[Fay]]\n---\n"),
    ]);
    assert_eq!(project.people[0].parents, [1, 2], "a parent listed twice does not push out the other one");
    assert_eq!(
        project.problems,
        [
            "Cid.md: \"born\" is not a plain text, put it in quotes",
            "Bob.md: no file for \"Nobody\"",
            "Bob.md: \"partners\" links to itself",
            "Cid.md: \"parents\" is not a list of links",
            "Their own ancestors, by a mistake in \"parents\": Dan, Eve, Fay",
        ]
    );
}

#[test]
fn folders_and_files_mixed_up() {
    let (dir, _) = tree(&[("Ann", "")]);
    fs::create_dir(dir.path().join("sources")).unwrap();
    fs::write(dir.path().join("sources/ann.md"), "").unwrap();
    fs::create_dir(dir.path().join("people/Bob.md")).unwrap();
    let problems = project::open(dir.path()).unwrap().problems;
    assert_eq!(problems.len(), 2, "{problems:?}");
    assert!(problems[0].starts_with("Bob.md: ") && problems[1].contains("same name"), "{problems:?}");

    let dir = tempdir().unwrap();
    fs::write(dir.path().join(PEOPLE), "a file").unwrap();
    let project = project::open(dir.path()).unwrap();
    assert!(project.problems[0].contains("\"people\" can't be read"), "not just an empty tree");
    assert!(import(dir.path(), Path::new(FAMILY)).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn damaged_research() {
    let (dir, _) = tree(&[("Ann", "")]);
    fs::create_dir(dir.path().join("research")).unwrap();
    let path = dir.path().join("research/Ann - research.md");
    for content in ["---\nperson: [\n---\n", "---\nperson: \"[[Ann]]\"\n", "\0\0"] {
        fs::write(&path, content).unwrap();
        let project = project::open(dir.path()).unwrap();
        assert!(project.logs.is_empty() && project.problems.len() == 1, "{content}: {:?}", project.problems);
        // the AI's next entry goes into another file
        crate::log::add(dir.path(), &project.logs, "Ann", &Default::default()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        fs::remove_file(dir.path().join("research/Ann 2 - research.md")).unwrap();
    }
    // written by hand, and about someone who is gone
    let odd = "---\nperson: \"[[Bob]]\"\n---\n## Searched\n- Hull\n## Questions\n- Why?\n## Other\n- x\n";
    fs::write(&path, odd).unwrap();
    let project = project::open(dir.path()).unwrap();
    let log = &project.logs[0];
    assert!(project.problems.is_empty() && log.person.is_none());
    assert_eq!((log.searched[0].place.as_str(), log.open_questions().count()), ("Hull", 1));
}

/// Unusual but valid ways to write properties: the value is replaced as a whole, or nothing is
#[test]
fn a_change_never_reaches_another_property() {
    let dir = tempdir().unwrap();
    let after = |before: &str| {
        let path = write(dir.path(), "Ann", before);
        let saved = project::save(&path, &born("1901"), None);
        let after = fs::read_to_string(&path).unwrap();
        assert!(saved.is_ok() || after == before);
        saved.map(|()| after).ok()
    };
    for (before, expected) in [
        ("---\nborn: |\n  a\n\n  b\nname: A\n---\n", "---\nborn: 1901\nname: A\n---\n"),
        ("---\nborn: \"a\n\n  b\"\n\n# c\nname: A\n---\n", "---\nborn: 1901\n\n# c\nname: A\n---\n"),
        ("\u{feff}---\nborn: 1\n---\nText", "\u{feff}---\nborn: 1901\n---\nText"),
        ("\u{feff}Text", "\u{feff}---\nborn: 1901\n---\nText"),
        ("---\r\nborn: 1\r\nname: A\n---\r\na\nb\r\n", "---\r\nborn: 1901\r\nname: A\n---\r\na\nb\r\n"),
    ] {
        assert_eq!(after(before).as_deref(), Some(expected));
    }
    for before in ["---\n\"born\": 1\n---\n", "---\n{name: A, born: 1}\n---\n", "---\nborn: &x 1\ndied: *x\n---\n"] {
        assert_eq!(after(before), None);
    }
    let path = write(dir.path(), "Ann", "---\n\"born\": 1\n---\n");
    assert!(project::save(&path, &vec![("born", None)], None).is_err(), "says so if nothing could be removed");

    let list = "---\nparents:\n  - \"[[Bob]]\"\n\n# not sure\n  - \"[[Cid]]\"\nsex: F\n---\n";
    for (id, left) in [("Bob", "\n# not sure\n  - \"[[Cid]]\"\n"), ("Cid", "  - \"[[Bob]]\"\n\n# not sure\n")] {
        let path = write(dir.path(), "Ann", list);
        project::link(dir.path(), "Ann", "parents", id, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), format!("---\nparents:\n{left}sex: F\n---\n"));
    }
}

#[test]
fn a_failed_removal_keeps_the_relatives() {
    let dir = oakleys();
    let before = project::open(dir.path()).unwrap();
    fs::write(dir.path().join(".trash"), "in the way").unwrap();
    assert!(project::remove(dir.path(), PEOPLE, "Edith Marsh").is_err());
    assert_eq!(project::open(dir.path()).unwrap(), before);
}

#[test]
fn damaged_gedcom_files() {
    let samples: [&[u8]; 3] = [
        include_bytes!("../tests/data/oakley.ged"),
        include_bytes!("../tests/data/maximal70.ged"),
        include_bytes!("../tests/data/maximal551.ged"),
    ];
    let mut dice = Dice(7);
    for round in 0..150 {
        let dir = tempdir().unwrap();
        let (file, tree) = (dir.path().join("damaged.ged"), dir.path().join("tree"));
        fs::write(&file, dice.damage(samples[round % 3])).unwrap();
        if import(&tree, &file).is_err() {
            assert!(!tree.exists(), "round {round}: a refused import writes nothing");
            continue;
        }
        let project = project::open(&tree).unwrap();
        // damage can make someone their own ancestor, but every file that is written can be read
        assert!(project.problems.iter().all(|p| p.starts_with("Their own")), "round {round}: {:?}", project.problems);
        project.people.iter().for_each(|p| drop(years(p)));
    }
}

#[test]
fn gedcom_names_that_no_file_can_have() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("names.ged");
    let names = ["王".repeat(120), "王".repeat(120), "../../Ann".into(), "con".into(), "\u{7}".into()];
    let people = names.iter().enumerate().map(|(i, name)| format!("0 @I{i}@ INDI\n1 NAME {name}\n"));
    fs::write(&file, people.collect::<String>()).unwrap();
    import(&dir.path().join("tree"), &file).unwrap();
    let project = project::open(&dir.path().join("tree")).unwrap();
    assert_eq!((project.people.len(), project.problems.len()), (names.len(), 0), "{:?}", project.problems);
}

#[test]
fn impossible_families_are_still_drawn() {
    let mut dice = Dice(3);
    for round in 0..300 {
        let count = 1 + dice.roll(30);
        let mut some = || (0..dice.roll(3)).map(|_| dice.roll(count)).collect::<Vec<_>>();
        let person = |_| Person { parents: some(), partners: some(), ..Default::default() };
        let people: Vec<Person> = (0..count).map(person).collect();
        let kin = Kin::new(&people, |_| true);
        let drawn = layout(&kin, 0..count, kin.home(&people));
        assert_eq!(drawn.cards.len(), count, "round {round}");
        assert!(drawn.cards.values().all(|at| at.x.is_finite() && at.y.is_finite()), "round {round}");
    }
}

#[test]
fn a_very_long_line_of_ancestors() {
    let person = |i: usize| Person { parents: i.checked_sub(1).into_iter().collect(), ..Default::default() };
    let people: Vec<Person> = (0..4000).map(person).collect();
    let kin = Kin::new(&people, |_| true);
    assert_eq!(layout(&kin, 0..people.len(), 3999).rows.len(), 4000);
}

/// Files break, vanish and come back while someone clicks around
#[gpui_kit::test]
async fn files_change_under_the_window(cx: &mut TestAppContext) {
    let dir = oakleys();
    let people = dir.path().join(PEOPLE);
    let mut files: Vec<PathBuf> = fs::read_dir(&people).unwrap().map(|entry| entry.unwrap().path()).collect();
    files.sort();
    let files: Vec<(PathBuf, Vec<u8>)> =
        files.into_iter().map(|path| (path.clone(), fs::read(path).unwrap())).collect();
    let mut test = Test::start(dir.path(), cx).await;
    let app = test.app.clone();
    let mut dice = Dice(77);
    for _ in 0..80 {
        fs::create_dir_all(&people).unwrap();
        let (path, content) = &files[dice.roll(files.len())];
        match dice.roll(12) {
            0..=4 => fs::write(path, dice.damage(content)).unwrap(),
            5..=7 => fs::write(path, content).unwrap(),
            8..=10 => drop(fs::remove_file(path)),
            _ => fs::remove_dir_all(&people).unwrap(),
        }
        test.act(|window, cx| {
            app.update(cx, |app, cx| {
                let outcome = app.reload();
                app.report(outcome, window, cx);
            })
        });
        let count = app.read_with(&test.cx, |app, _| app.people().len());
        if count == 0 {
            continue;
        }
        let (i, what) = (dice.roll(count), dice.roll(5));
        test.act(|window, cx| {
            app.update(cx, |app, cx| match what {
                0 | 1 => app.click_person(i, window, cx),
                2 => app.tree.next = Some(Go::Relatives(i)),
                3 => app.tree.next = Some(Go::Everyone),
                _ => app.close_panel(window, cx),
            })
        });
    }
    files
        .iter()
        .for_each(|(path, content)| drop(write(dir.path(), path.file_stem().unwrap().to_str().unwrap(), content)));
    test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap();
    let problems = app.read_with(&test.cx, |app, _| app.project.as_ref().unwrap().problems.clone());
    assert_eq!(problems, Vec::<String>::new(), "all is well once the files are");
}

#[gpui_kit::test]
async fn notes_changed_by_another_program_are_not_overwritten(cx: &mut TestAppContext) {
    let dir = oakleys();
    let path = dir.path().join("people/Edith Marsh.md");
    let mut test = Test::start(dir.path(), cx).await;
    let app = test.app.clone();
    let card = test.card("Edith Marsh");
    test.act(|window, cx| window.click(card, cx));
    test.act(|window, cx| window.click("edit", cx));
    let theirs = fs::read_to_string(&path).unwrap() + "\nFrom another program\n";
    fs::write(&path, &theirs).unwrap();
    let body = app.read_with(&test.cx, |app, _| app.form.as_ref().unwrap().body.clone());
    test.act(|window, cx| body.update(cx, |body, cx| body.set_value("Mine", window, cx)));
    assert!(test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx))).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), theirs);
    assert!(app.read_with(&test.cx, |app, _| app.form.is_some()), "and what was typed is still there");

    test.act(|window, cx| window.click("cancel", cx));
    test.act(|window, cx| window.click("edit", cx));
    let body = app.read_with(&test.cx, |app, _| app.form.as_ref().unwrap().body.clone());
    test.act(|window, cx| body.update(cx, |body, cx| body.set_value("Both", window, cx)));
    test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx))).unwrap();
    assert!(fs::read_to_string(&path).unwrap().ends_with("---\n\nBoth\n"));
}

#[gpui_kit::test]
async fn a_property_changed_on_both_sides_is_told_once(cx: &mut TestAppContext) {
    let (dir, _) = tree(&[("Ann", "---\nborn: 1900\nsex: f\n---\n")]);
    let read = || fs::read_to_string(dir.path().join("people/Ann.md")).unwrap();
    let mut test = Test::start(dir.path(), cx).await;
    let app = test.app.clone();
    test.act(|window, cx| app.update(cx, |app, cx| app.click_person(0, window, cx)));
    let edit = |test: &mut Test, field: &'static str, text: &str| {
        test.act(|window, cx| window.click("edit", cx));
        test.act(|window, cx| window.click(field, cx));
        test.act(|window, cx| window.press("secondary-a", cx));
        test.act(|window, cx| window.input(text, cx));
    };
    let save = |test: &mut Test| test.act(|window, cx| app.update(cx, |app, cx| app.save(window, cx)));

    edit(&mut test, "born", "1901");
    let theirs = "---\nborn: 1902\nsex: f\ndied: 1980\n---\n";
    write(dir.path(), "Ann", theirs);
    let told = save(&mut test).unwrap_err();
    assert!(told.contains("changed \"Birth date\" to \"1902\"") && !told.contains("Death"), "{told}");
    assert_eq!(read(), theirs);
    save(&mut test).unwrap();
    assert_eq!(read(), theirs.replace("1902", "1901"), "the second time it is written");

    // nothing to tell: another property, or the same value on both sides
    edit(&mut test, "birthplace", "Hull");
    write(dir.path(), "Ann", "---\nborn: 1903\nbirthplace: Hull\n---\n");
    save(&mut test).unwrap();
    assert_eq!(read(), "---\nborn: 1903\nbirthplace: Hull\n---\n");

    // a property that they took out, and then the whole file
    edit(&mut test, "born", "1904");
    write(dir.path(), "Ann", "---\nbirthplace: Hull\n---\n");
    assert!(save(&mut test).unwrap_err().contains("removed \"Birth date\""));
    fs::remove_file(dir.path().join("people/Ann.md")).unwrap();
    assert!(save(&mut test).is_err());
    assert!(app.read_with(&test.cx, |app, _| app.form.is_some()), "what was typed is still there");
}

#[gpui_kit::test]
async fn broken_pictures_and_a_missing_folder(cx: &mut TestAppContext) {
    let note = "![[media/b.png]] ![x](media/none.png) ![y](https://example.org/x.png) ![z](../../z.png)";
    let (dir, _) =
        tree(&[("Ann", &format!("---\nphoto: media/a.jpg\n---\n{note}\n")), ("Bob", "---\nphoto: media\n---\n")]);
    fs::create_dir(dir.path().join("media")).unwrap();
    fs::write(dir.path().join("media/a.jpg"), b"\xff\xd8\xff\xe0 not a picture").unwrap();
    fs::write(dir.path().join("media/b.png"), "").unwrap();
    let mut test = Test::start(dir.path(), cx).await;
    let app = test.app.clone();
    for (i, id) in ["Ann", "Bob"].into_iter().enumerate() {
        test.act(|window, cx| app.update(cx, |app, cx| app.click_person(i, window, cx)));
        assert_eq!(test.inspected().unwrap().id, id);
    }
    test.act(|window, cx| app.update(cx, |app, cx| app.follow("Nobody", window, cx)));
    assert_eq!(test.inspected().unwrap().id, "Bob", "a broken link leads nowhere");

    fs::remove_dir_all(dir.path()).unwrap(); // a drive was unplugged
    test.act(|_, cx| app.update(cx, |app, _| app.reload())).unwrap_err();
    assert_eq!(test.inspected().unwrap().id, "Bob", "what was read stays on the screen");
}
