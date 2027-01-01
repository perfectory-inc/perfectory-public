//! Writes the two documents that go outside, made of those the services wrote.

use std::path::PathBuf;

use anyhow::Context as _;
use clap::Parser as _;
use service_shell::publish::{joined, services_in, Reader};

/// `join-openapi <folder>`.
#[derive(clap::Parser)]
#[command(name = "join-openapi")]
struct Cli {
    /// The folder of the services' documents.
    folder: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { folder } = Cli::parse();
    let services = services_in(&folder)?;
    for reader in Reader::ALL {
        let mut document = serde_json::to_string(&joined(&services, reader)?)?;
        document.push('\n');
        let output = folder.join(reader.file());
        std::fs::create_dir_all(output.parent().context("no folder to write in")?)?;
        std::fs::write(output, document)?;
    }
    Ok(())
}
