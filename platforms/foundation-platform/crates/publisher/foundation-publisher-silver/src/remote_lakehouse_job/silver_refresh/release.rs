//! The newest complete release of a lane, read from the Bronze ledger (root ADR-0169 §2).
//!
//! A hub.go.kr release is one provider month exported on one day; what that means for a file
//! name, a ledger month and `valid_from` is defined once, in `hub_provider_release`. FLOOR picks
//! its pair the same way (`latest_complete_bronze_month_candidates`, root ADR-0128).
use std::collections::{BTreeMap, BTreeSet};

use crate::hub_provider_release::{ProviderMonth, ProviderRelease};
use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};

/// A read bound: the hub sources hold a few dozen monthly objects each.
const MAX_LEDGER_ROWS: i64 = 10_000;

/// One committed Bronze object of one of the lane's sources, as the ledger records it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct LedgerObject {
    pub slug: String,
    pub object_key: String,
    pub snapshot_date: NaiveDate,
    pub provider_updated_at: Option<NaiveDate>,
    pub size_bytes: u64,
    pub checksum_sha256: String,
}

impl LedgerObject {
    /// The provider file name: the last segment of the Bronze key.
    pub(in crate::remote_lakehouse_job) fn file_name(&self) -> &str {
        self.object_key
            .rsplit('/')
            .next()
            .unwrap_or(self.object_key.as_str())
    }
}

/// The release a run loads: one object per role, all of one provider month.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(in crate::remote_lakehouse_job) struct Release {
    /// The provider month the ledger files the objects under.
    pub month: ProviderMonth,
    /// Role name to the object that role loads.
    pub objects: BTreeMap<String, LedgerObject>,
    /// Newer months that lacked a role, for the log; they are not loaded.
    pub skipped_incomplete: Vec<NaiveDate>,
}

impl Release {
    /// `YYYYMM`, the hub tables' `vintage`.
    pub(in crate::remote_lakehouse_job) fn vintage(&self) -> String {
        self.month.vintage()
    }

    /// The rows' validity: the first of the provider month, as FLOOR states it.
    pub(in crate::remote_lakehouse_job) fn valid_from_utc(&self) -> String {
        self.month.valid_from_rfc3339()
    }

    /// The load identity of a one-run lane: the lane, the month, and a digest of exactly the
    /// committed bytes it reads, so a re-collected file is a new release and a re-run is not.
    pub(in crate::remote_lakehouse_job) fn run_identity(&self, lane: &str) -> String {
        let mut digest = Sha256::new();
        for (role, object) in &self.objects {
            digest.update(format!(
                "{role}\n{}\n{}\n{}\n",
                object.object_key, object.size_bytes, object.checksum_sha256
            ));
        }
        let hex = format!("{:x}", digest.finalize());
        format!(
            "{}{}-{}",
            run_identity_prefix(lane),
            self.month.vintage(),
            &hex[..16]
        )
    }

    pub(in crate::remote_lakehouse_job) fn object(
        &self,
        role: &str,
    ) -> anyhow::Result<&LedgerObject> {
        self.objects
            .get(role)
            .with_context(|| format!("the release has no {role} object"))
    }

    /// The one object of a release of a one-source lane, whatever the contract names its role:
    /// the part lanes' manifest is keyed by it (`unit_area` and `source` both, root ADR-0391).
    /// Whether the table records the parts a load of this release wrote before the handoff moved to
    /// the task's disk ([`legacy_part_stem`]): a part lane's release then was its one ZIP's parts,
    /// committed together since root ADR-0599.
    pub(in crate::remote_lakehouse_job) fn loaded_as_parts(
        &self,
        ingested: &BTreeSet<String>,
    ) -> bool {
        let stems: BTreeSet<&str> = self
            .objects
            .values()
            .filter_map(|object| object.file_name().strip_suffix(".zip"))
            .collect();
        ingested
            .iter()
            .filter_map(|record| legacy_part_stem(record))
            .any(|stem| stems.contains(stem))
    }

    pub(in crate::remote_lakehouse_job) fn sole_object(&self) -> anyhow::Result<&LedgerObject> {
        match self.objects.values().collect::<Vec<_>>().as_slice() {
            [only] => Ok(only),
            objects => bail!("a part lane reads one source, not {}", objects.len()),
        }
    }
}

/// What every run identity of `lane` starts with; the month follows it.
pub(in crate::remote_lakehouse_job) fn run_identity_prefix(lane: &str) -> String {
    format!("silver-refresh-{lane}-")
}

