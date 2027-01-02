//! Writes what the dataset folders make: `verify_change.py generated` runs it at the repository's root.

use std::{fs, path::Path, process::Command};

use anyhow::{ensure, Context};
use dataset_folder::{born_empty, document, folders, rust};

const DOCUMENT: &str = "config/dataset-folders.v1.json";
const TABLES: &str = "crates/lakehouse/lakehouse-domain/src/dataset_folders.rs";

/// Of the repository it is run in, not the one it was built in: worktrees share a target directory.
const PLATFORM: &str = "platforms/foundation-platform";

fn main() -> anyhow::Result<()> {
    let platform = Path::new(PLATFORM);
    let folders = folders(platform)?;
    let document = serde_json::to_string_pretty(&document(&folders)?)?;
    fs::write(platform.join(DOCUMENT), format!("{document}\n")).context(DOCUMENT)?;
    let tables = platform.join(TABLES);
    fs::write(&tables, rust(&folders, &born_empty(platform)?)?).context(TABLES)?;
    // As every Rust file here: what formats them all would otherwise write it again.
    let formatted = Command::new("rustfmt")
        .args(["--edition", "2021"])
        .arg(&tables)
        .status()
        .context("rustfmt")?;
    ensure!(formatted.success(), "rustfmt refused {TABLES}");
    Ok(())
}
