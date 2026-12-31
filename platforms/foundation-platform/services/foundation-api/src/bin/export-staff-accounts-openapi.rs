//! Writes the deterministic staff accounts `OpenAPI` document.

use std::path::PathBuf;

use clap::Parser as _;

/// `export-staff-accounts-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-staff-accounts-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_api::staff_accounts_openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
