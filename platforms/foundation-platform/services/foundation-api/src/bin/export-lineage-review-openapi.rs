//! Writes the deterministic steward API `OpenAPI` document (root ADR-0115, ADR-0116).

use std::path::PathBuf;

use clap::Parser as _;

/// `export-lineage-review-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-lineage-review-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_api::lineage_review_openapi_document())?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
