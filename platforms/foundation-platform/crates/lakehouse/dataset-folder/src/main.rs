//! Writes what the dataset folders make: `cargo run -p dataset-folder`, from anywhere in the workspace.

use std::{fs, path::Path};

use anyhow::Context;
use dataset_folder::{document, folders, rust};

fn main() -> anyhow::Result<()> {
    let platform = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .context("the crate lies under crates/lakehouse")?;
    let folders = folders(platform)?;
    let document = serde_json::to_string_pretty(&document(&folders)?)?;
    for (file, text) in [
        ("config/dataset-folders.v1.json", format!("{document}\n")),
        (
            "crates/lakehouse/lakehouse-domain/src/dataset_folders.rs",
            rust(&folders)?,
        ),
    ] {
        fs::write(platform.join(file), text).context(file)?;
    }
    Ok(())
}
