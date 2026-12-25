//! Writes the deterministic Identity v1 `OpenAPI` document.

use std::path::PathBuf;

use clap::Parser as _;

/// `export-identity-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-identity-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string_pretty(&identity_api::openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
