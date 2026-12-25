//! The FLOOR export's ready summary: the lock that keeps one writer per summary, and its byte bound.
use std::{
    fs,
    fs::File,
    fs::OpenOptions,
    path::{Path, PathBuf},
};

use crate::bounded_bytes::BoundedBytes;
use anyhow::{bail, ensure, Context};
use serde_json::Value;

const MAX_SUMMARY_BYTES: usize = 4 * 1024 * 1024;

pub(super) fn lock_path(summary: &Path) -> PathBuf {
    let mut name = summary.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}
pub(super) fn lock(summary: &Path) -> anyhow::Result<File> {
    let path = lock_path(summary);
    match fs::symlink_metadata(&path) {
        Ok(metadata) => ensure!(
            metadata.file_type().is_file(),
            "floor lock must be a regular file"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    fs::create_dir_all(path.parent().context("floor lock has no parent")?)?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .with_context(|| format!("cannot open floor export lock {}", path.display()))?;
    file.try_lock().with_context(|| {
        format!(
            "floor export already active or lock unavailable: {}",
            path.display()
        )
    })?;
    // The inode must remain stable across invocations. Dropping the file unlocks it.
    Ok(file)
}

pub(super) fn serialize_summary(summary: &Value) -> anyhow::Result<Vec<u8>> {
    let mut payload = BoundedBytes::with_error(
        MAX_SUMMARY_BYTES,
        "completed FLOOR summary exceeds byte bound",
    );
    serde_json::to_writer_pretty(&mut payload, summary)?;
    Ok(payload.into_inner())
}

pub(super) fn summary_exists(path: &Path) -> anyhow::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => bail!(
            "cannot inspect FLOOR ready summary {}: {error}",
            path.display()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_summary_is_bounded() {
        let large = json!({"value": "x".repeat(MAX_SUMMARY_BYTES)});
        assert!(serialize_summary(&large).is_err());
    }

    #[test]
    fn stable_lock_excludes_a_second_writer() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let summary = root.path().join("ready.json");
        let first = lock(&summary)?;
        assert!(lock(&summary).is_err());
        drop(first);
        lock(&summary)?;
        assert!(lock_path(&summary).exists());
        Ok(())
    }
}
