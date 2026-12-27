//! What was chosen in Preferences and the folder that was open, kept as JSON in the user's settings folder.

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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
        }
    }
}

fn file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let var = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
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
