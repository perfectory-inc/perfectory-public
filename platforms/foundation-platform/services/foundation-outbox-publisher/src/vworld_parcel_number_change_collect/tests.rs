//! The 30527 collector over a fake provider: synthetic listings only (no real file of the provider).

use std::sync::Mutex;

use async_trait::async_trait;
use serde_json::{json, Value};

use super::{cycle, endpoint_catalog, inventory_summary_csv, listed_files, CONTRACT_JSON};
use crate::vworld_parcel_edition_collect::{Ingested, Provider};

fn contract() -> anyhow::Result<Value> {
    Ok(serde_json::from_str(CONTRACT_JSON)?)
}

fn catalog(contract: &Value) -> Value {
    json!({"endpoints": [
        {"endpoint_slug": "vworld-dataset-other", "provider_dataset_selector": {"svc_cde": "MK", "ds_id": "99999"}},
        {"endpoint_slug": contract["endpoint_slug"], "provider_dataset_selector": contract["provider_dataset_selector"]},
    ]})
}

fn item(name: &str, file_no: &str) -> Value {
    json!({"svc_cde": "MK", "ds_id": "30527", "download_ds_id": "30527", "file_no": file_no,
           "provider_file_name": name, "updated_at": "2099-01-01", "size_kib": "1"})
}

fn listing(names: &[&str]) -> Value {
    let files = names
        .iter()
        .enumerate()
        .map(|(index, name)| item(name, &(index + 1).to_string()))
        .collect::<Vec<_>>();
    json!({"jobs": [{"files": files}]})
}

/// The ingest's evidence: one status per listed file.
fn evidence(statuses: &[&str]) -> Value {
    json!({"files": statuses.iter().map(|status| json!({"status": status})).collect::<Vec<_>>()})
}

struct FakeProvider {
    listing: Value,
    ingested: Option<Value>,
    asked: Mutex<Vec<&'static str>>,
}

#[async_trait]
impl Provider for FakeProvider {
    async fn inventory(&self, catalog: &Value, summary_csv: &str) -> anyhow::Result<Value> {
        anyhow::ensure!(catalog["endpoints"].as_array().map(Vec::len) == Some(1));
        anyhow::ensure!(summary_csv.contains(",MK,30527,"));
        self.asked
            .lock()
            .map_err(|_| anyhow::anyhow!("poisoned"))?
            .push("inventory");
        Ok(self.listing.clone())
    }

    async fn ingest(&self, _inventory: &Value) -> anyhow::Result<Ingested> {
        self.asked
            .lock()
            .map_err(|_| anyhow::anyhow!("poisoned"))?
            .push("ingest");
        Ok(self
            .ingested
            .clone()
            .map_or(Ingested::AccountRefused, Ingested::Evidence))
    }
}

fn provider(names: &[&str], ingested: Option<Value>) -> FakeProvider {
    FakeProvider {
        listing: listing(names),
        ingested,
        asked: Mutex::new(Vec::new()),
    }
}

const FILES: [&str; 2] = [
    "ABPD_UNQ_NO_CHG_HIST_SYNTHETIC.zip",
    "ABPD_UNQ_NO_CHG_HIST.xlsx",
];

#[test]
fn the_catalog_is_cut_to_the_dataset_and_a_missing_one_is_refused() -> anyhow::Result<()> {
    let contract = contract()?;
    let cut = endpoint_catalog(&catalog(&contract), &contract)?;
    assert_eq!(cut["endpoints"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        cut["endpoints"][0]["endpoint_slug"],
        contract["endpoint_slug"]
    );
    assert!(endpoint_catalog(&json!({"endpoints": []}), &contract).is_err());
    Ok(())
}

#[test]
fn the_summary_is_the_contract_s_expected_listing() -> anyhow::Result<()> {
    let contract = contract()?;
    let files = contract["expected_listing"]["file_count"]
        .as_u64()
        .unwrap_or_default();
    let csv = inventory_summary_csv(&contract)?;
    assert!(
        csv.starts_with("module,svc_cde,ds_id,file_pages,file_count,large_file_count,listed_gib\n")
    );
    assert!(csv.contains(&format!(",MK,30527,{},{files},0,", files.div_ceil(10))));
    Ok(())
}

#[test]
fn a_listed_file_the_contract_has_not_read_refuses_the_run() -> anyhow::Result<()> {
    let contract = contract()?;
    assert_eq!(listed_files(&listing(&FILES), &contract)?, 2);
    assert!(listed_files(&listing(&["ABPD_SYNTHETIC_NEW.zip"]), &contract).is_err());
    Ok(())
}

#[tokio::test]
async fn a_landed_file_is_changed_and_a_held_listing_is_unchanged() -> anyhow::Result<()> {
    let contract = contract()?;
    let catalog = catalog(&contract);
    let landed = provider(&FILES, Some(evidence(&["succeeded", "skipped_existing"])));
    let (word, summary) = cycle(&contract, &catalog, &landed, true).await?;
    assert_eq!(
        (word, &summary["landed"], &summary["held"]),
        ("changed", &json!(1), &json!(1))
    );
    let held = provider(
        &FILES,
        Some(evidence(&["skipped_existing", "skipped_existing"])),
    );
    assert_eq!(
        cycle(&contract, &catalog, &held, true).await?.0,
        "unchanged"
    );
    Ok(())
}

#[tokio::test]
async fn a_failed_file_fails_the_run_and_a_refused_account_waits() -> anyhow::Result<()> {
    let contract = contract()?;
    let catalog = catalog(&contract);
    let failed = provider(&FILES, Some(evidence(&["succeeded", "failed"])));
    assert!(cycle(&contract, &catalog, &failed, true).await.is_err());
    let refused = provider(&FILES, None);
    assert_eq!(
        cycle(&contract, &catalog, &refused, true).await?.0,
        "waiting provider account action required"
    );
    Ok(())
}

#[tokio::test]
async fn a_dry_run_lists_and_collects_nothing() -> anyhow::Result<()> {
    let contract = contract()?;
    let dry = provider(&FILES, Some(evidence(&["succeeded", "succeeded"])));
    let (word, summary) = cycle(&contract, &catalog(&contract), &dry, false).await?;
    assert_eq!((word, &summary["listed"]), ("unchanged", &json!(2)));
    assert_eq!(
        *dry.asked.lock().map_err(|_| anyhow::anyhow!("poisoned"))?,
        vec!["inventory"]
    );
    Ok(())
}
