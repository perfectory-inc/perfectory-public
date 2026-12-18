//! `collect-vworld-parcel-number-change`: the collector of the AWS lane
//! `parcel_number_change_history`, V-World 토지고유번호 변경이력 (MK/30527; root ADR-0144 §4,
//! ADR-0145; W101e 2026-12-03, for the S switch, root ADR-0635).
//!
//! One run is the collection half of the host's the AWS lane's `collect-vworld-parcel-number-change`, Bronze only:
//!
//! 1. List the dataset (`plan-vworld-dataset-collection` and `inventory-vworld-dataset-files` over
//!    the endpoint catalog cut to 30527 and the contract's expected listing).
//! 2. Refuse a listing that names a file that is neither a 시도 file nor the table definition (the
//!    contract's `files` patterns): the provider added something the contract has not read.
//! 3. Collect every listed file into Bronze (`ingest-vworld-dataset-files`, content-addressed keys,
//!    root ADR-0152). The ingest skips a release the ledger holds: the provider's file number and
//!    update date (root ADR-0168), which is the host's "update date changed" check without a state
//!    file of its own (`state: ledger`). A file the provider re-uploaded lands as a new object.
//!
//! The rows are the AWS load's (`run-data-go-kr-file-data-silver` as the job `parcel_number_change_history`, root ADR-0654, which reads the source's
//! Bronze objects): this command parses none and writes no handoff. A provider that refuses the
//! account ends the ingest with 77 (root ADR-0363); the run then says it waits for the owner.
//! Without `..._LIVE_WRITE=1` a run lists and says what it would collect, and collects nothing.

use std::path::PathBuf;

use anyhow::{bail, ensure, Context};
use regex::Regex;
use serde_json::{json, Value};

use crate::vworld_parcel_edition_collect::{Ingested, Provider, Subcommands};
use foundation_shared_kernel::settings;

const PREFIX: &str = "FOUNDATION_PLATFORM_VWORLD_PARCEL_NUMBER_CHANGE";
/// The line the run's summary starts with.
const SUMMARY: &str = "vworld-parcel-number-change-json";
/// The source contract: the dataset, its expected listing and its file patterns.
const CONTRACT_JSON: &str = include_str!(
    "../../../datasets/gold/lineage-stewardship/vworld-parcel-number-change-history.contract.json"
);

/// `collect-vworld-parcel-number-change`.
///
/// # Errors
/// A provider step fails, the listing names a file the contract has not read, or a file failed
/// to land (the next beat lists again).
pub async fn run() -> anyhow::Result<()> {
    let work = PathBuf::from(settings::required(&format!("{PREFIX}_OUTPUT_DIR"))?);
    std::fs::create_dir_all(&work)
        .with_context(|| format!("failed to create {}", work.display()))?;
    let live_write = matches!(
        settings::one(&format!("{PREFIX}_LIVE_WRITE"))?
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Some("1" | "true" | "yes")
    );
    let contract: Value = serde_json::from_str(CONTRACT_JSON)?;
    // The endpoint catalog of the release (the lane's platform_files), as the edition lane reads it.
    let catalog_path = settings::required(&format!("{PREFIX}_ENDPOINT_CATALOG"))?;
    let catalog: Value = serde_json::from_str(
        &std::fs::read_to_string(&catalog_path)
            .with_context(|| format!("failed to read the endpoint catalog {catalog_path}"))?,
    )
    .with_context(|| format!("{catalog_path} is not JSON"))?;
    let provider = Subcommands::new(work)?;
    let (word, summary) = cycle(&contract, &catalog, &provider, live_write).await?;
    println!("{SUMMARY} {summary}");
    foundation_publisher_core::pipes::outcome(word, Some(&summary));
    Ok(())
}

