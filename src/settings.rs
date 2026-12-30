//! What was chosen in Preferences and the folder that was open, kept as JSON in the user's settings folder.

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folder: Option<PathBuf>,
    pub mode: Mode,
    /// Names of themes
    pub light: String,
    pub dark: String,
    pub font: String,
    /// Has the user seen what an AI learns about the people in the trees?
    pub told_about_ai: bool,
}

impl Global for Settings {}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folder: None,
            mode: Mode::System,
            light: "Heartwood Light".into(),
            dark: "Heartwood Dark".into(),
            font: "Source Sans 3".into(),
            told_about_ai: false,
        }
    }
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// What this computer keeps about a tree and nobody else needs: proposals, what the AI asked, pages that were fetched
pub fn local_dir(tree: &Path) -> Result<PathBuf, String> {
    let tree = tree.canonicalize().map_err(|e| format!("{}: {e}", tree.display()))?;
    if cfg!(test) {
        return Ok(tree.join(".local"));
    }
    let name = tree.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = format!("{name}-{:016x}", crate::research::hash(tree.to_string_lossy().as_bytes()));
    Ok(local_data().ok_or("There is no folder for the app's data")?.join(name))
}

/// Stands for the tree when the AI works on one that is kept elsewhere. It stays empty: what is fetched goes to its
/// local data. The name is what the user sees in Preferences.
pub fn no_tree() -> Result<PathBuf, String> {
    let data = local_data().ok_or("There is no folder for the app's data")?;
    let dir = data.with_file_name("Without a project");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not make {}: {e}", dir.display()))?;
    Ok(dir)
}

/// A folder for each tree
pub fn local_data() -> Option<PathBuf> {
    let dir =
        var("LOCALAPPDATA").or_else(|| var("XDG_DATA_HOME")).or_else(|| Some(var("HOME")?.join(".local/share")))?;
    (!cfg!(test)).then(|| dir.join("heartwood").join("trees"))
}

fn file(name: &str) -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let dir = var("APPDATA").or_else(|| var("XDG_CONFIG_HOME")).or_else(|| Some(var("HOME")?.join(".config")))?;
    Some(dir.join("heartwood").join(name))
}

fn read() -> Settings {
    let text = file("settings.json").and_then(|file| std::fs::read_to_string(file).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub fn install(cx: &mut App) {
    cx.set_global(read());
}

/// The tree in the window that was opened last, for the program that an AI app has started
pub fn open_tree() -> Option<PathBuf> {
    read().folder
}

/// A file that each window keeps locked. The system lets go of it when the program ends, however that happens.
fn lock() -> Option<File> {
    let file = file("open.lock")?;
    file.parent().map(std::fs::create_dir_all);
    File::options().create(true).truncate(false).write(true).open(file).ok()
}

/// While this is kept, `is_open` is true
pub fn keep_open() -> Option<File> {
    lock().filter(|file| file.lock_shared().is_ok())
}

/// Is there a window of Heartwood?
pub fn is_open() -> bool {
    // where files can't be locked, nobody knows
    lock().is_some_and(|file| file.try_lock().is_err())
}

pub fn change(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let settings = cx.global_mut::<Settings>();
    change(settings);
    if let (Some(file), Ok(text)) = (file("settings.json"), serde_json::to_string_pretty(settings)) {
        // only a convenience, so it may fail
        file.parent().map(std::fs::create_dir_all);
        crate::project::write(&file, text).ok();
    }
}

/// When this program was built, in seconds since 1970
pub fn built() -> u64 {
    env!("BUILT").parse().unwrap_or(0)
}

/// Where the program is whose window was opened last
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub path: PathBuf,
    pub built: u64,
}

/// For the copy of this program in the extension, so that it need not be installed again after each update
pub fn note_program() {
    if let (Some(file), Ok(path)) = (file("program.json"), std::env::current_exe()) {
        file.parent().map(std::fs::create_dir_all);
        let text = serde_json::to_string_pretty(&Program { path, built: built() }).expect("it is plain data");
        // only a convenience, so it may fail
        std::fs::write(file, text).ok();
    }
}

pub fn noted_program() -> Option<Program> {
    serde_json::from_str(&std::fs::read_to_string(file("program.json")?).ok()?).ok()
}
