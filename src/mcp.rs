//! What the agent can do, as a server for the Model Context Protocol: Claude starts this program with
//! `--mcp folder` and they exchange lines of JSON. It reads the tree and proposes changes, and writes no file of it.

use crate::proposals::{self, Evidence, FACTS, Fact, Proposal, State};
use crate::research::Reader;
use crate::{gedcom::clean, project};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

pub struct Server {
    tree: PathBuf,
    /// May living people be named?
    living: bool,
}

/// Answers until Claude closes the connection
pub fn serve(tree: PathBuf, living: bool) {
    let server = Server { tree, living };
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { return };
        if let Some(answer) = server.answer(&line)
            && writeln!(out, "{answer}").and_then(|()| out.flush()).is_err()
        {
            return;
        }
    }
}

fn text<'a>(input: &'a Value, key: &str) -> &'a str {
    input[key].as_str().unwrap_or_default()
}

fn tools() -> Value {
    let id = json!({"type": "string", "description": "The exact id of a person, as other tools return it"});
    let ids = json!({"type": "array", "items": {"type": "string"}});
    let facts: serde_json::Map<String, Value> =
        FACTS.iter().map(|(key, _)| (key.to_string(), json!({"type": "string"}))).collect();
    let evidence = json!({"type": "array", "items": {"type": "object", "required": ["fact", "source"], "properties": {
        "fact": {"type": "string", "description": "The property it is about, such as born or parents"},
        "source": {"type": "string", "description": "The id of a source in the tree. For a new source its title, with a url"},
        "place": {"type": "string", "description": "Where in the source: page, entry, number"},
        "quote": {"type": "string", "description": "The original words"},
        "url": {"type": "string", "description": "The page where it can be seen"},
    }}});
    let tool = |name: &str, description: &str, required: &[&str], properties: Value| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": {"type": "object", "properties": properties, "required": required},
            // proposing leaves the tree as it is too
            "annotations": {"readOnlyHint": name != "propose" && name != "write_note", "destructiveHint": false,
                "openWorldHint": false},
        })
    };
    json!([
        tool(
            "find_people",
            "People whose names have all of these words, with their years. No words list everyone.",
            &[],
            json!({"words": {"type": "string"}})
        ),
        tool("read_person", "One person: facts, relatives, and the notes in the file.", &["id"], json!({"id": id})),
        tool(
            "check_tree",
            "What looks wrong in the whole tree: impossible dates and ages, people who may be in it \
            twice, damaged files, people without a source.",
            &[],
            json!({})
        ),
        tool("list_sources", "The sources that the tree cites.", &[], json!({})),
        tool(
            "read_source",
            "One source with its text and who refers to it.",
            &["id"],
            json!({"id": {"type": "string"}})
        ),
        tool("list_proposals", "Your proposals so far and what the user decided.", &[], json!({})),
        tool(
            "propose",
            "Propose a change to one person, or a new person. The user sees it in Heartwood and decides. \
            Give only what changes.",
            &["reason", "confidence"],
            json!({
                "person": {"type": "string", "description": "The id of the person. Leave it out for someone new, who needs a name"},
                "facts": {"type": "object", "description": "Properties with their new values", "properties": facts,
                    "additionalProperties": false},
                "add_parents": ids, "add_partners": ids, "add_children": ids,
                "evidence": evidence,
                "verify": {"type": "boolean", "description": "Also give the verified badge. Needs evidence with a source"},
                "confidence": {"type": "string", "enum": ["certain", "likely", "unsure"]},
                "reason": {"type": "string", "description": "Why, in one or two sentences for the user"},
            })
        ),
        tool(
            "write_note",
            "Keep a note about the research in the folder \"research\" of the tree, so that nobody looks \
            for the same thing twice.",
            &["title", "text"],
            json!({
            "title": {"type": "string"}, "text": {"type": "string", "description": "Markdown"}})
        ),
    ])
}

