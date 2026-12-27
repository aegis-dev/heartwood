//! What Claude is told: the rules for all work, and how to go about each task.

pub const RULES: &str = include_str!("skills/rules.md");

/// For work with records
const REGION: &str = include_str!("skills/region.md");

/// A name for programs, what it is for, and if it is about one person
pub const TASKS: [(&str, &str, bool); 5] = [
    ("check", "Check the tree for mistakes", false),
    ("verify", "Verify one person with records", true),
    ("relatives", "Find relatives of one person in records", true),
    ("read", "Read a document that the user attached", false),
    ("suggest", "Suggest places to search for records", false),
];

/// How to do a task. `about` says with whom or with what.
pub fn task(name: &str, about: &str) -> Option<String> {
    let (skill, region) = match name {
        "check" => (include_str!("skills/check.md"), ""),
        "verify" => (include_str!("skills/verify.md"), REGION),
        "relatives" => (include_str!("skills/relatives.md"), REGION),
        "read" => (include_str!("skills/read.md"), REGION),
        "suggest" => (include_str!("skills/suggest.md"), ""),
        _ => return None,
    };
    Some([skill, region, about].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n"))
}
