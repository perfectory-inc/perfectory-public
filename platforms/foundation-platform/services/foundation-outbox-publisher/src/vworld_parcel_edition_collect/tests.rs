//! A run decides as the host's job decides, and accepts by the contract's rule where the host's job
//! stopped for a pull request. Synthetic 시도 99 only; the ZIPs are written here.

use std::{
    collections::BTreeMap,
    io::{Cursor, Write as _},
    sync::Mutex,
};

use anyhow::Context as _;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use foundation_publisher_collection::bronze_object_members::ObjectRanges;
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipWriter};

use super::{cycle, edition_lag, Ingested, Lake, Provider};

const PREFIX: &str = "control/parcel-editions/accepted/";

fn at(text: &str) -> anyhow::Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(text)?.with_timezone(&Utc))
}

fn object(edition: &str, region: &str) -> Value {
    json!({
        "object_key": format!("bronze/source=vworldkr__parcel/held-{edition}-{region}.zip"),
        "bytes": 1000,
        "dataset_name": format!("LSMD_CONT_LDREG_{region}_{edition}"),
        "region_code": region,
        "granularity": if region.len() == 2 { "sido" } else { "sigungu" },
    })
}

fn districts() -> Vec<String> {
    (1..=20).map(|number| format!("99{number:03}")).collect()
}

fn entry(edition: &str) -> Value {
    let mut objects = vec![object(edition, "99")];
    objects.extend(districts().iter().map(|region| object(edition, region)));
    json!({
        "provider_base_month": format!("{}-{}", &edition[..4], &edition[4..]),
        "extracted_on": {"earliest": "2099-01-05", "latest": "2099-01-07"},
        "handoff_prefix": format!("work/synthetic/edition={edition}"),
        "granularity_counts": {"sido": 1, "sigungu": 20},
        "objects": objects,
    })
}

fn contract() -> Value {
    json!({
        "schema_version": 2, "load_granularity": "sigungu", "snapshot_id_prefix": "vworldkr__parcel-",
        "handoff_suffix": ".jsonl.gz", "served_edition": "209901",
        "new_edition_bounds": {"max_sido_set_difference": 3, "max_sigungu_count_change_share": 0.05},
        "accepted_editions": {"prefix": PREFIX},
        "readiness": {"max_served_lag_days": 14},
        "editions": {"209901": entry("209901"), "209902": entry("209902")},
    })
}

/// Root ADR-0490 §7: the newest edition's wait counts from the day the provider finished it, and none while it is
/// served.
#[test]
fn the_newest_edition_waits_from_its_extraction_while_another_is_served() -> anyhow::Result<()> {
    let behind = edition_lag(&contract(), at("2099-03-06T04:40:00Z")?)?;
    assert_eq!(
        (behind.served.as_str(), behind.newest.as_str()),
        ("209901", "209902")
    );
    assert_eq!((behind.unserved_days, behind.max_unserved_days), (58, 14));
    let mut served = contract();
    served["served_edition"] = json!("209902");
    assert_eq!(
        edition_lag(&served, at("2099-03-06T04:40:00Z")?)?.unserved_days,
        0
    );
    let mut unbounded = contract();
    unbounded["readiness"] = json!({});
    assert!(edition_lag(&unbounded, at("2099-03-06T04:40:00Z")?).is_err());
    Ok(())
}

fn catalog() -> Value {
    json!({"endpoints": [{"endpoint_slug": "vworld-dataset-parcel",
                          "provider_dataset_selector": {"svc_cde": "MK", "ds_id": "30563"}}]})
}

/// The provider's listing: one direct file per region of `edition`, updated on `updated`.
fn listing(edition: &str, updated: &str) -> Value {
    let month = format!("{}-{}", &edition[..4], &edition[4..]);
    let files = std::iter::once("99".to_owned())
        .chain(districts())
        .map(|region| {
            json!({"provider_file_name": format!("{region}.zip"), "base_ym": month, "updated_at": updated,
                   "download_kind": "single_resource_file", "region": region})
        })
        .collect::<Vec<_>>();
    json!({"jobs": [{"endpoint_slug": "vworld-dataset-parcel", "files": files}]})
}

fn zip_of(members: &[String]) -> anyhow::Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2099, 3, 4, 7, 8, 10)
        .map_err(|_| anyhow::anyhow!("a DOS time"))?;
    for member in members {
        writer.start_file(
            member.as_str(),
            SimpleFileOptions::default().last_modified_time(time),
        )?;
        writer.write_all(b"synthetic")?;
    }
    Ok(writer.finish()?.into_inner())
}

