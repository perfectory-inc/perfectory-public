//! `check-media-papers`: puts the papers institutions published with their sales where the edge serves documents, as the
//! Dagster lane `media_paper_check`.
//!
//! The papers are the appraisals and the notices' attachments of the Onbid rounds and the appraisal reports of the court
//! auctions; a PDF among the photos of either is a paper too. One is owed when `silver.media_paper_check` has no row of it
//! by these rules, the soonest sale first. A paper is shown as it was received, whatever it says, but for one that shows a
//! resident number whole: the intelligence platform's reader (`document_text.paper_check`, a child process of this image)
//! looks for one in each paper nobody has looked into, and what it could not read keeps no paper back. The papers the front
//! names (documents.json) were looked into before. One the front keeps shut (originals.json) is not looked into and keeps no
//! row: no address would open it. It is owed once the front's list lets it go. What is shown is copied inside the store
//! before its row says so. Each batch is one append, so a run that was stopped goes on where it was. A paper that did not come keeps no row and is named
//! to a person (`findings.to_see`).

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use foundation_outbox::errors::PublishError;
use foundation_outbox::object_storage::{
    CreateOnlyCopyObjectRequest, ObjectStorageStreamingService, R2ObjectStorageConfig,
    SINGLE_COPY_MAX_BYTES,
};
use foundation_outbox::R2ObjectStorage;
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{
    content_addressed_key, document_key, settings, source_key, MediaFormat, ObjectKeyPrefix,
    Sha256Hex,
};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use lakehouse_domain::{
    LakehouseTableContract, SILVER_COURT_AUCTION_APPRAISAL_REPORT, SILVER_COURT_AUCTION_ITEM,
    SILVER_COURT_AUCTION_ITEM_PHOTO, SILVER_MEDIA_PAPER_CHECK, SILVER_ONBID_ANNOUNCEMENT_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM, SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::{
    front_documents::FrontDocuments,
    intelligence_documents_load::{media_prefix, Lakehouse},
};

/// The version of the rule (`document_text/paper_check.py` with `person.py` `whole`): raised with it, every paper is looked
/// into again.
const CODE_VERSION: &str = "paper-check.v9";
/// What the edge opens: a paper of another format opens nothing.
const OPENED: [MediaFormat; 8] = [
    MediaFormat::Jpeg,
    MediaFormat::Png,
    MediaFormat::Gif,
    MediaFormat::Webp,
    MediaFormat::Avif,
    MediaFormat::Pdf,
    MediaFormat::Hwp,
    MediaFormat::Hwpx,
];
/// The lane's environment prefix (contract `collect.command_env_prefixes`).
const PREFIX: &str = "FOUNDATION_PLATFORM_MEDIA_PAPER_CHECK";
/// An address outlives the batch it is read in.
const ADDRESS_SECONDS: u64 = 3000;
/// How many papers one append holds: about a quarter hour of four cores.
const PAPERS_PER_BATCH: usize = 100;
/// How many papers are copied inside the store at once.
const COPIES_AT_ONCE: usize = 8;
/// The tables whose rows name a paper or its sale, and the one that says what was checked.
const TABLES: [&LakehouseTableContract; 8] = [
    &SILVER_ONBID_REAL_ESTATE_ITEM,
    &SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
    &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    &SILVER_ONBID_ANNOUNCEMENT_DETAIL,
    &SILVER_COURT_AUCTION_ITEM,
    &SILVER_COURT_AUCTION_ITEM_PHOTO,
    &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
    &SILVER_MEDIA_PAPER_CHECK,
];

/// A paper owed a check.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
struct Paper {
    sha256: String,
    media_format: String,
}

/// Where a paper may stand.
struct Keys {
    /// Among the photos, where a paper received before the two were kept apart may stand alone.
    photos: String,
    /// As it was received, which no address serves.
    received: String,
    /// Where the edge serves it from: a picture among the pictures, every other among the documents.
    shown: String,
}

/// A paper's file in the store.
struct Held {
    key: String,
    size_bytes: u64,
}

impl Paper {
    fn keys(&self, prefix: &ObjectKeyPrefix) -> anyhow::Result<Keys> {
        let hash = Sha256Hex::parse(&self.sha256)?;
        let format = MediaFormat::from_extension(&self.media_format)
            .with_context(|| format!("not a media format: {:?}", self.media_format))?;
        let photos = content_addressed_key(prefix, &hash, format)?;
        let shown = if format.is_image() {
            photos.clone()
        } else {
            document_key(prefix, &hash, format)?
        };
        Ok(Keys {
            photos: photos.as_str().to_owned(),
            received: source_key(prefix, &hash, format)?.as_str().to_owned(),
            shown: shown.as_str().to_owned(),
        })
    }

    /// The paper's file, `None` when the store has none.
    async fn held(
        &self,
        prefix: &ObjectKeyPrefix,
        storage: &dyn ObjectStorageStreamingService,
    ) -> anyhow::Result<Option<Held>> {
        let keys = self.keys(prefix)?;
        for key in [keys.photos, keys.received] {
            if let Some(size_bytes) = storage.object_size(&key).await? {
                return Ok(Some(Held { key, size_bytes }));
            }
        }
        Ok(None)
    }
}

/// The papers owed a check at `now`, the soonest sale's first and those of the sales that ended after them, the last to end
/// first. `at` answers a table's rows by its name.
fn owed_sql(
    now: chrono::DateTime<chrono::Utc>,
    at: &HashMap<&str, String>,
) -> anyhow::Result<String> {
    let current = |table: &LakehouseTableContract, columns: &[&str]| -> anyhow::Result<String> {
        let name = table.table_name.as_str();
        let rows = at
            .get(name)
            .with_context(|| format!("{name} is not read"))?;
        Ok(table
            .current_row_latest()
            .with_context(|| format!("{name} keeps no newest row per key"))?
            .current_rows_sql(rows, columns, "TRUE"))
    };
    // A list's files, each with the end of its round.
    let listed = |rows: String, list: &str, key: &str| {
        format!(
            "SELECT file.sha256, file.media_format, ends_at FROM (
               SELECT ends_at, unnest(from_json({list}, '[{{\"sha256\": \"VARCHAR\", \"media_format\": \"VARCHAR\"}}]')) AS file
               FROM ({rows}) JOIN rounds USING ({key}))"
        )
    };
    Ok(format!(
        "WITH rounds AS (
           SELECT cltr_mng_no, onbid_pbanc_no, epoch_ms(bid_ends_at) AS ends_at FROM ({items})
           WHERE bid_ends_at IS NOT NULL
         ), hearings AS (
           SELECT court_office_code, case_no, epoch_ms(sale_date) AS ends_at FROM ({hearings})
           WHERE item_in_progress_yn = 'Y' AND sale_date IS NOT NULL
         ), named AS (
           SELECT sha256, media_format, ends_at FROM ({photos}) JOIN rounds USING (cltr_mng_no)
           WHERE media_kind IN ('appraisal', 'announcement_attachment') OR media_format = 'pdf'
           UNION ALL {appraisals}
           UNION ALL {attachments}
           UNION ALL
           SELECT sha256, media_format, ends_at FROM (
             SELECT * FROM ({reports})
             UNION ALL SELECT * FROM ({court_photos}) WHERE media_format = 'pdf'
           ) JOIN hearings USING (court_office_code, case_no)
         )
         SELECT sha256, min(media_format) AS media_format FROM named
         WHERE sha256 IS NOT NULL AND media_format IN ({opened})
           AND sha256 NOT IN (SELECT sha256 FROM ({checks}) WHERE checker_version = '{CODE_VERSION}')
         GROUP BY sha256
         ORDER BY min(ends_at) FILTER (WHERE ends_at >= {now_ms}) NULLS LAST, max(ends_at) DESC, sha256",
        now_ms = now.timestamp_millis(),
        opened = OPENED
            .map(|format| format!("'{}'", format.extension()))
            .join(", "),
        items = current(
            &SILVER_ONBID_REAL_ESTATE_ITEM,
            &["cltr_mng_no", "onbid_pbanc_no", "bid_ends_at"]
        )?,
        photos = current(
            &SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
            &["cltr_mng_no", "sha256", "media_kind", "media_format"]
        )?,
        appraisals = listed(
            current(
                &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
                &["cltr_mng_no", "apsl_evl_clg_list_json"]
            )?,
            "apsl_evl_clg_list_json",
            "cltr_mng_no"
        ),
        attachments = listed(
            current(
                &SILVER_ONBID_ANNOUNCEMENT_DETAIL,
                &["onbid_pbanc_no", "atch_file_list_json"]
            )?,
            "atch_file_list_json",
            "onbid_pbanc_no"
        ),
        hearings = current(
            &SILVER_COURT_AUCTION_ITEM,
            &["court_office_code", "case_no", "item_in_progress_yn", "sale_date"]
        )?,
        reports = current(
            &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
            &["court_office_code", "case_no", "sha256", "media_format"]
        )?,
        court_photos = current(
            &SILVER_COURT_AUCTION_ITEM_PHOTO,
            &["court_office_code", "case_no", "sha256", "media_format"]
        )?,
        checks = current(&SILVER_MEDIA_PAPER_CHECK, &["sha256", "checker_version"])?,
    ))
}

