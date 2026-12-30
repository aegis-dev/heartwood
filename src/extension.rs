//! How AI apps are told to start this program: an extension for the Claude desktop app, which is a zip file with the
//! program and a description of it, and a text to paste for other apps.

use crate::settings::{self, Program};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Whose tree the AI works on
#[derive(Clone)]
pub enum For {
    /// One in Heartwood, and the folder to suggest
    Heartwood(Option<PathBuf>),
    /// One that is kept elsewhere, and the folder of documents
    Elsewhere(Option<PathBuf>),
}

impl For {
    pub fn file(&self) -> &'static str {
        match self {
            For::Heartwood(_) => "Heartwood.mcpb",
            For::Elsewhere(_) => "Heartwood research tools.mcpb",
        }
    }
}

fn manifest(program: &str, whose: &For) -> Value {
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let living = json!({
        "type": "boolean",
        "title": "Show people who may be alive",
        "description": "Without this, people who may be alive are hidden from the AI",
        "default": false,
    });
    // both can be installed at once, so their names differ
    let (name, title, about, more, args, settings) = match whose {
        For::Heartwood(tree) => {
            let mut folder = json!({
                "type": "directory",
                "title": "Family tree",
                "description": "The folder of the tree, as you open it in Heartwood",
                "required": true,
            });
            if let Some(tree) = tree {
                folder["default"] = json!(tree);
            }
            (
                "heartwood",
                "Heartwood",
                "Check and develop a family tree that is kept in Heartwood",
                "The AI reads the tree and proposes changes. You accept or reject them in Heartwood.",
                json!(["--mcp", "${user_config.tree}", "--living=${user_config.living}", NEWEST]),
                json!({"tree": folder, "living": living}),
            )
        }
        For::Elsewhere(_) => (
            "heartwood-research",
            "Heartwood research tools",
            "Research a family tree that you keep anywhere",
            "The AI learns how to verify people with records, reads old handwriting, registers and archives, and checks \
             trees that were exported as GEDCOM. You enter what you accept into your own tree.",
            json!(["--mcp", "--documents=${user_config.documents}", "--living=${user_config.living}", NEWEST]),
            json!({
                "documents": {
                    "type": "directory",
                    "title": "Documents and exported trees",
                    "description": "The AI may read the scans, books and GEDCOM files in this folder. It changes nothing there",
                    "required": false,
                },
                "living": living,
            }),
        ),
    };
    json!({
        "manifest_version": "0.3",
        "name": name,
        "display_name": title,
        "version": env!("CARGO_PKG_VERSION"),
        "description": about,
        "long_description": more,
        "author": {"name": "Heartwood"},
        "server": {
            "type": "binary",
            "entry_point": program,
            "mcp_config": {"command": format!("${{__dirname}}/{program}"), "args": args},
        },
        "user_config": settings,
        "tools_generated": true,
        "prompts_generated": true,
        "compatibility": {"platforms": [platform]},
    })
}

/// The program inside the extension is started with this: it lets the Heartwood that the user opened last do the work,
/// which is newer after an update
pub const NEWEST: &str = "--newest";

/// Is there one that is not older than this program?
fn newer(noted: Option<Program>, own: &Path) -> Option<PathBuf> {
    let noted = noted.filter(|noted| noted.built >= settings::built() && noted.path.is_file())?;
    let same = noted.path.canonicalize().ok() == own.canonicalize().ok();
    (!same).then_some(noted.path)
}

/// Speaks to the AI app in place of this program until the app is done. False if this one has to do it.
pub fn hand_over(arguments: &[OsString]) -> bool {
    let program = own().ok().and_then(|own| newer(settings::noted_program(), &own));
    // input and output go straight to the other one
    let started = program.and_then(|program| Command::new(program).arg("--mcp").args(arguments).spawn().ok());
    started.is_some_and(|mut program| program.wait().is_ok())
}

fn own() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Could not find Heartwood itself: {e}"))
}

/// How a program wants to be told about this one
#[derive(Clone, Copy)]
pub enum Setup {
    /// What most take
    Json,
    /// A command for the terminal
    ClaudeCode,
    /// TOML, which ChatGPT for the desktop reads too
    Codex,
}