/// The provider: its listing, and an ingest that lands one ZIP per listed file (or refuses).
struct FakeProvider {
    listing: Value,
    refuse: bool,
    lake: std::sync::Arc<FakeLake>,
    ingests: Mutex<u32>,
}

#[async_trait]
impl Provider for FakeProvider {
    async fn inventory(&self, catalog: &Value, summary_csv: &str) -> anyhow::Result<Value> {
        assert_eq!(catalog["endpoints"].as_array().map(Vec::len), Some(1));
        assert!(summary_csv.starts_with("module,svc_cde,ds_id,"));
        Ok(self.listing.clone())
    }

    async fn ingest(&self, inventory: &Value) -> anyhow::Result<Ingested> {
        *self.ingests.lock().map_err(|_| anyhow::anyhow!("lock"))? += 1;
        if self.refuse {
            return Ok(Ingested::AccountRefused);
        }
        let mut items = Vec::new();
        for file in inventory["jobs"][0]["files"].as_array().context("files")? {
            let region = file["region"].as_str().context("region")?;
            let edition = file["base_ym"].as_str().context("month")?.replace('-', "");
            let key = format!("bronze/source=vworldkr__parcel/new-{edition}-{region}.zip");
            let members = [
                format!("LSMD_CONT_LDREG_{region}_{edition}.shp"),
                format!("LSMD_CONT_LDREG_{region}_{edition}.dbf"),
            ];
            let bytes = zip_of(&members)?;
            let size = bytes.len();
            self.lake
                .objects
                .lock()
                .map_err(|_| anyhow::anyhow!("lock"))?
                .insert(key.clone(), bytes);
            // A file Bronze held already carries no size; the run asks the lakehouse.
            let size = (region != "99").then_some(size);
            items.push(
                json!({"status": if size.is_some() { "succeeded" } else { "skipped_existing" },
                              "object_key": key, "size_bytes": size}),
            );
        }
        Ok(Ingested::Evidence(json!({"files": items})))
    }
}

#[derive(Default)]
struct FakeLake {
    objects: Mutex<BTreeMap<String, Vec<u8>>>,
    accepted: Mutex<BTreeMap<String, Value>>,
}

#[async_trait]
impl ObjectRanges for FakeLake {
    async fn read(&self, key: &str, start: u64, end: u64) -> anyhow::Result<Vec<u8>> {
        let objects = self.objects.lock().map_err(|_| anyhow::anyhow!("lock"))?;
        let bytes = objects.get(key).with_context(|| format!("no {key}"))?;
        Ok(bytes[usize::try_from(start)?..usize::try_from(end)?].to_vec())
    }
}

#[async_trait]
impl Lake for FakeLake {
    async fn accepted(&self, prefix: &str) -> anyhow::Result<Vec<Value>> {
        assert_eq!(prefix, PREFIX);
        Ok(self
            .accepted
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?
            .values()
            .cloned()
            .collect())
    }

    async fn size(&self, key: &str) -> anyhow::Result<u64> {
        let objects = self.objects.lock().map_err(|_| anyhow::anyhow!("lock"))?;
        Ok(u64::try_from(
            objects.get(key).with_context(|| format!("no {key}"))?.len(),
        )?)
    }

    async fn accept(&self, key: &str, body: &Value) -> anyhow::Result<bool> {
        let mut accepted = self.accepted.lock().map_err(|_| anyhow::anyhow!("lock"))?;
        if accepted.contains_key(key) {
            return Ok(false);
        }
        accepted.insert(key.to_owned(), body.clone());
        Ok(true)
    }

    fn ranges(&self) -> &dyn ObjectRanges {
        self
    }
}

fn provider(lake: &std::sync::Arc<FakeLake>, listing: Value, refuse: bool) -> FakeProvider {
    FakeProvider {
        listing,
        refuse,
        lake: std::sync::Arc::clone(lake),
        ingests: Mutex::new(0),
    }
}