/// Runs the reader over a plan and returns its lines by paper.
async fn check(plan: &Path, out: &Path) -> anyhow::Result<HashMap<String, JsonValue>> {
    let jobs = std::thread::available_parallelism()?;
    let status = tokio::process::Command::new(settings::required(&format!("{PREFIX}_PYTHON"))?)
        .args(["-m", "document_text.paper_check", "--plan"])
        .arg(plan)
        .arg("--out")
        .arg(out)
        .args(["--jobs", &jobs.to_string()])
        .env(
            "PYTHONPATH",
            settings::required(&format!("{PREFIX}_READER_DIR"))?,
        )
        .status()
        .await
        .context("the reader did not start")?;
    // The plan's addresses are keys to the files.
    std::fs::remove_file(plan)?;
    ensure!(status.success(), "the reader ended with {status}");
    std::fs::read_to_string(out)?
        .lines()
        .map(|line| {
            let line: JsonValue = serde_json::from_str(line)?;
            let sha256 = line["sha256"]
                .as_str()
                .context("a reader's line names no paper")?
                .to_owned();
            Ok((sha256, line))
        })
        .collect()
}

/// Each of `papers` with its file. One the store has no file of is named in `unreachable`.
async fn found(
    papers: &[Paper],
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageStreamingService,
    unreachable: &mut BTreeMap<String, String>,
) -> anyhow::Result<Vec<(Paper, Held)>> {
    // A loop, not a closure over borrowed papers: the lane's boxed run has to be `Send`, and rustc cannot tell that of one.
    let mut asked = Vec::with_capacity(papers.len());
    for paper in papers {
        asked.push(paper.held(prefix, storage));
    }
    let held = stream::iter(asked)
        .buffered(COPIES_AT_ONCE)
        .try_collect::<Vec<_>>()
        .await?;
    let mut with_files = Vec::with_capacity(papers.len());
    for (paper, held) in papers.iter().zip(held) {
        match held {
            Some(held) => with_files.push((paper.clone(), held)),
            None => {
                let because = "the store has no such file".to_owned();
                unreachable.insert(paper.sha256.clone(), because);
            }
        }
    }
    Ok(with_files)
}

