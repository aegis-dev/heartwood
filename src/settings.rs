//! What was chosen in Preferences and the folder that was open, kept as JSON in the user's settings folder.

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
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
    /// May Claude use the user's own browser for sites with a login? None if not asked yet
    pub browser: Option<bool>,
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
            browser: None,
        }
    }
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// What this computer keeps about a tree and nobody else needs: chats, proposals, pages that were fetched
pub fn local_dir(tree: &Path) -> Result<PathBuf, String> {
    let tree = tree.canonicalize().map_err(|e| format!("{}: {e}", tree.display()))?;
    if cfg!(test) {
        return Ok(tree.join(".local"));
    }
    let name = tree.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = format!("{name}-{:016x}", crate::research::hash(tree.to_string_lossy().as_bytes()));
    Ok(local_data().ok_or("There is no folder for the app's data")?.join(name))
}

/// Stands for the tree when Claude works on one that is kept elsewhere. It stays empty: what is fetched goes to its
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

fn file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let dir = var("APPDATA").or_else(|| var("XDG_CONFIG_HOME")).or_else(|| Some(var("HOME")?.join(".config")))?;
    Some(dir.join("heartwood").join("settings.json"))
}

pub fn install(cx: &mut App) {
    let text = file().and_then(|file| std::fs::read_to_string(file).ok());
    cx.set_global::<Settings>(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default());
}

pub fn change(cx: &mut App, change: impl FnOnce(&mut Settings)) {
    let settings = cx.global_mut::<Settings>();
    change(settings);
    if let (Some(file), Ok(text)) = (file(), serde_json::to_string_pretty(settings)) {
        // only a convenience, so it may fail
        file.parent().map(std::fs::create_dir_all);
        std::fs::write(file, text).ok();
    }
}
