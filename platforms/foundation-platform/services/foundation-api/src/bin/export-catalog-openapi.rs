//! Writes the deterministic Catalog v1 `OpenAPI` document.

use std::path::PathBuf;

use clap::Parser as _;

/// `export-catalog-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-catalog-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_api::catalog_openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
