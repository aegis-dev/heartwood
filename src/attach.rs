//! Files and folders that the user gives to Claude to read. They are copied only when the message is sent.

use crate::import;
use crate::project::{self, IMAGE_TYPES};
use crate::web::{self, TEXTS};
use std::fs;
use std::path::{Path, PathBuf};

/// More than this is a folder that was chosen by mistake, such as the whole disk
const MOST: usize = 1000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attachment {
    /// What the user sees
    pub label: String,
    /// The files, and what to call the copies
    files: Vec<(PathBuf, String)>,
}

impl Attachment {
    /// A file, or everything in a folder that Claude can read
    pub fn new(path: &Path) -> Result<Self, String> {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        let kinds =
            format!("PDF and DjVu files, pictures ({}) and texts ({})", IMAGE_TYPES.join(", "), TEXTS.join(", "));
        let mut attachment = Attachment { label: name.clone(), ..Default::default() };
        if !path.is_dir() {
            if !readable(path) {
                return Err(format!("Claude can't read {name}. It reads {kinds}."));
            }
            attachment.files.push((path.to_path_buf(), stem(path)));
            return Ok(attachment);
        }
        let mut others = 0;
        attachment.walk(path, &name, &mut others)?;
        attachment.label = match (attachment.files.len(), others) {
            (0, _) => return Err(format!("There is nothing in {name} that Claude can read. It reads {kinds}.")),
            (1, 0) => format!("{name} (1 file)"),
            (count, 0) => format!("{name} ({count} files)"),
            (count, _) => format!("{name} ({count} files, {others} left out)"),
        };
        Ok(attachment)
    }

    fn walk(&mut self, dir: &Path, name: &str, others: &mut usize) -> Result<(), String> {
        let failed = |e| format!("Could not read {}: {e}", dir.display());
        let mut entries = fs::read_dir(dir).map_err(failed)?.collect::<Result<Vec<_>, _>>().map_err(failed)?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let (path, kind) = (entry.path(), entry.file_type().map_err(failed)?);
            // links are not followed: they can lead anywhere, also in a circle
            if kind.is_dir() {
                self.walk(&path, &format!("{name} - {}", entry.file_name().to_string_lossy()), others)?;
            } else if kind.is_file() && readable(&path) {
                self.files.push((path.clone(), format!("{name} - {}", stem(&path))));
            } else {
                *others += 1;
            }
            if self.files.len() > MOST {
                return Err(format!("There are more than {MOST} files. Choose a smaller folder."));
            }
        }
        Ok(())
    }

    /// Copies the files to where Claude can read them, and says what they are called there
    pub fn copy(&self, tree: &Path) -> Result<Vec<String>, String> {
        let folder = web::documents_dir(tree)?;
        self.files.iter().map(|(path, name)| copy(&folder, path, &project::file_name(name))).collect()
    }
}

fn copy(folder: &Path, path: &Path, name: &str) -> Result<String, String> {
    let ending = format!(".{}", ending(path));
    // a folder may be attached again when there is more in it
    let there = project::numbered(name).map(|name| name + &ending).take_while(|name| folder.join(name).exists());
    if let Some(same) = there.into_iter().find(|name| same(&folder.join(name), path)) {
        return Ok(same);
    }
    import::add_file_as(folder, name, &ending, import::open(path)?)
}

fn same(a: &Path, b: &Path) -> bool {
    let size = |path| fs::metadata(path).ok().map(|about| about.len());
    size(a) == size(b) && fs::read(a).ok().is_some_and(|a| fs::read(b).is_ok_and(|b| a == b))
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn ending(path: &Path) -> String {
    path.extension().map(|ending| ending.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn readable(path: &Path) -> bool {
    let ending = ending(path);
    [&["pdf", "djvu", "djv"], &IMAGE_TYPES[..], &TEXTS].concat().contains(&&*ending)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_with_folders() {
        let dir = tempfile::tempdir().unwrap();
        let (tree, scans) = (dir.path().join("tree"), dir.path().join("Hull"));
        fs::create_dir_all(scans.join("1926")).unwrap();
        fs::create_dir(&tree).unwrap();
        for (name, text) in [("1926/p. 1.JPG", "one"), ("list.html", "two"), ("setup.exe", "three")] {
            fs::write(scans.join(name), text).unwrap();
        }
        let attachment = Attachment::new(&scans).unwrap();
        assert_eq!(attachment.label, "Hull (2 files, 1 left out)");
        assert_eq!(attachment.copy(&tree).unwrap(), ["Hull - 1926 - p. 1.jpg", "Hull - list.html"]);

        // again, with one that has changed and one more
        fs::write(scans.join("list.html"), "new").unwrap();
        fs::write(scans.join("more.txt"), "").unwrap();
        let names = Attachment::new(&scans).unwrap().copy(&tree).unwrap();
        assert_eq!(names, ["Hull - 1926 - p. 1.jpg", "Hull - list 2.html", "Hull - more.txt"]);
        let kept = web::documents_dir(&tree).unwrap();
        assert_eq!(fs::read_to_string(kept.join("Hull - list.html")).unwrap(), "two");

        assert!(Attachment::new(&scans.join("setup.exe")).unwrap_err().contains("setup.exe"));
        fs::create_dir(dir.path().join("empty")).unwrap();
        assert!(Attachment::new(&dir.path().join("empty")).is_err());
        assert!(Attachment::new(&scans.join("gone.jpg")).unwrap().copy(&tree).is_err());
    }
}