impl Server {
    /// One message in, at most one out: notifications get no answer
    fn answer(&self, line: &str) -> Option<Value> {
        let failed = |id: Value, code: i32, message: &str| {
            Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
        };
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return failed(Value::Null, -32700, "This is not JSON");
        };
        let id = message.get("id")?.clone();
        let params = &message["params"];
        let result = match text(&message, "method") {
            "initialize" => {
                let asked = text(params, "protocolVersion");
                let version = VERSIONS.iter().find(|version| **version == asked).unwrap_or(&VERSIONS[0]);
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "heartwood", "version": env!("CARGO_PKG_VERSION")},
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tools()}),
            "tools/call" => {
                let result = self.call(text(params, "name"), &params["arguments"]);
                let failed = result.is_err();
                let text = result.unwrap_or_else(|e| e);
                json!({"content": [{"type": "text", "text": text}], "isError": failed})
            }
            _ => return failed(id, -32601, "There is no such method"),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    fn call(&self, tool: &str, input: &Value) -> Result<String, String> {
        // read each time: the user and other programs change the files meanwhile
        let reader = Reader::open(&self.tree, self.living)?;
        match tool {
            "find_people" => Ok(reader.find_people(text(input, "words"))),
            "read_person" => reader.person(text(input, "id")),
            "check_tree" => Ok(format!("{}\n\n{}", reader.overview(), reader.check())),
            "list_sources" => Ok(reader.sources()),
            "read_source" => reader.source(text(input, "id")),
            "list_proposals" => Ok(self.proposals(&reader)),
            "propose" => {
                let proposal = proposal(&reader, input)?;
                let waiting = proposals::list(&self.tree);
                let same = |p: &&Proposal| Proposal { number: 0, ..Proposal::clone(p) } == proposal;
                if let Some(same) = waiting.iter().find(same) {
                    return Err(format!("You have proposed this already, it is number {}.", same.number));
                }
                let number = proposals::add(&self.tree, &proposal)?;
                Ok(format!("Proposal {number} waits for the user's decision."))
            }
            "write_note" => write_note(&self.tree, text(input, "title"), text(input, "text")),
            _ => Err(format!("There is no tool \"{tool}\".")),
        }
    }

    fn proposals(&self, reader: &Reader) -> String {
        let lines = proposals::list(&self.tree).into_iter().map(|p| {
            let person = reader.project.people.iter().position(|q| q.id == p.person).map(|i| reader.refer(i));
            let facts: Vec<String> = p.facts.iter().map(|fact| format!("{}: {}", fact.key, fact.new)).collect();
            let state = match p.state {
                State::Waiting => "waiting",
                State::Accepted => "accepted",
                State::Rejected => "rejected by the user",
                State::Undone => "accepted, then undone by the user",
            };
            let person = person.unwrap_or_else(|| "someone new".into());
            format!("{}. {person}, {}: {state}", p.number, facts.join(", "))
        });
        let lines: Vec<String> = lines.collect();
        if lines.is_empty() { "There are none yet.".into() } else { lines.join("\n") }
    }
}

