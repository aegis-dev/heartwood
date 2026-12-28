//! The second way to connect Claude: an extension for the Claude desktop app, a zip file with this program and a
//! description of it.

use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufReader, Write};
use std::path::Path;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

pub const FILE: &str = "Heartwood.mcpb";

fn manifest(program: &str, tree: Option<&Path>) -> Value {
    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    };
    let mut folder = json!({
        "type": "directory",
        "title": "Family tree",
        "description": "The folder of the tree, as you open it in Heartwood",
        "required": true,
    });
    if let Some(tree) = tree {
        folder["default"] = json!(tree);
    }
    json!({
        "manifest_version": "0.3",
        "name": "heartwood",
        "display_name": "Heartwood",
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Check and develop a family tree that is kept in Heartwood",
        "long_description": "Claude reads the tree and proposes changes. You accept or reject them in Heartwood.",
        "author": {"name": "Heartwood"},
        "server": {
            "type": "binary",
            "entry_point": program,
            "mcp_config": {
                "command": format!("${{__dirname}}/{program}"),
                "args": ["--mcp", "${user_config.tree}", "--guide", "--living=${user_config.living}"],
            },
        },
        "user_config": {
            "tree": folder,
            "living": {
                "type": "boolean",
                "title": "Show people who may be alive",
                "description": "Without this, people who may be alive are hidden from Claude",
                "default": false,
            },
        },
        "tools_generated": true,
        "prompts_generated": true,
        "compatibility": {"platforms": [platform]},
    })
}

/// Writes the extension with the program that is running
pub fn save(to: &Path, tree: Option<&Path>) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|e| format!("Could not find Heartwood itself: {e}"))?;
    pack(&own, to, tree)
}

fn pack(own: &Path, to: &Path, tree: Option<&Path>) -> Result<(), String> {
    let program = format!("server/heartwood{}", std::env::consts::EXE_SUFFIX);
    let write = || -> Result<(), Box<dyn std::error::Error>> {
        let mut own = BufReader::new(File::open(own)?);
        let mut zip = ZipWriter::new(File::create(to)?);
        zip.start_file("manifest.json", SimpleFileOptions::default())?;
        zip.write_all(serde_json::to_string_pretty(&manifest(&program, tree))?.as_bytes())?;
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
    let file = dir.path().join(FILE);
    let own = dir.path().join("own");
    std::fs::write(&own, "program").unwrap();
    pack(&own, &file, Some(Path::new("/a tree"))).unwrap();
    let mut zip = zip::ZipArchive::new(File::open(file).unwrap()).unwrap();
    let manifest: Value = serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
    assert_eq!(manifest["user_config"]["tree"]["default"], "/a tree");
    let program = manifest["server"]["entry_point"].as_str().unwrap();
    assert_eq!(std::io::read_to_string(zip.by_name(program).unwrap()).unwrap(), "program");
}