/// What the reader says of `papers`, each fetched by an address of its own.
async fn read(
    papers: &[(Paper, Held)],
    directory: &Path,
    number: usize,
) -> anyhow::Result<HashMap<String, JsonValue>> {
    // An address dies with the key pair that signed it, which lives an hour: each batch signs with one of its own.
    let reader = R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
    let mut plan = String::new();
    for (paper, held) in papers {
        let address = reader
            .signed_get_address(&held.key, ADDRESS_SECONDS)
            .await
            .context("a paper's address could not be signed")?;
        let line = json!({
            "sha256": paper.sha256, "media_format": paper.media_format, "url": address,
        });
        plan.push_str(&format!("{line}\n"));
    }
    let plan_at = directory.join(format!("plan-{number}.jsonl"));
    std::fs::write(&plan_at, plan)?;
    check(&plan_at, &directory.join(format!("checked-{number}.jsonl"))).await
}

/// Copies a paper to where the edge serves it from, and keeps the one that is there: its name is its content.
async fn show(
    paper: &Paper,
    held: &Held,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageStreamingService,
) -> anyhow::Result<()> {
    let shown = paper.keys(prefix)?.shown;
    if held.key == shown {
        return Ok(());
    }
    let copy = CreateOnlyCopyObjectRequest {
        source_key: held.key.clone(),
        destination_key: shown,
        size_bytes: held.size_bytes,
        single_copy_max_bytes: SINGLE_COPY_MAX_BYTES,
    };
    match storage.copy_object_create_only(copy).await {
        Ok(()) | Err(PublishError::ObjectAlreadyExists { .. }) => Ok(()),
        Err(error) => Err(error).with_context(|| format!("{} was not put up", paper.sha256)),
    }
}

