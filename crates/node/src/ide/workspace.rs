//! The folder a member opened in the programming workspace. Every path the app sends is relative to it, and
//! nothing outside it can be listed, read or written: `..`, absolute paths and symlinks that lead out are
//! refused after the path is resolved on disk.
use crate::providers::process::long_path;
use library_core::{ErrorCode, LibraryError};
use serde::Serialize;
use std::path::{Component, Path, PathBuf};

/// The largest file the editor opens. Bigger files are refused rather than truncated.
pub const MAX_READ_BYTES: u64 = 1024 * 1024;
/// The largest text the editor saves in one call.
pub const MAX_WRITE_BYTES: usize = 2 * 1024 * 1024;
/// A folder with more entries than this is listed only this far.
const MAX_ENTRIES: usize = 5000;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Dir,
    File,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// Relative to the workspace root, with `/` between parts.
    pub path: String,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

fn bad(msg: &str) -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, msg)
}

fn not_found() -> LibraryError {
    LibraryError::new(ErrorCode::NotFound, "That file or folder does not exist.")
}

/// The full, resolved form of `p`, without the Windows verbatim prefix.
fn resolved(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok().map(|c| long_path(&c))
}

impl Workspace {
    /// Opens an existing folder. The path must be absolute.
    pub fn open(path: &str) -> Result<Self, LibraryError> {
        let p = Path::new(path);
        if !p.is_absolute() {
            return Err(bad("Choose a folder by its full path."));
        }
        let root = resolved(p).ok_or_else(not_found)?;
        if !root.is_dir() {
            return Err(bad("That is not a folder."));
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn name(&self) -> String {
        self.root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.to_string_lossy().into_owned())
    }

    /// `rel` joined to the root, if it is a plain relative path ("" is the root itself).
    fn join(&self, rel: &str) -> Result<PathBuf, LibraryError> {
        if rel.len() > 4096 || rel.contains('\0') {
            return Err(bad("That path is not valid."));
        }
        let mut out = self.root.clone();
        for part in rel.split(['/', '\\']).filter(|p| !p.is_empty()) {
            let mut c = Path::new(part).components();
            match (c.next(), c.next()) {
                (Some(Component::Normal(n)), None) => out.push(n),
                _ => return Err(bad("That path is outside the project.")),
            }
        }
        Ok(out)
    }

    /// An existing path inside the root, resolved through any symlinks.
    fn existing(&self, rel: &str) -> Result<PathBuf, LibraryError> {
        let p = resolved(&self.join(rel)?).ok_or_else(not_found)?;
        if !p.starts_with(&self.root) {
            return Err(bad("That path is outside the project."));
        }
        Ok(p)
    }

    /// The path relative to the root, with `/`, if `abs` is inside it. The file need not exist yet.
    pub fn relative(&self, abs: &Path) -> Option<String> {
        let full = match resolved(abs) {
            Some(p) => p,
            None => {
                let parent = resolved(abs.parent()?)?;
                parent.join(abs.file_name()?)
            }
        };
        let rest = full.strip_prefix(&self.root).ok()?;
        Some(
            rest.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/"),
        )
    }

    /// One folder's entries: folders first, then files, each by name. `.git` is left out.
    pub fn list(&self, rel: &str) -> Result<Vec<Entry>, LibraryError> {
        let dir = self.existing(rel)?;
        let base = self.relative(&dir).unwrap_or_default();
        let rd = std::fs::read_dir(&dir).map_err(|_| not_found())?;
        let mut out: Vec<Entry> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                if name == ".git" {
                    return None;
                }
                // Follow symlinks for the kind; one that leads outside still shows, but cannot be opened.
                let kind = if std::fs::metadata(e.path()).ok()?.is_dir() {
                    Kind::Dir
                } else {
                    Kind::File
                };
                let path = if base.is_empty() {
                    name.clone()
                } else {
                    format!("{base}/{name}")
                };
                Some(Entry { name, path, kind })
            })
            .take(MAX_ENTRIES)
            .collect();
        out.sort_by(|a, b| {
            (a.kind != Kind::Dir, a.name.to_lowercase())
                .cmp(&(b.kind != Kind::Dir, b.name.to_lowercase()))
        });
        Ok(out)
    }

    /// A text file's contents. Binary files and files over [`MAX_READ_BYTES`] are refused.
    pub fn read(&self, rel: &str) -> Result<String, LibraryError> {
        let p = self.existing(rel)?;
        let meta = std::fs::metadata(&p).map_err(|_| not_found())?;
        if !meta.is_file() {
            return Err(bad("That is not a file."));
        }
        if meta.len() > MAX_READ_BYTES {
            return Err(LibraryError::new(
                ErrorCode::PayloadTooLarge,
                "That file is too large to open here.",
            ));
        }
        let bytes = std::fs::read(&p).map_err(|_| not_found())?;
        if bytes.contains(&0) {
            return Err(bad("That file is not text."));
        }
        String::from_utf8(bytes).map_err(|_| bad("That file is not UTF-8 text."))
    }

    /// Writes a text file, creating it when its folder exists. The folder must be inside the root.
    pub fn write(&self, rel: &str, text: &str) -> Result<(), LibraryError> {
        if text.len() > MAX_WRITE_BYTES {
            return Err(LibraryError::new(
                ErrorCode::PayloadTooLarge,
                "That file is too large to save here.",
            ));
        }
        let target = self.join(rel)?;
        if target == self.root {
            return Err(bad("Name a file to save."));
        }
        let parent = target.parent().ok_or_else(|| bad("Name a file to save."))?;
        let parent = resolved(parent).ok_or_else(not_found)?;
        if !parent.starts_with(&self.root) {
            return Err(bad("That path is outside the project."));
        }
        let name = target
            .file_name()
            .ok_or_else(|| bad("Name a file to save."))?;
        let file = parent.join(name);
        // An existing file (or a symlink) must also resolve inside the root.
        if let Some(r) = resolved(&file) {
            if !r.starts_with(&self.root) {
                return Err(bad("That path is outside the project."));
            }
            if r.is_dir() {
                return Err(bad("That is a folder."));
            }
        }
        std::fs::write(&file, text)
            .map_err(|_| LibraryError::new(ErrorCode::Unavailable, "The file could not be saved."))
    }
}
