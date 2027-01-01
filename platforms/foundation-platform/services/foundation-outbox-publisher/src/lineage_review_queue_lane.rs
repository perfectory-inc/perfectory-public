//! `run-lineage-review-queue`: the stewards' review queue, computed from the lakehouse and held in the
//! steward database alone.
//!
//! The queue lists what the lineage and the placing of the sources left open. It is a lane of its own
//! because its inputs come after the parcels: a source places its rows by the parcel edition the place
//! release chose, that release needs the edition registered, and the registration needs the lineage. A
//! queue built with the lineage makes the lineage wait for those sources, and so each edition for rows
//! that can only be placed once it is there.
//!
//! It is one list a table (`lineage_review_queue_stage::review_list`), each read whole at its table's
//! head and put in the place of that list's items in one transaction (`replace_review_items`). So a
//! table that cannot be read ends the run with its items as they were, and one with nothing open is
//! emptied, as one the queue no longer reads is. A source's items name the snapshot they were read at:
//! a source still at it is not read again, but in a run of new code. The lineage's items name the
//! editions it links, not its table's snapshot, so its list is read every run.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::Context;
use foundation_publisher_core::{
    code_change,
    lakehouse_catalog::{contract_table, CatalogSettings},
    ledger_pool, pipes,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    input_source::{InputPins, Source},
    lineage_review_queue_stage::{inputs, review_list, LINEAGE_SOURCE},
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::{AllowedTables, IcebergRestCatalog};
use serde_json::json;
use stewardship_domain::{handoff::ReviewHandoff, ItemKind};
use stewardship_infrastructure::PgLineageStewardshipStore;

use crate::{
    gold_versions_commit::{current_pins, NOT_LOADED},
    gold_versions_support::{CURRENT_TABLE_UNBUILT, HELD},
};

const PREFIX: &str = "FOUNDATION_PLATFORM_LINEAGE_REVIEW_QUEUE";

/// One run: each list whose table moved, read and put in place.
///
/// # Errors
/// A table cannot be read or its list cannot be put in place: that list and the ones after it stay as
/// they were.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    let whole = code_change::whole(code_change::rebuild()?.as_deref());
    let published_at_utc = chrono::Utc::now();
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let store = PgLineageStewardshipStore::new(
        ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await
            .context("cannot connect to the Foundation database")?,
    );
    let read = store.sources_read().await?;
    let pins = match moved(&catalog, &read, whole).await? {
        Ok(pins) => pins,
        Err(input) => {
            println!("lineage-review-queue waiting for {input}");
            pipes::not_ready(&format!("{input} {NOT_LOADED}"));
            pipes::outcome("waiting", Some(&json!({ "waiting_for": input })));
            return Ok(());
        }
    };
    let currents = match current_pins(&catalog, &pins).await? {
        Ok(currents) => currents,
        Err(why) => {
            println!("lineage-review-queue held: {why}");
            pipes::outcome(HELD, Some(&json!({ CURRENT_TABLE_UNBUILT: why })));
            return Ok(());
        }
    };
    let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
    let snapshots = InputPins(pins.clone().into_iter().chain(currents).collect());
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &snapshots,
    };
    let mut lists = BTreeMap::new();
    for (table, pin) in &pins {
        let (list, counts) =
            review_list(duck.connection(), &source, table, *pin, published_at_utc)?;
        let put = store
            .replace_review_items(&list)
            .await
            .with_context(|| format!("the review items of {table} were not put in place"))?;
        let done = json!({
            "read_at": pin, "previous": put.previous, "loaded": put.loaded, "added": put.added,
            "removed": put.removed, "counts": counts,
        });
        println!("lineage-review-queue {table} {done}");
        lists.insert(table.clone(), done);
    }
    for gone in read.keys().filter(|of| !inputs().contains(&of.as_str())) {
        let nothing = ReviewHandoff::of(
            ItemKind::PlaceReference,
            Some(gone),
            published_at_utc,
            Vec::new(),
        )?;
        let put = store.replace_review_items(&nothing).await?;
        println!(
            "lineage-review-queue {gone} is read no more: {} removed",
            put.removed
        );
    }
    pipes::outcome("changed", Some(&json!({ "lists": lists })));
    Ok(())
}

/// The head of each table whose list is to be read (every one under `whole`; else those not at the
/// snapshot `read` says their list was read at), or the table the run waits for: one that holds no row
/// yet.
async fn moved(
    catalog: &IcebergRestCatalog,
    read: &BTreeMap<String, Option<String>>,
    whole: bool,
) -> anyhow::Result<Result<BTreeMap<String, i64>, &'static str>> {
    let named = AllowedTables::from_env()?;
    let mut pins = BTreeMap::new();
    for input in inputs() {
        // A table whose contract says where its rows stand before its load has a lane is no input of
        // the job.
        if input != LINEAGE_SOURCE && named.check(input).is_err() {
            continue;
        }
        let head = catalog.load_input_pin(contract_table(input)?).await?;
        let Some(head) = head.flatten() else {
            return Ok(Err(input));
        };
        let stands = read.get(input) == Some(&Some(head.to_string()));
        if whole || !stands {
            pins.insert(input.to_owned(), head);
        }
    }
    Ok(Ok(pins))
}
