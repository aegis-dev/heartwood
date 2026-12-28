//! Files and folders that the user gives to Claude to read. They are copied only when the message is sent.

use crate::import;
use crate::project::{self, IMAGE_TYPES};
use crate::web::{self, BOOKS, TEXTS};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// More than this is a folder that was chosen by mistake, such as the whole disk
const MOST: usize = 1000;
/// A small archive can unpack to fill the disk
const MOST_UNPACKED: u64 = 2 << 30;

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
        let kinds = format!("{}, {}, {} and zip files", BOOKS.join(", "), IMAGE_TYPES.join(", "), TEXTS.join(", "));
        let mut attachment = Attachment { label: name.clone(), ..Default::default() };
        if !path.is_dir() {
            if !readable(path) && ending(path) != "zip" {
                return Err(format!("Claude can't read {name}. It reads {kinds}."));
            }
            if ending(path) == "zip" && entries(&mut archive(path)?).is_empty() {
                return Err(format!("There is nothing in {name} that Claude can read. It reads {kinds}."));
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
            } else if kind.is_file() && (readable(&path) || ending(&path) == "zip") {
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
        let mut names = Vec::new();
        for (path, name) in &self.files {
            if ending(path) == "zip" {
                unpack(&folder, path, name, &mut names)?;
            } else {
                let size = fs::metadata(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?.len();
                names.push(copy(&folder, path, name, size, || import::open(path))?);
            }
        }
        Ok(names)
    }
}

/// `path` has the ending of the file, and `open` gives what is in it, as often as it is asked
fn copy<R: Read>(
    folder: &Path,
    path: &Path,
    name: &str,
    size: u64,
    mut open: impl FnMut() -> Result<R, String>,
) -> Result<String, String> {
    let (name, ending) = (project::file_name(name), format!(".{}", ending(path)));
    // a folder may be attached again when there is more in it
    for there in project::numbered(&name).map(|name| folder.join(name + &ending)).take_while(|path| path.exists()) {
        let mut new = Vec::new();
        if fs::metadata(&there).is_ok_and(|about| about.len() == size)
            && open()?.read_to_end(&mut new).is_ok()
            && fs::read(&there).is_ok_and(|old| old == new)
        {
            return Ok(there.file_name().unwrap_or_default().to_string_lossy().into_owned());
        }
    }
    import::add_file_as(folder, &name, &ending, open()?)
}

fn archive(path: &Path) -> Result<ZipArchive<File>, String> {
    ZipArchive::new(import::open(path)?).map_err(|e| format!("Could not open {}: {e}", path.display()))
}

/// The files in an archive that Claude can read, with their places in it. Archives in it stay closed.
fn entries(zip: &mut ZipArchive<File>) -> Vec<(usize, PathBuf)> {
    let files = (0..zip.len()).filter_map(|i| {
        let file = zip.by_index_raw(i).ok().filter(|file| file.is_file())?;
        Some((i, PathBuf::from(file.name().ok()?.replace('\\', "/"))))
    });
    let hidden = |path: &Path| path.iter().any(|part| part == "__MACOSX") || stem(path).starts_with('.');
    files.filter(|(_, path)| readable(path) && !hidden(path)).collect()
}

/// Copies what is in an archive. Its paths only name the copies, so none can lead out of the folder.
fn unpack(folder: &Path, path: &Path, name: &str, names: &mut Vec<String>) -> Result<(), String> {
    let mut zip = archive(path)?;
    let entries = entries(&mut zip);
    if entries.len() > MOST {
        return Err(format!("There are more than {MOST} files in {}.", path.display()));
    }
    let mut left = MOST_UNPACKED;
    for (i, inner) in entries {
        let failed = |e: &dyn std::fmt::Display| format!("Could not unpack {}: {e}", inner.display());
        let mut content = Vec::new();
        zip.by_index(i).map_err(|e| failed(&e))?.take(left + 1).read_to_end(&mut content).map_err(|e| failed(&e))?;
        let size = content.len() as u64;
        left = left.checked_sub(size).ok_or_else(|| failed(&"it is too large"))?;
        let inner_name =
            inner.with_extension("").iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join(" - ");
        names.push(copy(folder, &inner, &format!("{name} - {inner_name}"), size, || Ok(&content[..]))?);
    }
    Ok(())
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn ending(path: &Path) -> String {
    path.extension().map(|ending| ending.to_string_lossy().to_lowercase()).unwrap_or_default()
}

pub fn readable(path: &Path) -> bool {
    let ending = ending(path);
    [&BOOKS[..], &IMAGE_TYPES, &TEXTS].concat().contains(&&*ending)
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

    #[test]
    fn an_archive() {
        let dir = tempfile::tempdir().unwrap();
        let (tree, zip) = (dir.path().join("tree"), dir.path().join("Hull.ZIP"));
        fs::create_dir(&tree).unwrap();
        let files = [("../1926/p. 1.JPG", "one"), ("list.docx", "two"), ("a.exe", "no"), ("__MACOSX/list.docx", "no")];
        fs::write(&zip, crate::convert::tests::archive(&files)).unwrap();
        for _ in 0..2 {
            let names = Attachment::new(&zip).unwrap().copy(&tree).unwrap();
            assert_eq!(names, ["Hull - .. - 1926 - p. 1.jpg", "Hull - list.docx"]);
        }
        assert_eq!(fs::read_dir(web::documents_dir(&tree).unwrap()).unwrap().count(), 2);
        fs::write(&zip, crate::convert::tests::archive(&files[2..])).unwrap();
        assert!(Attachment::new(&zip).unwrap_err().contains("nothing"));
        fs::write(&zip, "PK").unwrap();
        assert!(Attachment::new(&zip).is_err());
    }
}
