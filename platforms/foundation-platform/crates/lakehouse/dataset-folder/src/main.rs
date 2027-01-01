//! Writes what the dataset folders make: `cargo run -p dataset-folder`, from anywhere in the workspace.

use std::{env, fs, path::PathBuf, process::Command};

use anyhow::{ensure, Context};
use dataset_folder::{document, folders, rust};

const DOCUMENT: &str = "config/dataset-folders.v1.json";
const TABLES: &str = "crates/lakehouse/lakehouse-domain/src/dataset_folders.rs";

fn main() -> anyhow::Result<()> {
    // Of this run, as `cargo run` says it: worktrees share a target directory, so the program may have been built
    // from another's sources.
    let of_crate = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").context("run it by cargo run")?);
    let platform = of_crate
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
