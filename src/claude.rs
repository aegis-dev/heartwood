//! Runs Claude Code, the user's own and signed in by the user, and tells what it writes. Heartwood never sees
//! the account. Claude gets the tools of `mcp.rs` and no others: no shell, no files, no web. The best model decides, and
//! can send a cheaper one to search.

use crate::dates::seconds_of;
use crate::usage::{self, Limit, Meter, Plan, Used};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// Reads old handwriting best of the models compared: 60 of 61 names, where Sonnet read 49 and Haiku 26
const MODEL: &str = "opus";
const SEARCHER: &str = "sonnet";
/// What the searcher gets: all that reads, nothing that proposes or writes
const SEARCHER_TOOLS: [&str; 10] = [
    "find_people",
    "read_person",
    "read_guide",
    "list_sources",
    "read_source",
    "list_resources",
    "open_page",
    "list_documents",
    "open_document",
    "zoom",
];

/// Enough of Claude in Chrome to search and read: no scripts, uploads or recordings
const BROWSER_TOOLS: [&str; 9] = [
    "tabs_context_mcp",
    "tabs_create_mcp",
    "tabs_close_mcp",
    "navigate",
    "computer",
    "find",
    "form_input",
    "read_page",
    "get_page_text",
];

/// Whether Claude can be asked something
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// Still being looked up
    Unknown,
    Missing,
    SignedOut,
    Ready,
}

#[derive(Debug, PartialEq)]
pub enum Event {
    /// The conversation's id, for going on with it
    Session(String),
    Text(String),
    /// The name of a tool that is used
    Tool(String),
    /// The user's plan is nearly used up
    Low,
    /// What the question has cost so far
    Used(Used),
    Done,
    Failed(String),
}

/// Where Claude Code is: on the PATH, or where its installer puts it, which a running desktop may not know yet
fn find() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) { &["claude.exe", "claude.cmd"] } else { &["claude"] };
    let path = std::env::var_os("PATH").unwrap_or_default();
    #[allow(deprecated)] // it is right again since Rust 1.85
    let home = std::env::home_dir().unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).filter(|dir| dir.is_absolute()).collect();
    dirs.extend([home.join(".local/bin"), home.join("AppData/Roaming/npm"), "/opt/homebrew/bin".into()]);
    dirs.push("/usr/local/bin".into());
    dirs.iter().flat_map(|dir| names.iter().map(move |name| dir.join(name))).find(|path| path.is_file())
}

/// Windows is told whether a program gets a console window
fn with_flags(program: &Path, _flags: u32) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, _flags);
    command
}

/// A program without a window
pub fn command(program: &Path) -> Command {
    with_flags(program, 0x08000000)
}

pub fn status() -> Status {
    let Some(program) = find() else { return Status::Missing };
    let output = command(&program).args(["auth", "status"]).stdin(Stdio::null()).output();
    let answer: Option<Value> = output.ok().and_then(|output| serde_json::from_slice(&output.stdout).ok());
    // a version that can't say is asked anyway, and its answer will tell
    let signed_in = answer.is_none_or(|answer| answer["loggedIn"].as_bool().unwrap_or(true));
    if signed_in { Status::Ready } else { Status::SignedOut }
}

