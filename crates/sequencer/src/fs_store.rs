//! `ObjectStore` on a folder, for development and tests. Production uses R2.
use library_core::{BoxFuture, ErrorCode, LibraryError, ObjectStore};
use std::path::PathBuf;

pub struct FsStore {
    root: PathBuf,
}

impl FsStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Keys are ours (`tenants/<uuid>/...`), but a bad one must still never leave the folder.
    fn path(&self, key: &str) -> Result<PathBuf, LibraryError> {
        let ok = !key.is_empty()
            && key.len() <= 512
            && !key.starts_with('/')
            && key
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != "..")
            && key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.'));
        if ok {
            Ok(self.root.join(key))
        } else {
            Err(LibraryError::new(
                ErrorCode::InvalidParams,
                "Bad object key.",
            ))
        }
    }
}

impl ObjectStore for FsStore {
    fn put<'a>(&'a self, key: &'a str, bytes: Vec<u8>) -> BoxFuture<'a, Result<(), LibraryError>> {
        Box::pin(async move {
            let p = self.path(key)?;
            let dir = p.parent().ok_or_else(LibraryError::internal)?;
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|_| LibraryError::internal())?;
            // Write then rename, so a reader never sees half an object.
            let tmp = p.with_extension(format!("tmp-{}", uuid::Uuid::new_v4().simple()));
            tokio::fs::write(&tmp, bytes)
                .await
                .map_err(|_| LibraryError::internal())?;
            tokio::fs::rename(&tmp, &p)
                .await
                .map_err(|_| LibraryError::internal())
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<u8>, LibraryError>> {
        Box::pin(async move {
            tokio::fs::read(self.path(key)?)
                .await
                .map_err(|_| LibraryError::new(ErrorCode::NotFound, "No such object."))
        })
    }
}
