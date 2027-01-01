//! Writes what the dataset folders make: `cargo run -p dataset-folder`, from anywhere in the workspace.

use std::{fs, path::Path, process::Command};

use anyhow::{ensure, Context};
use dataset_folder::{document, folders, rust};

const DOCUMENT: &str = "config/dataset-folders.v1.json";
const TABLES: &str = "crates/lakehouse/lakehouse-domain/src/dataset_folders.rs";

fn main() -> anyhow::Result<()> {
    let platform = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .context("the crate lies under crates/lakehouse")?;
    let folders = folders(platform)?;
    let document = serde_json::to_string_pretty(&document(&folders)?)?;
    fs::write(platform.join(DOCUMENT), format!("{document}\n")).context(DOCUMENT)?;
    let tables = platform.join(TABLES);
    fs::write(&tables, rust(&folders)?).context(TABLES)?;
    // As every Rust file here: what formats them all would otherwise write it again.
    let formatted = Command::new("rustfmt")
        .args(["--edition", "2021"])
        .arg(&tables)
        .status()
        .context("rustfmt")?;
    ensure!(formatted.success(), "rustfmt refused {TABLES}");
    Ok(())
}
