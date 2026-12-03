//! The V-World dataset sweep's plan as its AWS lane makes it (root ADR-0623 2026-12-03 W101e note, W123g,
//! coordinator 2026-12-03): the listed files Bronze does not hold become the lane's Dagster partitions, one per
//! provider release, and a run of partitions collects exactly those releases.
//!
//! A partition is a release, not a file number: the provider reuses a file's number for each new upload
//! ([`holds_listed_release`](super::holds_listed_release)), so the key is `{download_ds_id}-{file_no}-{update}`,
//! the provider's update date as `YYYYMMDD` (`undated` where the listing gives none, as the held check then decides
//! on the number alone). A new upload under a held number is a new partition.
//!
//! The plan also says what Bronze lacks of everything listed, before any limit ([`unfetched_by_source`]): the host's
//! "listed but not in Bronze" measure (root ADR-0514 §3), which the lane's Dagster check holds to its bound. It names
//! each file too, so the check leaves out the ones a run is fetching (W123m): only the lane knows its partitions.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{bail, Context};
use chrono::NaiveDate;
use collection_infrastructure::{
    PgBronzeIngestRepository, PgBronzeIngestUnitOfWork, VWorldDatasetFileInventoryItem,
};
use foundation_publisher_core::ledger_pool;
use serde_json::Value as JsonValue;

use super::{
    deferred_files, partition_held_files, provider_updated_at, read_file_inventory,
    select_inventory_files, SelectedVWorldDatasetFile,
};

/// A listed file Bronze does not hold: its release key, its source and its listed size.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct LackedFile {
    /// Its release key ([`release_key`]).
    pub release: String,
    /// The Bronze source it lands in.
    pub source_slug: String,
    /// Its listed size (`size_kib` x 1024).
    pub size_bytes: u64,
    /// The provider's update date of it; `None` where the listing gives none.
    pub listed: Option<NaiveDate>,
}

impl LackedFile {
    fn of(selected: &SelectedVWorldDatasetFile) -> Self {
        Self {
            release: release_key(&selected.file),
            source_slug: selected.job.source_slug.clone(),
            size_bytes: selected.file.size_kib.saturating_mul(1024),
            listed: provider_updated_at(&selected.file),
        }
    }
}

/// The listed files Bronze lacks: those this plan takes, and all of them, whatever the limits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BronzeLacks {
    /// The ones the plan takes (its partitions).
    pub planned: Vec<LackedFile>,
    /// Every listed file Bronze lacks, the planned ones included.
    pub lacking: Vec<LackedFile>,
}

/// What Bronze lacks of one source's listed files (root ADR-0514 §3).
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct Unfetched {
    /// How many listed files Bronze lacks.
    pub files: u64,
    /// Their listed bytes.
    pub bytes: u64,
    /// The oldest provider update among them; `None` when one has no date, which counts as the oldest (an unknown
    /// age is never taken for a new one, root ADR-0514 §3).
    pub oldest_listed: Option<NaiveDate>,
    /// Each of them, by its partition: the lane's check counts only those no run is fetching (W123m; a plan run
    /// failed every day on the RAON backlog an attended run was collecting).
    pub lacking: Vec<UnfetchedFile>,
}

/// One listed file Bronze lacks, as the lane's check reads it.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct UnfetchedFile {
    /// Its release key ([`release_key`]), the partition's key (with the files' task's prefix when `task`).
    pub release: String,
    /// The provider's update date of it; `None` where the listing gives none.
    pub listed: Option<NaiveDate>,
    /// Its listed bytes.
    pub bytes: u64,
    /// A RAON selection archive, which the lane's files' task takes.
    pub task: bool,
}

/// Per source, what Bronze lacks of `lacking` and of the RAON archives `task_lacking` (only the sources that lack
/// something).
#[must_use]
pub fn unfetched_by_source<'a>(
    lacking: impl IntoIterator<Item = &'a LackedFile>,
    task_lacking: impl IntoIterator<Item = &'a LackedFile>,
) -> BTreeMap<String, Unfetched> {
    let mut sources: BTreeMap<String, Unfetched> = BTreeMap::new();
    let files = lacking.into_iter().map(|file| (file, false));
    for (file, task) in files.chain(task_lacking.into_iter().map(|file| (file, true))) {
        let source = sources
            .entry(file.source_slug.clone())
            .or_insert_with(|| Unfetched {
                oldest_listed: file.listed,
                ..Unfetched::default()
            });
        source.files += 1;
        source.bytes = source.bytes.saturating_add(file.size_bytes);
        // `None` orders first, so an undated file is the oldest.
        source.oldest_listed = source.oldest_listed.min(file.listed);
        source.lacking.push(UnfetchedFile {
            release: file.release.clone(),
            listed: file.listed,
            bytes: file.size_bytes,
            task,
        });
    }
    sources
}

