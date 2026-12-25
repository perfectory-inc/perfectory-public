//! A run decides as the host's job decides, and accepts by the contract's rule where the host's job
//! stopped for a pull request. Synthetic 시도 99 only; the ZIPs are written here.

use std::{
    collections::BTreeMap,
    io::{Cursor, Write as _},
    sync::Mutex,
};

use anyhow::Context as _;
use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, Utc};
use collect::{bronze::Object, bronze_object_members::ObjectRanges, mode::releases::Listed};
use serde_json::{json, Value};
use zip::{write::SimpleFileOptions, ZipWriter};

use super::{cycle, Lake, Provider};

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
        "handoff_suffix": ".jsonl.gz",
        "new_edition_bounds": {"max_sido_set_difference": 3, "max_sigungu_count_change_share": 0.05},
        "accepted_editions": {"prefix": PREFIX},
        "editions": {"209901": entry("209901"), "209902": entry("209902")},
    })
}

/// The provider's listing: one direct file per region of `edition`, uploaded on `uploaded`.
fn listing(edition: &str, uploaded: &str) -> Vec<Listed> {
    std::iter::once("99".to_owned())
        .chain(districts())
        .map(|region| Listed {
            id: format!("20991231DS99999-{region}"),
            name: format!("{region}.zip"),
            uploaded: NaiveDate::parse_from_str(uploaded, "%Y-%m-%d").ok(),
            edition: format!("{}-{}", &edition[..4], &edition[4..]),
            bytes: 1000,
            by_agent: false,
            once: false,
        })
        .collect()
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

/// The provider: its listing, and a collection that lands one ZIP per listed file (or refuses).
struct FakeProvider {
    listing: Vec<Listed>,
    refuse: bool,
    lake: std::sync::Arc<FakeLake>,
    collections: Mutex<u32>,
}

#[async_trait]
impl Provider for FakeProvider {
    async fn list(&self) -> anyhow::Result<Vec<Listed>> {
        Ok(self.listing.clone())
    }

    async fn collect(&self, files: &[&Listed]) -> anyhow::Result<Vec<Object>> {
        *self
            .collections
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))? += 1;
        anyhow::ensure!(!self.refuse, "the account is refused");
        let mut objects = Vec::new();
        for file in files {
            let region = file.name.strip_suffix(".zip").context("region")?;
            let edition = file.edition.replace('-', "");
            let key = format!("bronze/source=vworldkr__parcel/new-{edition}-{region}.zip");
            let body = zip_of(&[
                format!("LSMD_CONT_LDREG_{region}_{edition}.shp"),
                format!("LSMD_CONT_LDREG_{region}_{edition}.dbf"),
            ])?;
            let bytes = u64::try_from(body.len())?;
            self.lake
                .objects
                .lock()
                .map_err(|_| anyhow::anyhow!("lock"))?
                .insert(key.clone(), body);
            objects.push(Object { key, bytes });
        }
        Ok(objects)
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

fn provider(lake: &std::sync::Arc<FakeLake>, listing: Vec<Listed>, refuse: bool) -> FakeProvider {
    FakeProvider {
        listing,
        refuse,
        lake: std::sync::Arc::clone(lake),
        collections: Mutex::new(0),
    }
}

#[tokio::test]
async fn a_held_edition_asks_for_nothing_more() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let held = provider(&lake, listing("209902", "2099-01-07"), false);
    let outcome = cycle(
        &contract(),
        &held,
        lake.as_ref(),
        true,
        at("2099-03-06T04:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(
        *held
            .collections
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );
    // A file of the contract's edition re-uploaded since is named, not collected: a reviewed change
    // moves that entry.
    let reuploaded = provider(&lake, listing("209902", "2099-01-20"), false);
    let outcome = cycle(
        &contract(),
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
            .collections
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
    let outcome = cycle(&contract(), &new, lake.as_ref(), true, now).await?;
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
    let outcome = cycle(&contract(), &again, lake.as_ref(), true, now).await?;
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(
        *again
            .collections
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );

    // The provider re-uploads the accepted edition: it is collected and accepted again.
    let reuploaded = provider(&lake, listing("209903", "2099-03-09"), false);
    let outcome = cycle(
        &contract(),
        &reuploaded,
        lake.as_ref(),
        true,
        at("2099-03-10T05:40:00Z")?,
    )
    .await?;
    assert_eq!(
        *reuploaded
            .collections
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
    half.truncate(11);
    // A file only the provider's own agent gives is no part of the edition.
    half.push(Listed {
        id: "20991231DS99999-agent".to_owned(),
        by_agent: true,
        ..half[0].clone()
    });
    let partial = provider(&lake, half, false);
    let error = cycle(
        &contract(),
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
async fn a_refused_account_accepts_nothing_and_a_dry_run_collects_nothing() -> anyhow::Result<()> {
    let lake = std::sync::Arc::new(FakeLake::default());
    let refused = provider(&lake, listing("209903", "2099-03-04"), true);
    let error = cycle(
        &contract(),
        &refused,
        lake.as_ref(),
        true,
        at("2099-03-06T05:40:00Z")?,
    )
    .await
    .err()
    .context("a refused collection proposes nothing")?;
    assert!(format!("{error:#}").contains("the account is refused"));
    let dry = provider(&lake, listing("209903", "2099-03-04"), false);
    let outcome = cycle(
        &contract(),
        &dry,
        lake.as_ref(),
        false,
        at("2099-03-06T05:40:00Z")?,
    )
    .await?;
    assert_eq!(outcome.word(), "unchanged");
    assert_eq!(
        *dry.collections
            .lock()
            .map_err(|_| anyhow::anyhow!("lock"))?,
        0
    );
    assert!(lake
        .accepted
        .lock()
        .map_err(|_| anyhow::anyhow!("lock"))?
        .is_empty());
    Ok(())
}