/// What the agent proposes, once it holds together
fn proposal(reader: &Reader, input: &Value) -> Result<Proposal, String> {
    let person = match text(input, "person") {
        "" => None,
        name => Some(reader.find_open(name)?),
    };
    let mut facts = Vec::new();
    for (key, new) in input["facts"].as_object().into_iter().flatten() {
        if !FACTS.iter().any(|(fact, _)| fact == key) {
            return Err(format!("\"{key}\" can't be proposed."));
        }
        let new = clean(new.as_str().ok_or_else(|| format!("\"{key}\" has to be a text."))?);
        let old = match person {
            Some(p) => project::value(&project::file(&reader.project.path, project::PEOPLE, &p.id)?, key)?,
            None => String::new(),
        };
        if old != new {
            facts.push(Fact { key: key.clone(), old, new });
        }
    }
    let ids = |key: &str| -> Result<Vec<String>, String> {
        let names = input[key].as_array().into_iter().flatten().filter_map(Value::as_str);
        names.map(|name| Ok(reader.project.people[reader.find(name)?].id.clone())).collect()
    };
    let (parents, partners, children) = (ids("add_parents")?, ids("add_partners")?, ids("add_children")?);
    let mut evidence: Vec<Evidence> = Vec::new();
    for item in input["evidence"].as_array().into_iter().flatten() {
        let mut item: Evidence = serde_json::from_value(item.clone()).map_err(|e| format!("evidence: {e}"))?;
        item.source = match reader.find_source(&item.source) {
            Some(source) => source.id.clone(),
            None if !clean(&item.source).is_empty() && item.url.starts_with("http") => clean(&item.source),
            None => {
                return Err(format!(
                    "There is no source \"{}\". Use an id from list_sources, or give the url of a new source.",
                    item.source
                ));
            }
        };
        evidence.push(item);
    }
    let verify = input["verify"].as_bool().unwrap_or(false);
    if verify && evidence.is_empty() {
        let note = person.map(|p| project::file(&reader.project.path, project::PEOPLE, &p.id));
        let note = note.transpose()?.map(|file| project::note(&file)).transpose()?.unwrap_or_default();
        if !project::has_evidence(&note, &reader.project.sources) {
            return Err("The verified badge needs evidence with a source.".into());
        }
    }
    if person.is_none() && !facts.iter().any(|fact| fact.key == "name" && !fact.new.is_empty()) {
        return Err("Name the person by id, or give a new person a name.".into());
    }
    let known = person.map_or(0, |p| p.parents.len());
    if known + parents.len() > 2 {
        return Err("This person would have more than two parents. Tell the user which link looks wrong.".into());
    }
    if facts.is_empty()
        && !verify
        && evidence.is_empty()
        && [&parents, &partners, &children].iter().all(|l| l.is_empty())
    {
        return Err("This changes nothing.".into());
    }
    let confidence = text(input, "confidence");
    if !["certain", "likely", "unsure"].contains(&confidence) || clean(text(input, "reason")).is_empty() {
        return Err("Give a reason and a confidence: certain, likely or unsure.".into());
    }
    Ok(Proposal {
        person: person.map(|p| p.id.clone()).unwrap_or_default(),
        facts,
        parents,
        partners,
        children,
        evidence,
        verify,
        confidence: confidence.into(),
        reason: clean(text(input, "reason")),
        ..Default::default()
    })
}

