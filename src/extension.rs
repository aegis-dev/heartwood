//! The second way to connect Claude: an extension for the Claude desktop app, a zip file with this program and a
//! description of it.

use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::{Path, PathBuf};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// Whose tree Claude works on
#[derive(Clone)]
pub enum For {
    /// One in Heartwood, and the folder to suggest
    Heartwood(Option<PathBuf>),
    /// One that is kept elsewhere
    Elsewhere,
}

impl For {
    pub fn file(&self) -> &'static str {
        match self {
            For::Heartwood(_) => "Heartwood.mcpb",
            For::Elsewhere => "Heartwood research tools.mcpb",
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
        "description": "Without this, people who may be alive are hidden from Claude",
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
                "Claude reads the tree and proposes changes. You accept or reject them in Heartwood.",
                json!(["--mcp", "${user_config.tree}", "--guide", "--living=${user_config.living}"]),
                json!({"tree": folder, "living": living}),
            )
        }
        For::Elsewhere => (
            "heartwood-research",
            "Heartwood research tools",
            "Research a family tree that you keep anywhere",
            "Claude learns how to verify people with records, reads old handwriting, registers and archives, and checks \
             trees that were exported as GEDCOM. You enter what you accept into your own tree.",
            json!(["--mcp", "--documents=${user_config.documents}", "--living=${user_config.living}"]),
            json!({
                "documents": {
                    "type": "directory",
                    "title": "Documents and exported trees",
                    "description": "Claude may read the scans, books and GEDCOM files in this folder. It changes nothing there",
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

fn own() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| format!("Could not find Heartwood itself: {e}"))
}

/// The setup for other programs that speak the Model Context Protocol, in the form that most of them take
pub fn setup(documents: &Path) -> Result<String, String> {
    let args = json!(["--mcp", format!("--documents={}", documents.display())]);
    let setup = json!({"mcpServers": {"heartwood-research": {"command": own()?, "args": args}}});
    Ok(serde_json::to_string_pretty(&setup).expect("it is plain data"))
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
fn needs_no_tree() {
    let manifest = manifest("heartwood", &For::Elsewhere);
    assert!(manifest["user_config"]["tree"].is_null());
    assert_eq!(manifest["server"]["mcp_config"]["args"][1], "--documents=${user_config.documents}");
    assert!(setup(Path::new("/scans")).unwrap().contains("--documents=/scans"));
}
