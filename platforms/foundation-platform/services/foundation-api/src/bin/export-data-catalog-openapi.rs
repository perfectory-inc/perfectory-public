//! Writes the deterministic staff data catalog `OpenAPI` document (root ADR-0117, ADR-0119).

use std::path::PathBuf;

use clap::Parser as _;

/// `export-data-catalog-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-data-catalog-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_api::data_catalog_openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
