//! What Claude is told: the rules for all work, how to go about each task, and guides that it opens when it needs them.

pub const RULES: &str = concat!(include_str!("skills/rules.md"), include_str!("skills/project.md"));
/// The same for a tree that is not in Heartwood
pub const ELSEWHERE: &str = concat!(include_str!("skills/rules.md"), include_str!("skills/elsewhere.md"));

/// For Claude Code, which can give a search to a cheaper model: how to do that, and what that one is told
pub const SEARCH: &str = include_str!("skills/search.md");
pub const SEARCHER: &str = include_str!("skills/searcher.md");

/// Knowledge about the records of a region: a name, what it covers, the text
pub const GUIDES: [(&str, &str, &str); 1] = [(
    "lithuania",
    "Lithuania and its neighbours, also under Russia, Poland and Prussia",
    include_str!("skills/lithuania.md"),
)];

#[derive(Clone, Copy, PartialEq)]
pub enum About {
    Everyone,
    /// The whole tree, starting from someone if the user says from whom
    From,
    Someone,
}

/// A name for programs, what it is for, and whom it is about
pub const TASKS: [(&str, &str, About); 6] = [
    ("tree", "Verify the tree, person by person", About::From),
    ("check", "Check the tree for mistakes", About::Everyone),
    ("verify", "Verify one person with records", About::Someone),
    ("relatives", "Find relatives of one person in records", About::Someone),
    ("read", "Read documents that the user attached", About::Everyone),
    ("suggest", "Suggest places to search for records", About::Everyone),
];

/// How to do a task. `about` says with whom or with what.
pub fn task(name: &str, about: &str) -> Option<String> {
    let (tree, verify) = (include_str!("skills/tree.md"), include_str!("skills/verify.md"));
    let handwriting = include_str!("skills/handwriting.md");
    let parts = match name {
        "tree" => vec![tree, verify, handwriting],
        "check" => vec![include_str!("skills/check.md")],
        // one step of "tree" in the window, which chooses the people itself
        "person" => vec![include_str!("skills/person.md"), verify, handwriting],
        "verify" => vec!["Task: verify one person.\n", verify, handwriting],
        "relatives" => vec![include_str!("skills/relatives.md"), handwriting],
        "read" => vec![include_str!("skills/read.md"), handwriting],
        "suggest" => vec![include_str!("skills/suggest.md")],
        _ => return None,
    };
    Some(parts.into_iter().chain([about].into_iter().filter(|about| !about.is_empty())).collect::<Vec<_>>().join("\n"))
}