/// The ZIP file stem of a part key a HUB or unit-area load recorded while the exports wrote their
/// handoff to R2 (`work/<source>/<stem>/run=<attempt>/part-NNNN.jsonl.gz`, until W121g): the tables
/// loaded then record those keys, so a release of theirs is still found.
pub(in crate::remote_lakehouse_job) fn legacy_part_stem(record: &str) -> Option<&str> {
    match record.split('/').collect::<Vec<_>>().as_slice() {
        ["work", source, stem, attempt, part]
            if !source.is_empty()
                && !stem.is_empty()
                && attempt.starts_with("run=")
                && part.starts_with("part-") =>
        {
            Some(stem)
        }
        _ => None,
    }
}

/// The provider month of a part key [`legacy_part_stem`] reads, from its ZIP's `OPN` date.
pub(in crate::remote_lakehouse_job) fn legacy_part_month(record: &str) -> Option<String> {
    let stem = legacy_part_stem(record)?;
    crate::hub_provider_release::ProviderMonth::of_file(&format!("{stem}.zip"))
        .ok()
        .map(|month| month.vintage())
}

/// The provider month a recorded identity names, when it is one this refresh wrote for `lane`.
pub(in crate::remote_lakehouse_job) fn run_identity_month(
    lane: &str,
    identity: &str,
) -> Option<String> {
    let rest = identity.strip_prefix(&run_identity_prefix(lane))?;
    let (month, digest) = rest.split_once('-')?;
    (month.len() == 6
        && month.bytes().all(|b| b.is_ascii_digit())
        && digest.len() == 16
        && digest.bytes().all(|b| b.is_ascii_hexdigit()))
    .then(|| month.to_owned())
}

/// One object per role of `month`, or `None` when some role has none there: a role with two keeps the one the
/// provider updated later (`newest`).
fn month_objects(
    roles: &BTreeMap<String, String>,
    ledger: &[LedgerObject],
    month: NaiveDate,
) -> anyhow::Result<Option<BTreeMap<String, LedgerObject>>> {
    let mut objects = BTreeMap::new();
    for (role, slug) in roles {
        let candidates: Vec<&LedgerObject> = ledger
            .iter()
            .filter(|object| object.slug == *slug && object.snapshot_date == month)
            .collect();
        match newest(&candidates)? {
            Some(object) => {
                objects.insert(role.clone(), object.clone());
            }
            None => return Ok(None),
        }
    }
    Ok(Some(objects))
}

/// Picks the newest complete release.
///
/// Months are tried newest first. A month in which some role has no object is skipped (named in
/// `skipped_incomplete`). In the first complete month, a role with two objects keeps the one the
/// provider updated later; two with the same or no update date are refused, never decided by
/// collection time or key order. Every chosen object must be a hub monthly ZIP of that month, and
/// all of a release's files must come from one provider export day. The lane takes them all
/// ([`select_all`]); this, the newest of them, is what the selection tests read.
#[cfg(test)]
pub(in crate::remote_lakehouse_job) fn select(
    roles: &BTreeMap<String, String>,
    ledger: &[LedgerObject],
) -> anyhow::Result<Release> {
    select_all(roles, ledger)?
        .pop()
        .context("the ledger holds no complete release")
}

/// Every complete release, oldest first: what a lane loads, each newer than the newest its table holds, one commit
/// each, so a rebuilt table replays the history the ledger holds and a held one takes the month after (root ADR-0169
/// §2, coordinator 2026-12-04: the owner's rule is append-only for all data). Each is chosen and checked as [`select`]
/// says; the incomplete months newer than the last complete one are named in its `skipped_incomplete`.
///
/// # Errors
/// No month is complete, or a complete month's objects are ambiguous or not one release.
pub(in crate::remote_lakehouse_job) fn select_all(
    roles: &BTreeMap<String, String>,
    ledger: &[LedgerObject],
) -> anyhow::Result<Vec<Release>> {
    ensure!(!roles.is_empty(), "a lane reads at least one source");
    let months: BTreeSet<NaiveDate> = ledger
        .iter()
        .filter(|object| roles.values().any(|slug| *slug == object.slug))
        .map(|object| object.snapshot_date)
        .collect();
    let mut releases = Vec::new();
    let mut incomplete = Vec::new();
    for month in months {
        let Some(objects) = month_objects(roles, ledger, month)? else {
            incomplete.push(month);
            continue;
        };
        let release = Release {
            month: ProviderMonth::from_first_day(month)
                .context("the ledger's hub month is not a provider month")?,
            objects,
            skipped_incomplete: Vec::new(),
        };
        validate(roles, &release)?;
        releases.push(release);
        incomplete.clear();
    }
    let Some(last) = releases.last_mut() else {
        bail!(
            "the ledger holds no complete release of {} (incomplete months: {})",
            roles.values().cloned().collect::<Vec<_>>().join(", "),
            incomplete
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        );
    };
    // Newest first, as `select` named them.
    incomplete.reverse();
    last.skipped_incomplete = incomplete;
    Ok(releases)
}