#[tokio::test]
async fn a_held_edition_asks_for_nothing_more() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let held = provider(&lake, listing("209902", "2099-01-07"), false);
    let outcome = cycle(
        &contract(),
        &catalog(),
        &held,
        lake.as_ref(),
        true,
        at("2099-03-06T04:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "unchanged");
    // Every outcome carries what the served_edition_current check judges (orchestration/foundation_dagster/findings.py).
    assert_eq!(
        outcome.summary["findings"]["edition_lag"],
        json!({"served": "209901", "newest": "209902", "unserved_days": 58, "max_unserved_days": 14})
    );
    assert_eq!(
        *held.ingests.lock().map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );
    // A file of the contract's edition re-uploaded since is named, not collected: a reviewed change
    // or a promotion moves that entry.
    let reuploaded = provider(&lake, listing("209902", "2099-01-20"), false);
    let outcome = cycle(
        &contract(),
        &catalog(),
        &reuploaded,
        lake.as_ref(),
        true,
        at("2099-03-06T04:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "unchanged");
    assert!(outcome
        .summary_line()
        .contains("\"reuploads\":[\"99.zip 2099-01-20\""));
    assert_eq!(
        *reuploaded
            .ingests
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn a_new_edition_is_collected_measured_and_accepted_by_the_rule() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let new = provider(&lake, listing("209903", "2099-03-04"), false);
    let now = at("2099-03-06T05:40:00Z")?;
    let outcome = cycle(&contract(), &catalog(), &new, lake.as_ref(), true, now).await?;
    assert_eq!(outcome.word(), "changed");
    let accepted = lake
        .accepted
        .lock()
        .map_err(|_| anyhow::anyhow!("lock"))?
        .clone();
    let (key, body) = accepted.iter().next().context("one acceptance")?;
    assert!(key.starts_with("control/parcel-editions/accepted/209903/"));
    assert_eq!(body["edition"], "209903");
    assert_eq!(body["accepted_at_utc"], "2099-03-06T05:40:00Z");
    assert_eq!(
        body["entry"]["granularity_counts"],
        json!({"sido": 1, "sigungu": 20})
    );
    assert_eq!(
        body["entry"]["extracted_on"],
        json!({"earliest": "2099-03-04", "latest": "2099-03-04"})
    );
    assert_eq!(body["entry"]["measured_at_utc"], "2099-03-06");

    // The next run reads the acceptance: the edition is held, nothing is collected again.
    let again = provider(&lake, listing("209903", "2099-03-04"), false);
    let outcome = cycle(&contract(), &catalog(), &again, lake.as_ref(), true, now).await?;
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(
        *again.ingests.lock().map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );

    // The provider re-uploads the accepted edition nobody serves: it is collected and accepted again.
    let reuploaded = provider(&lake, listing("209903", "2099-03-09"), false);
    let outcome = cycle(
        &contract(),
        &catalog(),
        &reuploaded,
        lake.as_ref(),
        true,
        at("2099-03-10T05:40:00Z")?,
    )
    .await?;
    assert_eq!(
        *reuploaded
            .ingests
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?,
        1
    );
    // The same objects (this fake lands the same bytes): the acceptance stands as it was.
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(
        lake.accepted
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?
            .len(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn a_partial_listing_is_collected_but_never_accepted() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let mut half = listing("209903", "2099-03-04");
    if let Some(files) = half["jobs"][0]["files"].as_array_mut() {
        files.truncate(11);
    }
    let partial = provider(&lake, half, false);
    let error = cycle(
        &contract(),
        &catalog(),
        &partial,
        lake.as_ref(),
        true,
        at("2099-03-06T05:40:00Z")?,
    )
    .await
    .err()
    .context("a partial collection must fail the run")?;
    assert!(
        format!("{error:#}").contains("a partial collection"),
        "{error:#}"
    );
    assert!(lake
        .accepted
        .lock()
        .map_err(|_| anyhow::anyhow!("lock"))?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn a_refused_account_waits_and_a_dry_run_collects_nothing() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let refused = provider(&lake, listing("209903", "2099-03-04"), true);
    let outcome = cycle(
        &contract(),
        &catalog(),
        &refused,
        lake.as_ref(),
        true,
        at("2099-03-06T05:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "waiting provider account action required");
    let dry = provider(&lake, listing("209903", "2099-03-04"), false);
    let outcome = cycle(
        &contract(),
        &catalog(),
        &dry,
        lake.as_ref(),
        false,
        at("2099-03-06T05:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(*dry.ingests.lock().map_err(|_| anyhow::anyhow!("lock"))?, 0);
    assert!(lake
        .accepted
        .lock()
        .map_err(|_| anyhow::anyhow!("lock"))?
        .is_empty());
    Ok(())
}
