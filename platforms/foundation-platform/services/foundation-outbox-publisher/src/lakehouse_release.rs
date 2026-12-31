//! `lakehouse-release`: a person's word on which edition of a lane's tables readers read.
//!
//! `before` takes the readers of a table's set back to the edition before the one they read, and holds them there: no run
//! of the lane that writes the set moves them until `newest` lets them go on to where its tables stand
//! (`foundation_publisher_core::table_release`).
//!
//! The catalog client is that lane's. stdout: one JSON line, `{"held": {the edition}}` or `table_release::Settled`.

use clap::{Args, ValueEnum};
use foundation_publisher_core::{
    lakehouse_catalog::{catalog_from_env, contract_table},
    table_release,
};
use serde_json::json;

/// What the command is asked.
#[derive(Args, Clone, Debug, Eq, PartialEq)]
pub(crate) struct Asked {
    /// The edition they read from now on.
    #[arg(value_enum)]
    to: Edition,
    /// A table of the set, `<namespace>.<name>`.
    table: String,
    /// The run that asks, which a mark moved to `newest` names.
    #[arg(long)]
    run: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, ValueEnum)]
enum Edition {
    Before,
    Newest,
}

pub(crate) async fn run(asked: Asked) -> anyhow::Result<()> {
    let catalog = catalog_from_env().await?;
    let table = contract_table(&asked.table)?;
    let line = match asked.to {
        Edition::Before => {
            json!({ "held": table_release::take_back(&catalog, table).await?.edition })
        }
        Edition::Newest => {
            serde_json::to_value(table_release::let_go(&catalog, table, &asked.run).await?)?
        }
    };
    println!("{line}");
    Ok(())
}