/// Of several objects that would fill one place in a release, the one the provider updated
/// later; the same or no update date is refused (the land lanes use the same rule, `land.rs`).
/// Every object of a one-role lane as its own release, oldest ledger month first, then by key:
/// the order they were published, so a later publication of a usage month loads after the earlier
/// one and its edition is not older (root ADR-0396). A run loads the first not yet in the table.
pub(in crate::remote_lakehouse_job) fn select_each(
    roles: &BTreeMap<String, String>,
    ledger: &[LedgerObject],
) -> anyhow::Result<Vec<Release>> {
    let [(role, slug)]: [(&String, &String); 1] = roles
        .iter()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| anyhow::anyhow!("a lane whose objects are releases reads one source"))?;
    let mut objects: Vec<&LedgerObject> = ledger
        .iter()
        .filter(|object| object.slug == *slug)
        .collect();
    objects.sort_by(|a, b| (a.snapshot_date, &a.object_key).cmp(&(b.snapshot_date, &b.object_key)));
    ensure!(!objects.is_empty(), "the ledger holds no object of {slug}");
    objects
        .into_iter()
        .map(|object| {
            let release = Release {
                month: ProviderMonth::from_first_day(object.snapshot_date)
                    .context("the ledger's hub month is not a provider month")?,
                objects: BTreeMap::from([(role.clone(), object.clone())]),
                skipped_incomplete: Vec::new(),
            };
            validate(roles, &release)?;
            Ok(release)
        })
        .collect()
}

pub(in crate::remote_lakehouse_job) fn newest<'a>(
    candidates: &[&'a LedgerObject],
) -> anyhow::Result<Option<&'a LedgerObject>> {
    let Some(latest) = candidates
        .iter()
        .map(|object| object.provider_updated_at)
        .max()
    else {
        return Ok(None);
    };
    let winners: Vec<&&LedgerObject> = candidates
        .iter()
        .filter(|object| object.provider_updated_at == latest)
        .collect();
    match winners.as_slice() {
        [only] => Ok(Some(**only)),
        _ => bail!(
            "{} objects of {} for {} share the latest provider update date {:?}; refusing to choose: {}",
            winners.len(),
            winners[0].slug,
            winners[0].snapshot_date,
            latest,
            winners
                .iter()
                .map(|object| object.object_key.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn validate(roles: &BTreeMap<String, String>, release: &Release) -> anyhow::Result<()> {
    let mut files = Vec::new();
    for (role, object) in &release.objects {
        let slug = roles
            .get(role)
            .with_context(|| format!("the release names a role {role} the lane does not read"))?;
        let file = object
            .object_key
            .strip_prefix(&format!("bronze/source={slug}/"))
            .filter(|name| !name.contains('/'))
            .with_context(|| format!("{} is not a {slug} Bronze object", object.object_key))?;
        ensure!(
            object.size_bytes > 0
                && object.checksum_sha256.len() == 64
                && object
                    .checksum_sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "{file} has no byte evidence in the ledger"
        );
        files.push(file);
    }
    // The files must be of the ledger's month and exported on one day.
    ProviderRelease::of_files_in(release.month, files)?;
    Ok(())
}

/// Reads every committed object of the lane's sources (bounded), newest month first.
pub(in crate::remote_lakehouse_job) async fn read_ledger(
    pool: &PgPool,
    roles: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<LedgerObject>> {
    let slugs: Vec<String> = roles.values().cloned().collect();
    let rows = sqlx::query(
        "SELECT s.slug, b.object_key, b.snapshot_date, b.provider_updated_at, b.size_bytes,
                b.checksum_sha256
         FROM catalog.bronze_object b
         JOIN catalog.source_catalog s ON s.id = b.source_catalog_id
         WHERE s.slug = ANY($1)
         ORDER BY b.snapshot_date DESC, b.object_key
         LIMIT $2",
    )
    .bind(&slugs)
    .bind(MAX_LEDGER_ROWS + 1)
    .fetch_all(pool)
    .await
    .context("cannot read the Bronze ledger")?;
    ensure!(
        i64::try_from(rows.len())? <= MAX_LEDGER_ROWS,
        "the lane's sources hold more than {MAX_LEDGER_ROWS} ledger rows"
    );
    rows.iter()
        .map(|row| {
            Ok(LedgerObject {
                slug: row.try_get("slug")?,
                object_key: row.try_get("object_key")?,
                snapshot_date: row.try_get("snapshot_date")?,
                provider_updated_at: row.try_get("provider_updated_at")?,
                size_bytes: u64::try_from(row.try_get::<i64, _>("size_bytes")?)?,
                checksum_sha256: row.try_get("checksum_sha256")?,
            })
        })
        .collect()
}
