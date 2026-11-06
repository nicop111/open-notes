//! Encrypted attachment blobs as files: `<blob_dir>/<account id>/<blob id>`, written to a
//! temporary file and renamed, so a blob is either complete or absent. Later an S3 backend
//! implements the same operations.

use std::path::{Path, PathBuf};

use futures_util::{Stream, StreamExt};
use tokio::io::AsyncWriteExt;

pub struct FileBlobStore {
    root: PathBuf,
}

pub enum PutOutcome {
    /// Stored (or replaced): size and the key version from the blob's first 4 bytes.
    Created {
        size: u64,
        key_version: u32,
    },
    Existed,
    TooLarge,
    /// Shorter than its key version prefix.
    Malformed,
}

impl FileBlobStore {
    pub fn new(root: impl Into<PathBuf>) -> std::io::Result<FileBlobStore> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Ok(FileBlobStore { root })
    }

    /// Ids are validated by the API (`names::is_valid_record_id`); account ids are UUIDs.
    pub fn path(&self, account_id: &str, id: &str) -> PathBuf {
        self.root.join(account_id).join(id)
    }

    pub async fn exists(&self, account_id: &str, id: &str) -> bool {
        tokio::fs::try_exists(self.path(account_id, id))
            .await
            .unwrap_or(false)
    }

    /// Streams `body` into the blob unless it exists already and `replace` is false (blobs only
    /// change when key rotation re-encrypts them).
    pub async fn put<S, E>(
        &self,
        account_id: &str,
        id: &str,
        mut body: S,
        max_bytes: u64,
        replace: bool,
    ) -> std::io::Result<PutOutcome>
    where
        S: Stream<Item = Result<axum::body::Bytes, E>> + Unpin,
        E: std::fmt::Display,
    {
        let path = self.path(account_id, id);
        if !replace && tokio::fs::try_exists(&path).await? {
            return Ok(PutOutcome::Existed);
        }
        let dir = path.parent().expect("blob paths have a parent");
        tokio::fs::create_dir_all(dir).await?;
        let temp = dir.join(format!(".{id}.{}.tmp", uuid::Uuid::new_v4()));
        let result = async {
            let mut file = tokio::fs::File::create(&temp).await?;
            let mut size = 0u64;
            let mut prefix = Vec::with_capacity(4);
            while let Some(chunk) = body.next().await {
                let chunk = chunk.map_err(|e| std::io::Error::other(e.to_string()))?;
                size += chunk.len() as u64;
                if size > max_bytes {
                    return Ok(PutOutcome::TooLarge);
                }
                let missing = 4 - prefix.len();
                prefix.extend_from_slice(&chunk[..missing.min(chunk.len())]);
                file.write_all(&chunk).await?;
            }
            file.sync_all().await?;
            match <[u8; 4]>::try_from(prefix.as_slice()) {
                Ok(prefix) => Ok(PutOutcome::Created {
                    size,
                    key_version: u32::from_be_bytes(prefix),
                }),
                Err(_) => Ok(PutOutcome::Malformed),
            }
        }
        .await;
        match result {
            Ok(created @ PutOutcome::Created { .. }) => {
                tokio::fs::rename(&temp, &path).await?;
                Ok(created)
            }
            other => {
                let _ = tokio::fs::remove_file(&temp).await;
                other
            }
        }
    }

    pub async fn open(
        &self,
        account_id: &str,
        id: &str,
    ) -> std::io::Result<Option<(tokio::fs::File, u64)>> {
        match tokio::fs::File::open(self.path(account_id, id)).await {
            Ok(file) => {
                let size = file.metadata().await?.len();
                Ok(Some((file, size)))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub async fn delete(&self, account_id: &str, id: &str) -> std::io::Result<()> {
        match tokio::fs::remove_file(self.path(account_id, id)).await {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Deletes all blobs of an account (the `delete-account` command).
    pub fn delete_account(&self, account_id: &str) -> std::io::Result<()> {
        if account_id.is_empty() || account_id.contains(['/', '\\', '.']) {
            return Err(std::io::Error::other("invalid account id"));
        }
        match std::fs::remove_dir_all(self.root.join(account_id)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Deletes every blob (the database was reset, see `SqliteStorage::was_reset`).
    pub fn delete_all(&self) -> std::io::Result<()> {
        for entry in std::fs::read_dir(&self.root)? {
            let path = entry?.path();
            if path.is_dir() {
                std::fs::remove_dir_all(path)?;
            } else {
                std::fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Copies all blobs to `target` (for `opennotes-server backup`). Blobs are immutable, so
    /// copying while the server runs is consistent per file.
    pub fn copy_all(&self, target: &Path) -> std::io::Result<u64> {
        fn copy_dir(from: &Path, to: &Path) -> std::io::Result<u64> {
            std::fs::create_dir_all(to)?;
            let mut count = 0;
            for entry in std::fs::read_dir(from)? {
                let entry = entry?;
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                if entry.file_type()?.is_dir() {
                    count += copy_dir(&entry.path(), &to.join(&name))?;
                } else {
                    std::fs::copy(entry.path(), to.join(&name))?;
                    count += 1;
                }
            }
            Ok(count)
        }
        copy_dir(&self.root, target)
    }
}
