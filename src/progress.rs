//! How far the research about each person is, from the files and the proposals. Knows nothing of the screen.

use crate::log::Log;
use crate::project::{Person, Project};
use crate::proposals::{Proposal, State};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    New,
    /// Something was looked for, and nothing is proven yet
    Searched,
    /// Some of the name, the birth and the parents have evidence
    Partly,
    Verified,
    /// There is something for the user to decide or answer
    Waiting,
    /// May be alive, so hidden from the AI
    Hidden,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub proposals: usize,
    pub questions: usize,
    pub searched: usize,
    /// The name, the birth, the parents
    pub proven: [bool; 3],
}

const FACTS: [&str; 3] = ["name", "birth", "parents"];

impl Progress {
    pub fn missing(&self) -> Vec<&'static str> {
        FACTS.into_iter().zip(self.proven).filter(|(_, proven)| !proven).map(|(fact, _)| fact).collect()
    }

    /// Everything is proven, and only the badge is missing
    pub fn is_ready(&self) -> bool {
        self.stage == Stage::Partly && self.missing().is_empty()
    }

    /// A few words for a card in the tree
    pub fn caption(&self) -> String {
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        match self.stage {
            Stage::New => "Not researched".into(),
            Stage::Searched => count(self.searched, "search").replace("searchs", "searches"),
            Stage::Partly if self.is_ready() => "Ready to verify".into(),
            Stage::Partly => format!("No proof: {}", self.missing().join(", ")),
            Stage::Verified => "Verified".into(),
            Stage::Waiting if self.proposals == 0 => count(self.questions, "question"),
            Stage::Waiting if self.questions == 0 => count(self.proposals, "proposal"),
            Stage::Waiting => format!("{} to decide", self.proposals + self.questions),
            Stage::Hidden => "May be alive".into(),
        }
    }
}

/// Whom a proposal is about: someone in the tree, or the relatives of someone new
pub fn about(proposal: &Proposal, people: &[Person]) -> Vec<usize> {
    let find = |id: &String| people.iter().position(|p| p.id == *id);
    if !proposal.person.is_empty() {
        return find(&proposal.person).into_iter().collect();
    }
    [&proposal.children, &proposal.partners, &proposal.parents].into_iter().flatten().filter_map(find).collect()
}

pub fn log_of(project: &Project, person: usize) -> Option<&Log> {
    project.logs.iter().find(|log| log.person == Some(person))
}

/// The day when an AI last worked on the tree, or nothing
pub fn last_day(logs: &[Log]) -> String {
    logs.iter().map(|log| log.updated.clone()).max().unwrap_or_default()
}

/// One for each person of the project
pub fn all(project: &Project, proposals: &[Proposal], hidden: &[bool]) -> Vec<Progress> {
    let mut all: Vec<Progress> = Vec::new();
    for (p, hidden) in project.people.iter().zip(hidden) {
        let proven = if p.verified { [true; 3] } else { p.proven };
        let stage = match proven {
            _ if p.verified => Stage::Verified,
            _ if *hidden => Stage::Hidden,
            [false, false, false] => Stage::New,
            _ => Stage::Partly,
        };
        all.push(Progress { stage, proven, ..Default::default() });
    }
    for log in &project.logs {
        let Some(progress) = log.person.map(|i| &mut all[i]) else { continue };
        progress.searched += log.searched.len();
        progress.questions += log.open_questions().count();
        if progress.stage == Stage::New {
            progress.stage = Stage::Searched;
        }
    }
    for proposal in proposals.iter().filter(|p| p.state == State::Waiting) {
        about(proposal, &project.people).into_iter().for_each(|i| all[i].proposals += 1);
    }
    for progress in all.iter_mut().filter(|now| now.proposals + now.questions > 0) {
        progress.stage = Stage::Waiting;
    }
    all
}

#[test]
fn stages() {
    use crate::log::Question;
    let person = |id: &str| Person { id: id.into(), ..Default::default() };
    let people = vec![
        person("New"),
        Person { proven: [true, false, true], ..person("Partly") },
        Person { verified: true, ..person("Verified") },
        person("Child"),
        person("Asked"),
        person("Hidden"),
        person("Searched"),
        Person { proven: [true; 3], ..person("Ready") },
    ];
    let log = |i: usize| Log { person: Some(i), searched: vec![Default::default()], ..Default::default() };
    let asked = Log { questions: vec![Question::default()], ..log(4) };
    let project = Project {
        name: String::new(),
        path: Default::default(),
        people,
        sources: Vec::new(),
        resources: Vec::new(),
        logs: vec![asked, log(6), log(2)],
        problems: Vec::new(),
    };
    let parent = Proposal { children: vec!["Child".into()], ..Default::default() };
    let decided = Proposal { person: "New".into(), state: State::Rejected, ..Default::default() };
    let all = all(&project, &[parent, decided], &[false, false, false, false, false, true, false, false]);
    let captions: Vec<String> = all.iter().map(Progress::caption).collect();
    let expected = [
        "Not researched",
        "No proof: birth",
        "Verified",
        "1 proposal",
        "1 question",
        "May be alive",
        "1 search",
        "Ready to verify",
    ];
    assert_eq!(captions, expected);
}