/// The release key of a listed file (the module's note).
#[must_use]
pub fn release_key(file: &VWorldDatasetFileInventoryItem) -> String {
    let update = provider_updated_at(file).map_or_else(
        || "undated".to_owned(),
        |date| date.format("%Y%m%d").to_string(),
    );
    format!("{}-{}-{update}", file.download_ds_id, file.file_no)
}

/// The listed files at `inventory` Bronze does not hold: the plan's, newest provider update first up to
/// `max_new_bytes` listed bytes (root ADR-0606: the rest wait for the next plan), and all of them; the RAON selection
/// archives left out (root ADR-0170).
///
/// # Errors
/// The inventory cannot be read, the ledger cannot be read, or two listed files share a release key.
pub async fn files_bronze_lacks(
    inventory: &Path,
    max_new_bytes: u64,
    database_url: &str,
) -> anyhow::Result<BronzeLacks> {
    let inventory = read_file_inventory(&inventory.to_path_buf())?;
    let selected = select_inventory_files(&inventory.jobs, None, None, true)?;
    let mut releases = BTreeSet::new();
    for selected in &selected {
        let release = release_key(&selected.file);
        if !releases.insert(release.clone()) {
            bail!("two listed V-World files share the release {release}");
        }
    }
    let pool = ledger_pool::connect(database_url)
        .await
        .context("failed to connect to the database for the V-World sweep plan")?;
    let repo = PgBronzeIngestRepository::new(pool.clone());
    let uow = PgBronzeIngestUnitOfWork::new(pool.clone());
    let force_refetch = crate::public_data_control_support::bronze_force_refetch_enabled()?;
    let held = partition_held_files(
        selected.into_iter().enumerate().collect(),
        force_refetch,
        &repo,
        &uow,
    )
    .await
    .context("failed to check which V-World dataset files Bronze holds");
    pool.close().await;
    let (_, pending) = held?;
    let lacking = pending
        .iter()
        .map(|(_, selected)| LackedFile::of(selected))
        .collect();
    let (taken, _) = deferred_files::within_new_bytes_cap(pending, max_new_bytes);
    Ok(BronzeLacks {
        planned: taken
            .iter()
            .map(|(_, selected)| LackedFile::of(selected))
            .collect(),
        lacking,
    })
}

/// The RAON selection archives Bronze lacks: the evidence the download path writes, and those archives.
#[derive(Clone, Debug)]
pub struct ArchiveLacks {
    /// The evidence (the module's [`selection_archives_bronze_lacks`]).
    pub evidence: JsonValue,
    /// The archives it reports deferred: Bronze lacks them.
    pub lacking: Vec<LackedFile>,
}

/// The RAON selection archives at `inventory` Bronze does not hold (root ADR-0170), as the evidence of the host's sweep
/// named them for its large-file lane: `selection_archives` of status `deferred_selection_archive` beside the listing's
/// path, which `provider_acquisition_plan::read_blocked_file_rows` reads. The held check is the download path's own
/// (`deferred_files`).
///
/// # Errors
/// The inventory or the ledger cannot be read.
pub async fn selection_archives_bronze_lacks(
    inventory: &Path,
    database_url: &str,
) -> anyhow::Result<ArchiveLacks> {
    let listed = read_file_inventory(&inventory.to_path_buf())?;
    let archives = deferred_files::excluded_selection_archives(&listed.jobs, None, true);
    let lacked = archives.iter().map(LackedFile::of).collect::<Vec<_>>();
    let pool = ledger_pool::connect(database_url)
        .await
        .context("failed to connect to the database for the RAON lane's plan")?;
    let repo = PgBronzeIngestRepository::new(pool.clone());
    let uow = PgBronzeIngestUnitOfWork::new(pool.clone());
    let reports =
        deferred_files::held_or_deferred_selection_archive_reports(archives, &repo, &uow).await;
    pool.close().await;
    let reports = reports.context("failed to check which RAON archives Bronze holds")?;
    // One report per archive, in the archives' order (`held_or_deferred_selection_archive_reports`).
    let lacking = lacked
        .into_iter()
        .zip(&reports)
        .filter(|(_, report)| report.status == deferred_files::DEFERRED_SELECTION_ARCHIVE_STATUS)
        .map(|(file, _)| file)
        .collect();
    Ok(ArchiveLacks {
        evidence: serde_json::json!({
            "file_inventory_path": inventory,
            "files": [],
            "selection_archives": reports,
        }),
        lacking,
    })
}