/// The setup for other programs that speak the Model Context Protocol
pub fn setup(form: Setup, whose: &For) -> Result<String, String> {
    let (name, args) = match whose {
        For::Heartwood(tree) => ("heartwood", vec!["--mcp".into(), tree.as_deref().map(text).unwrap_or_default()]),
        For::Elsewhere(folder) => {
            let folder = folder.as_ref().map(|folder| format!("--documents={}", folder.display()));
            ("heartwood-research", ["--mcp".into()].into_iter().chain(folder).collect())
        }
    };
    let own = text(&own()?);
    // both forms of a text in quotes are the same in JSON and in TOML
    Ok(match form {
        Setup::Json => {
            let setup = json!({"mcpServers": {name: {"command": own, "args": args}}});
            serde_json::to_string_pretty(&setup).expect("it is plain data")
        }
        Setup::ClaudeCode => {
            let args: Vec<String> = [own].iter().chain(&args).map(|arg| quoted(arg)).collect();
            format!("claude mcp add --scope user {name} -- {}", args.join(" "))
        }
        Setup::Codex => format!("[mcp_servers.{name}]\ncommand = {}\nargs = {}\n", json!(own), json!(args)),
    })
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// For a terminal: in PowerShell and in the shells of macOS and Linux, nothing in single quotes has a meaning
fn quoted(text: &str) -> String {
    let quote = if cfg!(windows) { "''" } else { r"'\''" };
    format!("'{}'", text.replace('\'', quote))
}

/// Writes the extension with the program that is running
pub fn save(to: &Path, whose: &For) -> Result<(), String> {
    pack(&own()?, to, whose)
}

fn pack(own: &Path, to: &Path, whose: &For) -> Result<(), String> {
    let program = format!("server/heartwood{}", std::env::consts::EXE_SUFFIX);
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let mut own = BufReader::new(File::open(own)?);
        let mut zip = ZipWriter::new(File::create(to)?);
        zip.start_file("manifest.json", SimpleFileOptions::default())?;
        zip.write_all(serde_json::to_string_pretty(&manifest(&program, whose))?.as_bytes())?;
        zip.start_file(program.as_str(), SimpleFileOptions::default().unix_permissions(0o755))?;
        std::io::copy(&mut own, &mut zip)?;
        zip.finish()?;
        Ok(())
    };
    write().map_err(|e| format!("Could not write {}: {e}", to.display()))
}

#[test]
fn holds_the_program() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mcpb");
    let own = dir.path().join("own");
    std::fs::write(&own, "program").unwrap();
    pack(&own, &file, &For::Heartwood(Some("/a tree".into()))).unwrap();
    let mut zip = zip::ZipArchive::new(File::open(file).unwrap()).unwrap();
    let manifest: Value = serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["user_config"]["tree"]["default"], "/a tree");
    let program = manifest["server"]["entry_point"].as_str().unwrap();
    assert_eq!(std::io::read_to_string(zip.by_name(program).unwrap()).unwrap(), "program");
}

#[test]
fn lets_the_newest_work() {
    let dir = tempfile::tempdir().unwrap();
    let [own, other] = ["own", "other"].map(|name| dir.path().join(name));
    std::fs::write(&own, "").unwrap();
    let noted = |path: &Path, built: u64| Some(Program { path: path.into(), built });
    let now = settings::built();
    assert!(newer(noted(&other, now), &own).is_none(), "it is gone");
    std::fs::write(&other, "").unwrap();
    assert_eq!(newer(noted(&other, now), &own), Some(other.clone()));
    assert!(newer(noted(&other, now - 1), &own).is_none(), "it is older");
    assert!(newer(noted(&own, now), &own).is_none() && newer(None, &own).is_none());
}

#[test]
fn needs_no_tree() {
    let manifest = manifest("heartwood", &For::Elsewhere(None));
    assert!(manifest["user_config"]["tree"].is_null());
    assert_eq!(manifest["server"]["mcp_config"]["args"][1], "--documents=${user_config.documents}");
    let elsewhere = For::Elsewhere(Some("/scans".into()));
    assert!(setup(Setup::Json, &elsewhere).unwrap().contains("--documents=/scans"));
    let tree = For::Heartwood(Some("/Ann's tree".into()));
    assert!(setup(Setup::ClaudeCode, &tree).unwrap().contains(" heartwood -- '"));
    assert!(setup(Setup::Codex, &tree).unwrap().ends_with("args = [\"--mcp\",\"/Ann's tree\"]\n"));
}
