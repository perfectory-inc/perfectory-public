//! Writes the data API's `OpenAPI` document (root ADR-0655 decision 7).

use std::path::PathBuf;

use clap::Parser as _;

/// `export-data-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-data-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_data_api::openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