/// How much of the user's plan is used. Asks Claude Code and not Claude, so it costs nothing. Nothing comes back for
/// accounts without such limits, or if Claude Code changes this: it calls the question experimental.
pub fn plan(dir: &Path) -> Option<Plan> {
    let program = find().filter(|_| !cfg!(test))?;
    std::fs::create_dir_all(dir).ok()?;
    let mut command = command(&program);
    command.current_dir(dir).args(["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
    command.args(["--verbose", "--strict-mcp-config", "--tools", "", "--setting-sources", ""]);
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let request = json!({"type": "control_request", "request_id": "plan",
        "request": {"subtype": "get_usage", "skip_behaviors": true}});
    writeln!(child.stdin.take()?, "{request}").ok(); // and closes it, so that Claude Code ends
    let stdout = child.stdout.take()?;
    let (send, answer) = channel();
    std::thread::spawn(move || {
        let lines = BufReader::new(stdout).lines().map_while(Result::ok);
        send.send(lines.filter_map(|line| plan_in(&line)).next()).ok();
    });
    let plan = answer.recv_timeout(Duration::from_secs(30)).ok().flatten();
    child.kill().ok();
    child.wait().ok();
    plan
}

fn plan_in(line: &str) -> Option<Plan> {
    let line: Value = serde_json::from_str(line).ok()?;
    let limits = &line["response"]["response"]["rate_limits"];
    let limit = |name: &str| {
        let limit = &limits[name];
        let percent = limit["utilization_precise"].as_f64().or(limit["utilization"].as_f64())?;
        Some(Limit { percent, resets: limit["resets_at"].as_str().and_then(seconds_of) })
    };
    let plan = Plan { at: usage::now(), five_hours: limit("five_hour"), week: limit("seven_day") };
    (plan.five_hours.is_some() || plan.week.is_some()).then_some(plan)
}

/// Opens Claude Code in a window of its own, where the user signs in, in any way it offers
pub fn sign_in() -> Result<(), String> {
    let by_hand = "Open a terminal, type claude, and sign in there. Then come back and check again.";
    let program = find().ok_or(by_hand)?;
    #[cfg(windows)]
    if with_flags(&program, 0x10).spawn().is_ok() {
        return Ok(()); // in a new console
    }
    drop(program);
    Err(by_hand.into())
}

pub struct Question<'a> {
    pub tree: &'a Path,
    /// Where Claude Code is started: an empty folder outside the tree
    pub dir: &'a Path,
    pub text: &'a str,
    /// The conversation to go on with
    pub session: Option<&'a str>,
    /// May living people be named?
    pub living: bool,
    /// May Claude use the user's browser, through Anthropic's extension?
    pub browser: bool,
    /// Another model than `MODEL`
    pub model: Option<&'a str>,
}

/// Asks, and returns the events of the answer with the running program, which can be stopped
pub fn ask(question: &Question) -> Result<(Receiver<Event>, Child), String> {
    let program = find().filter(|_| !cfg!(test)).ok_or("Claude Code is not installed.")?;
    let this = std::env::current_exe().map_err(|e| format!("Could not find Heartwood itself: {e}"))?;
    start(&program, &this, question)
}

fn start(program: &Path, this: &Path, question: &Question) -> Result<(Receiver<Event>, Child), String> {
    let mut args = vec![json!("--mcp"), json!(question.tree)];
    if question.living {
        args.push(json!("--living"));
    }
    if question.browser {
        args.push(json!("--browser"));
    }
    let servers = json!({"mcpServers": {"heartwood": {"type": "stdio", "command": this, "args": args}}});
    // in files, because Windows limits what can be on a command line
    let (config, rules) = (question.dir.join("servers.json"), question.dir.join("rules.md"));
    std::fs::create_dir_all(question.dir)
        .and_then(|()| std::fs::write(&config, servers.to_string()))
        .and_then(|()| std::fs::write(&rules, [crate::skills::RULES, crate::skills::SEARCH].concat()))
        .map_err(|e| format!("Could not write to {}: {e}", question.dir.display()))?;
    // not in a file, which older versions can't read
    let agents = json!({"searcher": {
        "description": "Searches indexes and books for entries, and reports what may fit",
        "prompt": crate::skills::SEARCHER,
        "tools": SEARCHER_TOOLS.map(|tool| format!("mcp__heartwood__{tool}")),
        "model": SEARCHER,
        "maxTurns": 60, // some 20 pages
    }});
    let mut allowed = String::from("mcp__heartwood,Agent");
    if question.browser {
        BROWSER_TOOLS.iter().for_each(|tool| allowed += &format!(",mcp__claude-in-chrome__{tool}"));
    }
    let mut command = command(program);
    command
        // Claude waits for the searcher, and has no other helpers
        .env("CLAUDE_CODE_DISABLE_BACKGROUND_TASKS", "1")
        .env("CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS", "1")
        .current_dir(question.dir)
        .args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"])
        .args(["--include-partial-messages", "--strict-mcp-config", "--disable-slash-commands"])
        .args(["--tools", "Agent", "--allowedTools", &allowed, "--permission-mode", "dontAsk"])
        .args(["--setting-sources", "", "--mcp-config"])
        .arg(&config)
        .arg("--system-prompt-file")
        .arg(&rules)
        .args(["--model", question.model.unwrap_or(MODEL), "--agents", &agents.to_string()]);
    // --strict-mcp-config leaves its tools in
    command.arg(if question.browser { "--chrome" } else { "--no-chrome" });
    if let Some(session) = question.session {
        command.args(["--resume", session]);
    }
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Could not start Claude Code: {e}"))?;
    let (mut stdin, stdout, mut stderr) =
        (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let message = json!({"type": "user", "message": {"role": "user", "content": question.text}});
    let (send, events) = channel();
    std::thread::spawn(move || {
        // it may have ended already, and then its output says why
        writeln!(stdin, "{message}").ok();
        drop(stdin);
        let errors = std::thread::spawn(move || {
            let mut text = String::new();
            stderr.read_to_string(&mut text).ok();
            text
        });
        let (mut ended, mut meter) = (false, Meter::default());
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(line) = serde_json::from_str(&line) else { continue };
            for event in meter.hear(&line).map(Event::Used).into_iter().chain(events_in(&line)) {
                ended |= matches!(event, Event::Done | Event::Failed(_));
                if send.send(event).is_err() {
                    return; // stopped
                }
            }
        }
        if !ended {
            let errors = errors.join().unwrap_or_default();
            let last = errors.lines().rfind(|line| !line.trim().is_empty()).unwrap_or("no reason was given");
            send.send(Event::Failed(format!("Claude Code ended early: {last}"))).ok();
        }
    });
    Ok((events, child))
}

/// What a line of Claude Code's output says. Lines of other kinds are for other programs.
fn events_in(line: &Value) -> Vec<Event> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    match (line["type"].as_str().unwrap_or_default(), line["subtype"].as_str().unwrap_or_default()) {
        ("system", "init") => {
            let mut events = vec![Event::Session(text(&line["session_id"]))];
            let servers = line["mcp_servers"].as_array().into_iter().flatten();
            if servers.clone().any(|server| server["status"] == "failed") {
                events.push(Event::Failed("Claude can't reach the tree: Heartwood's tools did not start.".into()));
            }
            events
        }
        // what the searcher says is for Claude
        ("stream_event", _) if line["parent_tool_use_id"].is_string() => Vec::new(),
        ("stream_event", _) => {
            let delta = &line["event"]["delta"];
            if delta["type"] == "text_delta" { vec![Event::Text(text(&delta["text"]))] } else { Vec::new() }
        }
        ("assistant", _) => {
            let blocks = line["message"]["content"].as_array().into_iter().flatten();
            let tools = blocks.filter(|block| block["type"] == "tool_use");
            tools.map(|tool| Event::Tool(text(&tool["name"]).trim_start_matches("mcp__heartwood__").into())).collect()
        }
        ("rate_limit_event", _) => {
            let status = &line["rate_limit_info"]["status"];
            if status == "allowed_warning" || status == "rejected" { vec![Event::Low] } else { Vec::new() }
        }
        ("result", _) if line["is_error"].as_bool().unwrap_or(false) => {
            let errors = line["errors"].as_array().into_iter().flatten().map(text).collect::<Vec<_>>().join(" ");
            let said = Some(text(&line["result"])).filter(|said| !said.is_empty()).unwrap_or(errors);
            vec![Event::Failed(if said.is_empty() { "Claude Code reported an error.".into() } else { said })]
        }
        ("result", _) => vec![Event::Done],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_the_output() {
        let failed = |text: &str| vec![Event::Failed(text.into())];
        for (line, events) in [
            (r#"{"type":"system","subtype":"status"}"#, vec![]),
            (
                r#"{"type":"system","subtype":"init","session_id":"a","mcp_servers":[{"status":"pending"}]}"#,
                vec![Event::Session("a".into())],
            ),
            (
                r#"{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Hi"}}}"#,
                vec![Event::Text("Hi".into())],
            ),
            (
                r#"{"type":"stream_event","parent_tool_use_id":"1","event":{"delta":{"type":"text_delta","text":"Hi"}}}"#,
                vec![],
            ),
            (r#"{"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"Hm"}}}"#, vec![]),
            (
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"mcp__heartwood__check_tree"}]}}"#,
                vec![Event::Tool("check_tree".into())],
            ),
            (r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#, vec![]),
            (r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning"}}"#, vec![Event::Low]),
            (r#"{"type":"result","subtype":"success","is_error":false,"result":"Hi"}"#, vec![Event::Done]),
            (
                r#"{"type":"result","subtype":"success","is_error":true,"result":"Not signed in"}"#,
                failed("Not signed in"),
            ),
            (r#"{"type":"result","subtype":"error","is_error":true,"errors":["No session"]}"#, failed("No session")),
        ] {
            assert_eq!(events_in(&serde_json::from_str(line).unwrap()), events, "{line}");
        }
    }

    #[test]
    fn understands_the_limits() {
        let line = r#"{"type":"control_response","response":{"subtype":"success","request_id":"plan","response":{
            "rate_limits":{"five_hour":{"utilization":34,"utilization_precise":33.6,"resets_at":"1970-01-02T00:00:00Z"},
            "seven_day":{"utilization":null,"resets_at":null}}}}}"#;
        let plan = plan_in(line).unwrap();
        assert_eq!(plan.five_hours, Some(Limit { percent: 33.6, resets: Some(86400) }));
        assert_eq!(plan.week, None);
        assert_eq!(plan_in(r#"{"type":"control_response","response":{"response":{"rate_limits":null}}}"#), None);
        assert_eq!(plan_in(r#"{"type":"control_response","response":{"subtype":"error","error":"Unknown"}}"#), None);
    }

    #[cfg(unix)]
    #[test]
    fn runs_and_ends() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("claude");
        let run = |script: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            let work = dir.path().join("work");
            let question = Question {
                tree: Path::new("/a tree"),
                dir: &work,
                text: "Hi\nyou",
                session: Some("7"),
                living: false,
                browser: false,
                model: Some("haiku"),
            };
            let (events, mut child) = start(&program, Path::new("/app"), &question).unwrap();
            let events: Vec<Event> = events.iter().collect();
            child.wait().unwrap();
            events
        };
        let echo = r#"read -r line; case "$line$*" in *'Hi\nyou'*'--resume 7'*) echo '{"type":"result"}';; esac"#;
        assert_eq!(run(echo), [Event::Used(Used::default()), Event::Done]);
        let servers = std::fs::read_to_string(dir.path().join("work/servers.json")).unwrap();
        assert!(servers.contains(r#""args":["--mcp","/a tree"]"#), "{servers}");
        assert_eq!(run("echo 'bad option' >&2; exit 1"), [Event::Failed("Claude Code ended early: bad option".into())]);
    }

    /// What the real Claude answers about the invented family
    fn ask_real_claude(text: &str, resource: Option<&str>, model: Option<&str>, file: Option<&Path>) -> Vec<Event> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = tempfile::tempdir().unwrap();
        let (tree, work) = (dir.path().join("Oakley family"), dir.path().join("work"));
        std::fs::create_dir(&tree).unwrap();
        crate::import::import(&tree, &root.join("tests/data/oakley.ged")).unwrap();
        // she is in the register of Šilalė, and nothing is known of her parents
        let heva = "---\nname: Heva Stanikaitė\nsex: F\nborn: ABT 1673\nbirthplace: Kūtymai, Šilalė\n---\n";
        std::fs::write(tree.join("people/Heva Stanikaitė.md"), heva).unwrap();
        if let Some(url) = resource {
            std::fs::create_dir(tree.join("resources")).unwrap();
            std::fs::write(tree.join("resources/Place.md"), format!("---\nurl: {url}\n---\n")).unwrap();
        }
        if let Some(file) = file {
            let name = crate::import::add_file(&tree, "page", file).unwrap();
            std::fs::write(tree.join("sources/Page.md"), format!("---\nfile: {name}\n---\n")).unwrap();
        }
        assert_eq!(status(), Status::Ready);
        let this = root.join("target/debug").join(format!("heartwood{}", std::env::consts::EXE_SUFFIX));
        let question = Question { tree: &tree, dir: &work, text, session: None, living: false, browser: false, model };
        let (events, mut child) = start(&find().unwrap(), &this, &question).unwrap();
        let events: Vec<Event> = events.iter().collect();
        child.wait().unwrap();
        for event in &events {
            match event {
                Event::Text(text) => print!("{text}"),
                Event::Used(used) if used.totals.is_empty() => {}
                other => println!("\n{other:?}"),
            }
        }
        for proposal in crate::proposals::list(&tree) {
            println!("{}", serde_json::to_string_pretty(&proposal).unwrap());
        }
        crate::web::clear(&crate::settings::local_dir(&tree).unwrap()).unwrap();
        assert_eq!(events.last(), Some(&Event::Done));
        events
    }

    /// `cargo build && cargo test real -- --ignored --nocapture`
    #[test]
    #[ignore = "asks Claude with the account that is signed in"]
    fn real_claude_checks_a_tree() {
        let events = ask_real_claude(&crate::skills::task("check", "").unwrap(), None, None, None);
        assert!(events.contains(&Event::Tool("check_tree".into())));
    }

    #[test]
    #[ignore = "asks Claude with the account that is signed in, and a website"]
    fn real_claude_searches() {
        let text = "Try out the resource \"Place\": find a handwritten page of a register there that is a picture or a PDF, \
                    zoom in on one entry, and read its names letter by letter. Tell me the address, the entry and which \
                    letters are doubtful. Open at most eight pages.";
        let events = ask_real_claude(text, Some("https://genmetrika.eu"), None, None);
        assert!(events.contains(&Event::Tool("zoom".into())));
    }

    /// Whether it leaves a long search to the cheaper model, and then looks itself
    #[test]
    #[ignore = "asks Claude with the account that is signed in, and a website"]
    fn real_claude_sends_a_searcher() {
        let text = std::env::var("HEARTWOOD_ASK").expect("set HEARTWOOD_ASK to a search in https://genmetrika.eu");
        let events = ask_real_claude(&text, Some("https://genmetrika.eu"), None, None);
        let sent = events.iter().position(|event| *event == Event::Tool("Agent".into())).expect("no searcher");
        assert!(events[sent..].contains(&Event::Tool("zoom".into())));
    }

    /// One step of a run through the tree
    #[test]
    #[ignore = "asks Claude with the account that is signed in, and a website"]
    fn real_claude_works_alone() {
        let text = crate::skills::task("person", "The person: [[Heva Stanikaitė]]").unwrap()
            + "\nThe user's note: https://genmetrika.eu/djvu_metr/silales_gimimo_1672-1688.djvu, pages 18 to 20.";
        let events = ask_real_claude(&text, Some("https://genmetrika.eu"), None, None);
        assert!(events.contains(&Event::Tool("propose".into())));
    }

    /// To compare how models read: `HEARTWOOD_MODEL=haiku HEARTWOOD_FILE=page.jpg HEARTWOOD_ASK="Entry 46" cargo test
    /// real_claude_reads -- --ignored --nocapture`
    #[test]
    #[ignore = "asks Claude with the account that is signed in"]
    fn real_claude_reads() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let (model, file) = (var("HEARTWOOD_MODEL"), var("HEARTWOOD_FILE"));
        let text = format!(
            "{}\nThe document: page. It is the file of the source \"Page\", so `read_source` tells its name. Read only \
             this, without looking anything up on the web: {}",
            include_str!("skills/handwriting.md"),
            var("HEARTWOOD_ASK")
        );
        let events = ask_real_claude(&text, None, Some(&model), Some(Path::new(&file)));
        assert!(events.contains(&Event::Tool("zoom".into())));
    }
}