/// One run over the provider seam: the outcome word and the run's summary.
///
/// # Errors
/// As [`run`].
pub(crate) async fn cycle(
    contract: &Value,
    catalog: &Value,
    provider: &dyn Provider,
    live_write: bool,
) -> anyhow::Result<(&'static str, Value)> {
    let inventory = provider
        .inventory(
            &endpoint_catalog(catalog, contract)?,
            &inventory_summary_csv(contract)?,
        )
        .await?;
    let listed = listed_files(&inventory, contract)?;
    let mut summary = json!({"listed": listed});
    if !live_write {
        summary["status"] = json!("dry run: nothing collected");
        return Ok(("unchanged", summary));
    }
    let evidence = match provider.ingest(&inventory).await? {
        Ingested::Evidence(evidence) => evidence,
        Ingested::AccountRefused => {
            summary["status"] = json!("waiting: the provider refused the account");
            return Ok(("waiting provider account action required", summary));
        }
    };
    let (landed, held, failed) = counts(&evidence);
    summary["landed"] = json!(landed);
    summary["held"] = json!(held);
    summary["failed"] = json!(failed);
    ensure!(
        failed == 0 && landed + held == listed,
        "{failed} of the {listed} files of 30527 failed to land ({landed} landed, {held} held); the next beat lists again"
    );
    Ok((if landed > 0 { "changed" } else { "unchanged" }, summary))
}

/// The endpoint catalog cut to the contract's dataset, so the plan and the inventory list it only.
///
/// # Errors
/// The catalog does not hold the contract's endpoint once, with the contract's selector.
pub(crate) fn endpoint_catalog(catalog: &Value, contract: &Value) -> anyhow::Result<Value> {
    let slug = &contract["endpoint_slug"];
    let entries = catalog["endpoints"]
        .as_array()
        .context("the endpoint catalog has no endpoints")?
        .iter()
        .filter(|entry| &entry["endpoint_slug"] == slug)
        .cloned()
        .collect::<Vec<_>>();
    ensure!(
        entries.len() == 1
            && entries[0]["provider_dataset_selector"] == contract["provider_dataset_selector"],
        "the endpoint catalog must hold {slug} once, with the contract's selector"
    );
    let mut cut = catalog.clone();
    cut["endpoints"] = Value::Array(entries);
    Ok(cut)
}

/// The one-dataset summary `plan-vworld-dataset-collection` reads: the contract's expected listing.
///
/// # Errors
/// The contract names no selector or expected listing.
pub(crate) fn inventory_summary_csv(contract: &Value) -> anyhow::Result<String> {
    let selector = &contract["provider_dataset_selector"];
    let listing = &contract["expected_listing"];
    let (Some(svc), Some(ds), Some(files), Some(gib)) = (
        selector["svc_cde"].as_str(),
        selector["ds_id"].as_str(),
        listing["file_count"].as_u64(),
        listing["listed_gib"].as_f64(),
    ) else {
        bail!("the contract names no provider_dataset_selector or expected_listing");
    };
    let pages = files.div_ceil(10);
    Ok(format!(
        "module,svc_cde,ds_id,file_pages,file_count,large_file_count,listed_gib\nvworld_dataset,{svc},{ds},{pages},{files},0,{gib:.2}\n"
    ))
}

/// How many files of the dataset the listing names.
///
/// # Errors
/// A file of the dataset matches neither the 시도 pattern nor the table definition's.
pub(crate) fn listed_files(inventory: &Value, contract: &Value) -> anyhow::Result<u64> {
    let pattern = |name: &str| -> anyhow::Result<Regex> {
        let text = contract["files"][name]
            .as_str()
            .with_context(|| format!("the contract names no files.{name}"))?;
        Regex::new(text).with_context(|| format!("files.{name} is not a pattern"))
    };
    let (data, reference) = (
        pattern("provider_file_name_pattern")?,
        pattern("reference_file_name_pattern")?,
    );
    let selector = &contract["provider_dataset_selector"];
    let mut listed = 0;
    for job in inventory["jobs"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        for item in job["files"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
        {
            if item["svc_cde"] != selector["svc_cde"] || item["ds_id"] != selector["ds_id"] {
                continue;
            }
            let name = item["provider_file_name"].as_str().unwrap_or_default();
            ensure!(
                data.is_match(name) || reference.is_match(name),
                "the listing names {name:?}, neither a 시도 file nor the table definition"
            );
            listed += 1;
        }
    }
    Ok(listed)
}

/// The ingest's files that landed, that Bronze held and that failed.
fn counts(evidence: &Value) -> (u64, u64, u64) {
    let mut out = (0, 0, 0);
    for item in evidence["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
    {
        match item["status"].as_str() {
            Some("succeeded") => out.0 += 1,
            Some("skipped_existing") => out.1 += 1,
            _ => out.2 += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests;