/// Notes are new files in a folder of their own, so nothing of the user's is touched
fn write_note(tree: &Path, title: &str, text: &str) -> Result<String, String> {
    if clean(title).is_empty() || text.trim().is_empty() {
        return Err("A note needs a title and a text.".into());
    }
    let dir = tree.join("research");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    let name = project::file_name(&format!("{} {title}", crate::dates::today()));
    let path = project::numbered(&name).map(|name| dir.join(name + ".md")).find(|path| !path.exists()).unwrap();
    project::write(&path, &format!("{}\n", text.trim()))?;
    Ok("Kept.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::import;

    fn server(living: bool) -> (tempfile::TempDir, Server) {
        let dir = tempfile::tempdir().unwrap();
        import::import(dir.path(), Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/oakley.ged"))).unwrap();
        let tree = dir.path().to_path_buf();
        (dir, Server { tree, living })
    }

    fn call(server: &Server, tool: &str, input: Value) -> (String, bool) {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": input}});
        let answer = server.answer(&message.to_string()).unwrap();
        let result = &answer["result"];
        (result["content"][0]["text"].as_str().unwrap().into(), !result["isError"].as_bool().unwrap())
    }

    #[test]
    fn speaks_the_protocol() {
        let (_dir, server) = server(false);
        let hello = json!({"id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}});
        assert_eq!(server.answer(&hello.to_string()).unwrap()["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(server.answer(r#"{"method": "notifications/initialized"}"#), None);
        assert_eq!(server.answer("{").unwrap()["error"]["code"], -32700);
        assert_eq!(server.answer(r#"{"id": 2, "method": "x"}"#).unwrap()["error"]["code"], -32601);
        let tools = server.answer(r#"{"id": 3, "method": "tools/list"}"#).unwrap();
        for tool in tools["result"]["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(!call(&server, name, json!({})).0.starts_with("There is no tool"), "{name}");
        }
    }

    /// Rose was born in 1985 and nothing says that she died
    #[test]
    fn living_people_stay_hidden() {
        let (dir, server) = server(false);
        std::fs::write(
            dir.path().join("sources/Rose Oakley, birth.md"),
            "---\n---\nAbout [[Rose Oakley|our Rosie]].\n",
        )
        .unwrap();
        let thomas = dir.path().join("people/Thomas Oakley (1921).md");
        let text = std::fs::read_to_string(&thomas).unwrap() + "\nGrandfather of [[Rose Oakley|our Rosie]].\n";
        std::fs::write(&thomas, text).unwrap();
        let everything = [
            call(&server, "find_people", json!({})),
            call(&server, "find_people", json!({"words": "Rose"})),
            call(&server, "check_tree", json!({})),
            call(&server, "list_sources", json!({})),
            call(&server, "read_person", json!({"id": "Martin Oakley"})),
            call(&server, "read_person", json!({"id": "Rose Oakley"})),
            call(&server, "read_person", json!({"id": "Thomas Oakley (1921)"})),
        ];
        for (text, _) in &everything {
            let text = text.replace("\"Rose Oakley\"", ""); // what was asked for
            assert!(!text.contains("Rose") && !text.contains("Rosie") && !text.contains("1985"), "{text}");
        }
        assert!(everything[6].0.contains("Thomas Oakley (1921)") && everything[6].0.contains("living-"));
        let source = everything[3].0.split("[[source-").nth(1).unwrap().split("]]").next().unwrap();
        let (text, ok) = call(&server, "read_source", json!({"id": format!("source-{source}")}));
        assert!(ok && !text.contains("Ros"), "{text}");

        let hidden = everything[0].0.lines().find(|line| line.starts_with("living-")).unwrap();
        let shown = call(&server, "read_person", json!({"id": hidden}));
        assert!(shown.1 && shown.0.contains("hidden"), "{}", shown.0);
        let change = json!({"person": hidden, "facts": {"born": "1986"}, "reason": "x", "confidence": "likely"});
        assert!(!call(&server, "propose", change).1);
        let server = Server { living: true, ..server };
        assert!(call(&server, "find_people", json!({"words": "Rose"})).0.contains("Rose Oakley"));
    }

    #[test]
    fn proposes_and_leaves_the_tree_alone() {
        let (dir, server) = server(false);
        let path = dir.path().join("people/Thomas Oakley (1921).md");
        let before = std::fs::read_to_string(&path).unwrap();
        let born = |facts: Value, more: Value| {
            let mut input =
                json!({"person": "[[thomas oakley (1921)]]", "facts": facts, "reason": "x", "confidence": "likely"});
            input.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            call(&server, "propose", input)
        };
        for (facts, more) in [
            (json!({"born": "2 FEB 1921"}), json!({})), // as it is
            (json!({"photo": "x.jpg"}), json!({})),
            (json!({"born": 1921}), json!({})),
            (json!({"born": "1922"}), json!({"evidence": [{"fact": "born", "source": "Nowhere"}]})),
            (json!({"born": "1922"}), json!({"person": "Nobody"})),
            (json!({"born": "1922"}), json!({"person": ""})),
            (json!({"born": "1922"}), json!({"confidence": "very"})),
            (json!({}), json!({"verify": true})),
            (json!({}), json!({"add_parents": ["Vera Holt", "Edith Marsh", "Martin Oakley"]})),
        ] {
            let (text, ok) = born(facts, more);
            assert!(!ok, "{text}");
        }
        assert!(proposals::list(dir.path()).is_empty());
        assert!(born(json!({"born": "3 FEB 1921"}), json!({})).1);
        assert!(!born(json!({"born": "3 FEB 1921"}), json!({})).1, "twice");
        assert_eq!(proposals::list(dir.path())[0].facts[0].old, "2 FEB 1921");
        assert!(
            call(&server, "list_proposals", json!({})).0.contains("Thomas Oakley (1921), born: 3 FEB 1921: waiting")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        assert!(call(&server, "write_note", json!({"title": "../a: b", "text": "Looked."})).1);
        assert_eq!(std::fs::read_dir(dir.path().join("research")).unwrap().count(), 1);
    }
}
