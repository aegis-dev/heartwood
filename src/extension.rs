//! How AI apps are told to start this program: an extension for the Claude desktop app, which is a zip file with a
//! description and a script that starts the Heartwood on the computer, and a text to paste for other apps.

use serde_json::{Value, json};
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Whose tree the AI works on
#[derive(Clone)]
pub enum For {
    /// The one that is open in Heartwood
    Heartwood,
    /// One that is kept elsewhere, and the folder of documents
    Elsewhere(Option<PathBuf>),
}

impl For {
    pub fn file(&self) -> &'static str {
        match self {
            For::Heartwood => "Heartwood.mcpb",
            For::Elsewhere(_) => "Heartwood research tools.mcpb",
        }
    }
}

/// The logo, for the lists of the AI apps
pub const ICON: &[u8] = include_bytes!("../icons/icon.png");

/// The Claude app has the Node.js that runs it
const SCRIPT: &str = include_str!("extension.js");
const SCRIPT_FILE: &str = "server/index.js";

fn manifest(whose: &For) -> Value {
    // the app takes the first argument for the script
    let script = format!("${{__dirname}}/{SCRIPT_FILE}");
    // both can be installed at once, so their names differ
    let (name, title, about, more, args, settings) = match whose {
        For::Heartwood => (
            "heartwood",
            "Heartwood",
            "Check and develop the family tree that is open in Heartwood",
            "The AI reads the tree and proposes changes. You accept or reject them in Heartwood.",
            json!([script]),
            json!({}),
        ),
        For::Elsewhere(_) => (
            "heartwood-research",
            "Heartwood research tools",
            "Research a family tree that you keep anywhere",
            "The AI learns how to verify people with records, reads old handwriting, registers and archives, and checks \
             trees that were exported as GEDCOM. You enter what you accept into your own tree.",
            json!([script, "--documents=${user_config.documents}"]),
            json!({
                "documents": {
                    "type": "directory",
                    "title": "Documents and exported trees",
                    "description": "The AI may read the scans, books and GEDCOM files in this folder. It changes nothing there",
                    "required": false,
                },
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
        "icon": "icon.png",
        "author": {"name": "Heartwood"},
        "server": {
            "type": "node",
            "entry_point": SCRIPT_FILE,
            "mcp_config": {"command": "node", "args": args},
        },
        "user_config": settings,
        "tools_generated": true,
        "prompts_generated": true,
        "compatibility": {"platforms": ["win32", "darwin", "linux"]},
    })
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
        For::Heartwood => ("heartwood", vec!["--mcp".to_string()]),
        For::Elsewhere(folder) => {
            let folder = folder.as_deref().map(text).unwrap_or_default();
            ("heartwood-research", vec!["--mcp".into(), format!("--documents={folder}")])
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

/// Writes the extension
pub fn save(to: &Path, whose: &For) -> Result<(), String> {
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let mut zip = ZipWriter::new(File::create(to)?);
        let manifest = serde_json::to_string_pretty(&manifest(whose))?;
        for (name, content) in
            [("manifest.json", manifest.as_bytes()), ("icon.png", ICON), (SCRIPT_FILE, SCRIPT.as_bytes())]
        {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(content)?;
        }
        zip.finish()?;
        Ok(())
    };
    write().map_err(|e| format!("Could not write {}: {e}", to.display()))
}

#[test]
fn holds_a_script() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.mcpb");
    save(&file, &For::Heartwood).unwrap();
    let mut zip = zip::ZipArchive::new(File::open(file).unwrap()).unwrap();
    let manifest: Value = serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
    assert!(manifest["user_config"]["tree"].is_null(), "it follows the window");
    let mut icon = Vec::new();
    std::io::copy(&mut zip.by_name(manifest["icon"].as_str().unwrap()).unwrap(), &mut icon).unwrap();
    assert!(icon == ICON && image::load_from_memory(&icon).is_ok());
    let script = manifest["server"]["entry_point"].as_str().unwrap();
    assert_eq!(std::io::read_to_string(zip.by_name(script).unwrap()).unwrap(), SCRIPT);
}

#[test]
fn needs_no_tree() {
    let manifest = manifest(&For::Elsewhere(None));
    assert_eq!(manifest["server"]["mcp_config"]["args"][1], "--documents=${user_config.documents}");
    let elsewhere = For::Elsewhere(Some("/scans".into()));
    assert!(setup(Setup::Json, &elsewhere).unwrap().contains("--documents=/scans"));
    let elsewhere = For::Elsewhere(Some("/Ann's scans".into()));
    assert!(setup(Setup::Codex, &elsewhere).unwrap().ends_with("args = [\"--mcp\",\"--documents=/Ann's scans\"]\n"));
    assert!(setup(Setup::ClaudeCode, &For::Heartwood).unwrap().contains(" heartwood -- '"));
}
