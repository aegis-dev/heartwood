#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod describe;
mod gedcom;
mod import;
mod project;

use project::{Note, Project};
use std::collections::BTreeMap;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

// The commands keep no state: the interface says which folder it is showing.
// "async" runs them off the main thread, so the window stays responsive.

/// The folder given on the command line, if any
#[tauri::command]
fn initial_folder() -> Option<PathBuf> {
    std::env::args_os().nth(1).and_then(|dir| std::path::absolute(dir).ok())
}

#[tauri::command(async)]
fn open_project(app: AppHandle, dir: PathBuf) -> Result<Project, String> {
    let project = project::open(&dir)?;
    // lets the interface show pictures from this folder
    app.asset_protocol_scope().allow_directory(&dir, true).map_err(|e| e.to_string())?;
    Ok(project)
}

#[tauri::command(async)]
fn import_gedcom(dir: PathBuf, file: PathBuf) -> Result<(), String> {
    import::import(&dir, &file)
}

#[tauri::command(async)]
fn read_note(dir: PathBuf, id: Option<String>) -> Result<Note, String> {
    project::note(&dir, id.as_deref())
}

#[tauri::command(async)]
fn save_person(
    dir: PathBuf,
    id: String,
    changes: BTreeMap<String, Option<String>>,
    body: Option<String>,
) -> Result<(), String> {
    project::save(&dir, &id, &changes, body.as_deref())
}

#[tauri::command(async)]
fn set_photo(dir: PathBuf, id: String, file: PathBuf) -> Result<(), String> {
    let photo = import::add_picture(&dir, &id, &file)?;
    project::save(&dir, &id, &BTreeMap::from([("photo".into(), Some(photo))]), None)
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            initial_folder,
            open_project,
            import_gedcom,
            read_note,
            save_person,
            set_photo
        ])
        .run(tauri::generate_context!())
        .expect("could not start Heartwood");
}