/// The inventory cut to the files of `releases`, each job keeping only those (a job left with none is dropped),
/// and the releases it does not list (the provider replaced or removed them since the plan).
///
/// # Errors
/// The inventory has no `jobs` array or a listed file is not an inventory item.
pub fn inventory_of_releases(
    inventory: &JsonValue,
    releases: &BTreeSet<String>,
) -> anyhow::Result<(JsonValue, BTreeSet<String>)> {
    let mut cut = inventory.clone();
    let jobs = cut
        .get_mut("jobs")
        .and_then(JsonValue::as_array_mut)
        .context("the V-World inventory has no jobs")?;
    let mut listed = BTreeSet::new();
    for job in jobs.iter_mut() {
        let files = job
            .get_mut("files")
            .and_then(JsonValue::as_array_mut)
            .context("a V-World inventory job has no files")?;
        let mut kept = Vec::new();
        for file in files.drain(..) {
            let item: VWorldDatasetFileInventoryItem = serde_json::from_value(file.clone())
                .context("a V-World inventory file is not an inventory item")?;
            let release = release_key(&item);
            if releases.contains(&release) {
                listed.insert(release);
                kept.push(file);
            }
        }
        *files = kept;
    }
    jobs.retain(|job| {
        job["files"]
            .as_array()
            .is_some_and(|files| !files.is_empty())
    });
    let unlisted = releases.difference(&listed).cloned().collect();
    Ok((cut, unlisted))
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::json;

    use super::{unfetched_by_source, LackedFile};

    /// What Bronze lacks is counted per source before any limit, its oldest provider date the oldest, and one undated
    /// file makes the date unknown, which counts as the oldest (root ADR-0514 §3; the host measure the AWS check keeps,
    /// incident 2026-10-09..11-11: 49 listed archives never reached Bronze and nothing rang).
    #[test]
    fn what_bronze_lacks_is_counted_per_source_with_its_oldest_date() {
        let lacked =
            |source: &str, file_no: &str, size_bytes: u64, listed: Option<NaiveDate>| LackedFile {
                release: format!("20991231DS99999-{file_no}-undated"),
                source_slug: source.to_owned(),
                size_bytes,
                listed,
            };
        let lacking = [
            lacked(
                "vworldkr__aaa",
                "9991",
                10,
                NaiveDate::from_ymd_opt(2099, 5, 13),
            ),
            lacked(
                "vworldkr__aaa",
                "9992",
                20,
                NaiveDate::from_ymd_opt(2099, 3, 1),
            ),
            lacked(
                "vworldkr__bbb",
                "9993",
                5,
                NaiveDate::from_ymd_opt(2099, 1, 2),
            ),
        ];
        let archives = [lacked("vworldkr__bbb", "9994", 7, None)];
        let unfetched = unfetched_by_source(&lacking, &archives);
        let file = |no: &str, listed: Option<&str>, bytes: u64, task: bool| {
            json!({"release": format!("20991231DS99999-{no}-undated"), "listed": listed, "bytes": bytes,
                   "task": task})
        };
        assert_eq!(
            serde_json::to_value(&unfetched).ok(),
            Some(json!({
                "vworldkr__aaa": {"files": 2, "bytes": 30, "oldest_listed": "2099-03-01", "lacking": [
                    file("9991", Some("2099-05-13"), 10, false), file("9992", Some("2099-03-01"), 20, false)]},
                "vworldkr__bbb": {"files": 2, "bytes": 12, "oldest_listed": null, "lacking": [
                    file("9993", Some("2099-01-02"), 5, false), file("9994", None, 7, true)]},
            }))
        );
        assert!(unfetched_by_source(&Vec::<LackedFile>::new(), &[]).is_empty());
    }
}