/// Copies every paper a reader's line shows to where the edge serves it from, and nothing else.
async fn show_all(
    papers: &[(Paper, Held, JsonValue)],
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageStreamingService,
) -> anyhow::Result<()> {
    let mut copies = Vec::with_capacity(papers.len());
    for (paper, held, line) in papers {
        if line["outcome"] == "shown" {
            copies.push(show(paper, held, prefix, storage));
        }
    }
    stream::iter(copies)
        .buffer_unordered(COPIES_AT_ONCE)
        .try_collect()
        .await
}

/// The row of `silver.media_paper_check` a reader's line becomes.
fn check_row(paper: &Paper, held: &Held, line: &JsonValue, now: &str) -> JsonValue {
    let shown = line["outcome"] == "shown";
    json!({
        "sha256": paper.sha256,
        "media_format": paper.media_format,
        "outcome": line["outcome"],
        "page_count": line["page_count"],
        "scan_count": line["scan_count"],
        "checker_version": CODE_VERSION,
        "checked_at_utc": now,
        "shown_sha256": shown.then_some(&paper.sha256),
        "shown_size_bytes": shown.then_some(held.size_bytes),
    })
}

/// Checks every owed paper and appends its row.
pub(crate) async fn run() -> anyhow::Result<()> {
    let setting = |name: &str| settings::required(&format!("{PREFIX}_{name}"));
    let extraction: JsonValue = serde_json::from_slice(&std::fs::read(setting("EXTRACTION")?)?)
        .context("the intelligence contract is not JSON")?;
    let prefix = ObjectKeyPrefix::parse(&media_prefix(
        Path::new(&setting("PLATFORM_DIR")?),
        &extraction,
    )?)?;
    let directory = PathBuf::from(setting("WORK_ROOT")?);
    let table = SILVER_MEDIA_PAPER_CHECK.table_name;
    let lakehouse = Lakehouse::open(&directory, &[table.as_str()]).await?;

    let mut at = HashMap::new();
    for contract in TABLES {
        let name = contract.table_name;
        at.insert(name.as_str(), lakehouse.at_head(name).await?);
    }
    let front = FrontDocuments::read()?;
    let (shut, owed): (Vec<Paper>, Vec<Paper>) = lakehouse
        .rows::<Paper>(&owed_sql(chrono::Utc::now(), &at)?)?
        .into_iter()
        .partition(|paper| front.keeps_shut(&paper.sha256));
    let all = owed.len();
    let (seen, mut unseen): (Vec<_>, Vec<_>) = owed
        .into_iter()
        .partition(|paper| front.names(&paper.sha256));
    if let Some(limit) = settings::one(&format!("{PREFIX}_MAX_PAPERS"))? {
        unseen.truncate(limit.parse().context("MAX_PAPERS is a whole number")?);
    }
    let batches = std::iter::once((seen.as_slice(), true))
        .chain(
            unseen
                .chunks(PAPERS_PER_BATCH)
                .map(|papers| (papers, false)),
        )
        .filter(|(papers, _)| !papers.is_empty());

    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut unreachable: BTreeMap<String, String> = BTreeMap::new();
    let (mut pages, mut scans, mut unread) = (0, 0, 0);
    for (number, (batch, seen)) in batches.enumerate() {
        // Its key pair is made anew within the hour, so each batch asks for it.
        let storage = R2ObjectStorage::from_env()?;
        let papers = found(batch, &prefix, &storage, &mut unreachable).await?;
        let mut lines = if seen {
            HashMap::new()
        } else {
            read(&papers, &directory, number).await?
        };
        let mut told = Vec::new();
        for (paper, held) in papers {
            let line = if seen {
                json!({ "outcome": "shown", "page_count": 0, "scan_count": 0 })
            } else {
                lines
                    .remove(&paper.sha256)
                    .with_context(|| format!("the reader said nothing of {}", paper.sha256))?
            };
            let outcome = line["outcome"].as_str().context("a line has no outcome")?;
            // It keeps no row, so the next run owes it still.
            if outcome == "unreachable" {
                let because = line["because"].as_str().unwrap_or("no reason said");
                unreachable.insert(paper.sha256, format!("a paper did not download: {because}"));
                continue;
            }
            let counted = if seen { "shown_before" } else { outcome };
            *outcomes.entry(counted.to_owned()).or_default() += 1;
            pages += line["page_count"].as_u64().unwrap_or(0);
            scans += line["scan_count"].as_u64().unwrap_or(0);
            unread += line["unread_count"].as_u64().unwrap_or(0);
            told.push((paper, held, line));
        }
        // Nothing of a whole batch came: the way to the files is broken, not a file.
        if told.is_empty() {
            break;
        }
        show_all(&told, &prefix, &storage).await?;
        let now = chrono::Utc::now();
        let at = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let rows = told
            .iter()
            .fold(String::new(), |rows, (paper, held, line)| {
                rows + &format!("{}\n", check_row(paper, held, line, &at))
            });
        let path = directory.join(format!("rows-{number}.jsonl"));
        std::fs::write(&path, rows)?;
        let run_id = now.format("%Y%m%dT%H%M%SZ").to_string();
        lakehouse.append_run(table, &path, &run_id).await?;
    }
    let read: usize = outcomes.values().sum();
    let mut summary = json!({
        "checker_version": CODE_VERSION,
        "owed": all, "read": read, "outcomes": outcomes, "pages": pages, "scans": scans,
        "unread": unread, "kept_shut": shut.len(),
        "findings": { "to_see": unreachable },
    });
    // A row names the rules it was read with, so a code change that is not theirs owes nothing.
    if let Some(version) = code_change::rebuild()?.filter(|_| all == read) {
        summary[code_change::REBUILT_UNDER] = version.into();
    }
    println!("media-paper-check {summary}");
    foundation_publisher_core::pipes::outcome(
        if read == 0 { "unchanged" } else { "changed" },
        Some(&summary),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::FileObjectStorage;
    use foundation_publisher_silver::{
        duckdb_parquet_stage::DuckDbParquetStage,
        intelligence_documents_stage::{relation, stage_run_rows},
    };

    use super::*;

    /// Every table by its contract, with no row.
    fn empty(stage: &DuckDbParquetStage) -> anyhow::Result<HashMap<&'static str, String>> {
        TABLES
            .into_iter()
            .map(|table| Ok((table.table_name.as_str(), relation(stage, table, None)?)))
            .collect()
    }

    /// `rows` as rows of `table`, the columns they do not name null.
    fn hold(at: &mut HashMap<&'static str, String>, table: &LakehouseTableContract, rows: &[&str]) {
        let name = table.table_name.as_str();
        let none = at[name].clone();
        let rows = rows
            .iter()
            .map(|row| format!("SELECT {row}"))
            .collect::<Vec<_>>()
            .join(" UNION ALL BY NAME ");
        at.insert(
            name,
            format!("(SELECT * FROM {none} UNION ALL BY NAME {rows})"),
        );
    }

    #[test]
    fn a_paper_is_owed_once_until_it_is_checked_by_these_rules_and_the_soonest_sale_first(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
        let mut at = empty(&stage)?;
        hold(
            &mut at,
            &SILVER_ONBID_REAL_ESTATE_ITEM,
            &[
                "'open' AS cltr_mng_no, 1 AS onbid_pbanc_no, TIMESTAMP '2099-01-09 08:00:00' AS bid_ends_at",
                "'closed' AS cltr_mng_no, 2 AS onbid_pbanc_no, TIMESTAMP '2099-01-01 08:00:00' AS bid_ends_at",
            ],
        );
        hold(
            &mut at,
            &SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
            &[
                "'open' AS cltr_mng_no, 'a' AS sha256, 'pdf' AS media_format, 'appraisal' AS media_kind",
                "'open' AS cltr_mng_no, 'p' AS sha256, 'jpg' AS media_format, 'photo' AS media_kind",
                "'open' AS cltr_mng_no, 'q' AS sha256, 'pdf' AS media_format, 'photo' AS media_kind",
                "'open' AS cltr_mng_no, 'z' AS sha256, 'zip' AS media_format, 'appraisal' AS media_kind",
                "'closed' AS cltr_mng_no, 'c' AS sha256, 'pdf' AS media_format, 'appraisal' AS media_kind",
            ],
        );
        hold(
            &mut at,
            &SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
            &["'open' AS cltr_mng_no, '[{\"apslEvlOrgNm\": \"o\", \"sha256\": \"a\", \"media_format\": \"pdf\"}, {\"apslEvlOrgNm\": \"o\"}]' AS apsl_evl_clg_list_json"],
        );
        hold(
            &mut at,
            &SILVER_ONBID_ANNOUNCEMENT_DETAIL,
            &["1 AS onbid_pbanc_no, '[{\"atchFileNm\": \"n\", \"sha256\": \"n\", \"media_format\": \"hwp\", \"size_bytes\": 3}]' AS atch_file_list_json"],
        );
        hold(
            &mut at,
            &SILVER_COURT_AUCTION_ITEM,
            &[
                "'B' AS court_office_code, 'today' AS case_no, 'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date",
                "'B' AS court_office_code, 'held' AS case_no, 'Y' AS item_in_progress_yn, DATE '2099-01-06' AS sale_date",
                "'B' AS court_office_code, 'sold' AS case_no, 'N' AS item_in_progress_yn, DATE '2099-01-09' AS sale_date",
            ],
        );
        hold(
            &mut at,
            &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
            &[
                "'B' AS court_office_code, 'today' AS case_no, 'r' AS sha256, 'pdf' AS media_format",
                "'B' AS court_office_code, 'held' AS case_no, 'h' AS sha256, 'pdf' AS media_format",
                "'B' AS court_office_code, 'sold' AS case_no, 'x' AS sha256, 'pdf' AS media_format",
            ],
        );
        hold(
            &mut at,
            &SILVER_COURT_AUCTION_ITEM_PHOTO,
            &[
                "'B' AS court_office_code, 'today' AS case_no, 's' AS sha256, 'pdf' AS media_format",
                "'B' AS court_office_code, 'today' AS case_no, 't' AS sha256, 'jpg' AS media_format",
            ],
        );
        let now = "2099-01-07T15:30:00Z".parse()?;
        let owed = |at: &HashMap<&str, String>| -> anyhow::Result<Vec<String>> {
            stage
                .json_rows(&owed_sql(now, at)?)?
                .iter()
                .map(|row| Ok(serde_json::from_str::<Paper>(row)?.sha256))
                .collect()
        };
        assert_eq!(owed(&at)?, ["r", "s", "a", "n", "q", "h", "c"]);
        let checked = [
            format!("'a' AS sha256, '{CODE_VERSION}' AS checker_version"),
            format!("'q' AS sha256, '{CODE_VERSION}' AS checker_version"),
            "'n' AS sha256, 'paper-check.v0' AS checker_version".to_owned(),
        ];
        hold(
            &mut at,
            &SILVER_MEDIA_PAPER_CHECK,
            &checked.each_ref().map(String::as_str),
        );
        assert_eq!(owed(&at)?, ["r", "s", "n", "h", "c"]);
        Ok(())
    }

    #[test]
    fn a_readers_line_is_a_row_of_the_table() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
        let paper = Paper {
            sha256: "a".to_owned(),
            media_format: "pdf".to_owned(),
        };
        let held = Held {
            key: "media/received/sha256/a.pdf".to_owned(),
            size_bytes: 9,
        };
        let row = |line: JsonValue| check_row(&paper, &held, &line, "2099-01-01T00:00:00Z");
        let path = root.path().join("rows.jsonl");
        std::fs::write(
            &path,
            format!(
                "{}\n{}\n",
                row(json!({"outcome": "shown", "page_count": 3, "scan_count": 0})),
                row(json!({"outcome": "withheld", "page_count": 3, "scan_count": 0})),
            ),
        )?;
        assert_eq!(
            stage_run_rows(&stage, &SILVER_MEDIA_PAPER_CHECK, &path, "r1")?,
            2
        );
        let shown = stage.json_rows(
            "SELECT outcome, run_id, shown_sha256, shown_size_bytes FROM id_run_rows ORDER BY outcome",
        )?;
        let shown = shown
            .iter()
            .map(|row| serde_json::from_str(row))
            .collect::<Result<Vec<JsonValue>, _>>()?;
        assert_eq!(
            shown,
            [
                json!({"outcome": "shown", "run_id": "r1", "shown_sha256": "a", "shown_size_bytes": 9}),
                json!({"outcome": "withheld", "run_id": "r1", "shown_sha256": null, "shown_size_bytes": null}),
            ]
        );
        Ok(())
    }

    /// A paper of `bytes` standing at `place` of the store at `root`.
    fn stands(root: &Path, place: &str, bytes: &[u8], format: &str) -> anyhow::Result<Paper> {
        let paper = Paper {
            sha256: Sha256Hex::of(bytes).as_str().to_owned(),
            media_format: format.to_owned(),
        };
        let folder = root.join(format!("media/{place}/sha256"));
        std::fs::create_dir_all(&folder)?;
        std::fs::write(folder.join(format!("{}.{format}", paper.sha256)), bytes)?;
        Ok(paper)
    }

    /// The names of the files standing at `place`.
    fn standing(root: &Path, place: &str) -> anyhow::Result<Vec<String>> {
        let mut names = std::fs::read_dir(root.join(format!("media/{place}/sha256")))?
            .map(|file| Ok(file?.file_name().to_string_lossy().into_owned()))
            .collect::<anyhow::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    #[tokio::test]
    async fn a_paper_shown_is_put_up_as_it_was_received_and_one_withheld_is_not(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path())?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let papers = [
            stands(root.path(), "received", b"%PDF-1.7 a paper", "pdf")?,
            stands(root.path(), "display", b"HWP Document File a paper", "hwp")?,
            stands(root.path(), "received", b"\xFF\xD8\xFF a picture", "jpg")?,
            stands(root.path(), "received", b"%PDF-1.7 withheld", "pdf")?,
        ];
        let mut told = Vec::new();
        for (paper, outcome) in papers.iter().zip(["shown", "shown", "shown", "withheld"]) {
            let held = paper.held(&prefix, &storage).await?.context("it stands")?;
            told.push((paper.clone(), held, json!({ "outcome": outcome })));
        }
        // The second time it is there.
        for _ in 0..2 {
            show_all(&told, &prefix, &storage).await?;
        }
        let name = |paper: &Paper| format!("{}.{}", paper.sha256, paper.media_format);
        let mut documents = [name(&papers[0]), name(&papers[1])];
        documents.sort();
        assert_eq!(standing(root.path(), "document")?, documents);
        assert!(standing(root.path(), "display")?.contains(&name(&papers[2])));
        let shown = root
            .path()
            .join("media/document/sha256")
            .join(name(&papers[0]));
        assert_eq!(std::fs::read(shown)?, b"%PDF-1.7 a paper");
        let gone = Paper {
            sha256: "0".repeat(64),
            media_format: "pdf".to_owned(),
        };
        assert!(gone.held(&prefix, &storage).await?.is_none());
        Ok(())
    }

    #[test]
    fn the_lane_may_copy_a_paper_to_where_the_edge_opens_every_format_it_shows(
    ) -> anyhow::Result<()> {
        let platform = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| -> anyhow::Result<JsonValue> {
            Ok(serde_json::from_slice(&std::fs::read(
                platform.join(file),
            )?)?)
        };
        let contract = read("config/aws-platform.contract.json")?;
        let lanes = contract["collect"]["lanes"]
            .as_object()
            .context("the contract names no lane")?;
        let may = |lane: &JsonValue, what: &str, key: &str| {
            lane[what]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(JsonValue::as_str)
                .any(|prefix| key.starts_with(prefix))
        };
        let connections = read("config/r2-connections.contract.json")?;
        let pattern = connections["parcel_media"]["path_pattern"]
            .as_str()
            .context("the edge's paths")?;
        let opens = regex::Regex::new(&format!("^(?:{pattern})$"))?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        for format in OPENED {
            let paper = Paper {
                sha256: "0".repeat(64),
                media_format: format.extension().to_owned(),
            };
            let keys = paper.keys(&prefix)?;
            assert!(opens.is_match(&keys.shown), "{}", keys.shown);
            let lane = &lanes["media_paper_check"];
            for key in [&keys.received, &keys.photos] {
                // The reader opens it, and the key that copies it reads it where it stands.
                assert!(may(lane, "read_prefixes", key), "{key}");
                assert!(may(lane, "write_prefixes", key), "{key}");
            }
            assert!(may(lane, "write_prefixes", &keys.shown), "{}", keys.shown);
        }
        // The edge serves every file among the documents, so only what looks into a file first may write there.
        let document = format!("media/document/sha256/{}.pdf", "0".repeat(64));
        let writers: Vec<&str> = lanes
            .iter()
            .filter(|(_, lane)| may(lane, "write_prefixes", &document))
            .map(|(name, _)| name.as_str())
            .collect();
        assert_eq!(
            writers,
            [
                "complex_document_facts",
                "court_auction_collect",
                "media_paper_check"
            ]
        );
        Ok(())
    }
}
