//! Writes the member API's `OpenAPI` document (root ADR-0655 decision 7, ADR-0664 §2).

use std::path::PathBuf;

use clap::Parser as _;

/// `export-member-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-member-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&foundation_member_api::openapi_document()?)?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}
