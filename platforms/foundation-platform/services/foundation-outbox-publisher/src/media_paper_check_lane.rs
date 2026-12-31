//! `check-media-papers`: reads each paper a sale's page would open and says whether it may, as the Dagster lane
//! `media_paper_check`.
//!
//! The papers are the appraisals and the notices' attachments of the Onbid rounds still open to bids, and the appraisal
//! reports of the court auctions still to be held; a PDF among the photos of either is a paper too. One is owed a check when `silver.media_paper_check` has no row of it
//! by these rules, the soonest sale first. The intelligence platform's reader (`document_text.paper_check`, a child
//! process of this image) reads every page. What it lets through is put where the edge serves documents from before the row says so:
//! the pages known to be ones that may be shown, cut out as a file of their own (`shown_sha256`).
//! The paper itself stays where it was received. Each batch is one append, so a run that was stopped goes on where it
//! was. A paper that did not come keeps no row and is named to a person (`findings.to_see`).

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use collect::{data_go_kr::kst_date, media_store::store_document};
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use foundation_outbox::{ObjectStorageService, R2ObjectStorage};
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{
    content_addressed_key, settings, source_key, MediaFormat, ObjectKeyPrefix, Sha256Hex,
};
use lakehouse_domain::{
    LakehouseTableContract, SILVER_COURT_AUCTION_APPRAISAL_REPORT, SILVER_COURT_AUCTION_ITEM,
    SILVER_COURT_AUCTION_ITEM_PHOTO, SILVER_MEDIA_PAPER_CHECK, SILVER_ONBID_ANNOUNCEMENT_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM, SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL,
    SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO,
};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};

use crate::intelligence_documents_load::{media_prefix, Lakehouse};

/// The version of the reader's rules (`document_text/paper_check.py` with `appraisal.py`, `page_kind.py`
/// and `person.py`): raised with them, it checks every paper of an open sale again.
const CODE_VERSION: &str = "paper-check.v8";
/// The lane's environment prefix (contract `collect.command_env_prefixes`).
const PREFIX: &str = "FOUNDATION_PLATFORM_MEDIA_PAPER_CHECK";
/// An address outlives the batch it is read in.
const ADDRESS_SECONDS: u64 = 3000;
/// How many papers one append holds: about a quarter hour of four cores.
const PAPERS_PER_BATCH: usize = 100;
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
    /// As it was received, which no address serves.
    received: String,
    /// Among the photos, where a paper received before the two were kept apart may stand alone.
    photos: String,
}

impl Paper {
    fn keys(&self, prefix: &ObjectKeyPrefix) -> anyhow::Result<Keys> {
        let hash = Sha256Hex::parse(&self.sha256)?;
        let format = MediaFormat::from_extension(&self.media_format)
            .with_context(|| format!("not a media format: {:?}", self.media_format))?;
        Ok(Keys {
            received: source_key(prefix, &hash, format)?.as_str().to_owned(),
            photos: content_addressed_key(prefix, &hash, format)?
                .as_str()
                .to_owned(),
        })
    }
}

/// The papers owed a check at `now`, the soonest sale's first. `at` answers a table's rows by its name.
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
           WHERE epoch_ms(bid_ends_at) >= {now_ms}
         ), hearings AS (
           SELECT court_office_code, case_no, epoch_ms(sale_date) AS ends_at FROM ({hearings})
           WHERE item_in_progress_yn = 'Y' AND sale_date >= DATE '{today}'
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
         -- The kinds the reader knows; an attachment of any other is never shown.
         WHERE sha256 IS NOT NULL AND media_format IN ('pdf', 'jpg', 'png', 'gif')
           AND sha256 NOT IN (SELECT sha256 FROM ({checks}) WHERE checker_version = '{CODE_VERSION}')
         GROUP BY sha256 ORDER BY min(ends_at), sha256",
        now_ms = now.timestamp_millis(),
        today = kst_date(now),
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

/// Runs the reader over a plan and returns its lines by paper; the pages it cuts out are files of `cut`.
async fn check(plan: &Path, out: &Path, cut: &Path) -> anyhow::Result<HashMap<String, JsonValue>> {
    let jobs = std::thread::available_parallelism()?;
    let status = tokio::process::Command::new(settings::required(&format!("{PREFIX}_PYTHON"))?)
        .args(["-m", "document_text.paper_check", "--plan"])
        .arg(plan)
        .arg("--out")
        .arg(out)
        .arg("--cut")
        .arg(cut)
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

/// Stores the pages a reader's line shows of `paper` where the edge serves documents from. A line that shows none
/// stores nothing, and the paper as it was received is never what is shown.
async fn store_shown(
    paper: &Paper,
    line: &JsonValue,
    cut: &Path,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<()> {
    if line["outcome"] != "shown" {
        return Ok(());
    }
    let shown = line["shown_sha256"]
        .as_str()
        .context("a shown paper names no file")?;
    ensure!(
        shown != paper.sha256,
        "the paper {shown} is shown whole, not as the pages cut of it"
    );
    let bytes = std::fs::read(cut.join(format!("{shown}.pdf")))?;
    store_document(shown, bytes, prefix, storage).await
}

/// The row of `silver.media_paper_check` a reader's line becomes.
fn check_row(paper: &Paper, line: &JsonValue, now: &str) -> JsonValue {
    json!({
        "sha256": paper.sha256,
        "media_format": paper.media_format,
        "outcome": line["outcome"],
        "page_count": line["page_count"],
        "scan_count": line["scan_count"],
        "checker_version": CODE_VERSION,
        "checked_at_utc": now,
        "shown_sha256": line["shown_sha256"],
        "shown_size_bytes": line["shown_size_bytes"],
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
    let table = SILVER_MEDIA_PAPER_CHECK.table_name.as_str();
    let lakehouse = Lakehouse::open(&directory, &[table]).await?;

    let mut at = HashMap::new();
    for contract in TABLES {
        let name = contract.table_name;
        at.insert(name.as_str(), lakehouse.at_head(name).await?);
    }
    let mut owed: Vec<Paper> = lakehouse.rows(&owed_sql(chrono::Utc::now(), &at)?)?;
    let all = owed.len();
    if let Some(limit) = settings::one(&format!("{PREFIX}_MAX_PAPERS"))? {
        owed.truncate(limit.parse().context("MAX_PAPERS is a whole number")?);
    }

    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut unreachable: BTreeMap<&str, String> = BTreeMap::new();
    let (mut pages, mut scans) = (0, 0);
    for (number, batch) in owed.chunks(PAPERS_PER_BATCH).enumerate() {
        // An address dies with the key pair that signed it, which lives an hour: each batch signs with one of its own.
        let reader =
            R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
        let mut plan = String::new();
        for paper in batch {
            let keys = paper.keys(&prefix)?;
            let key = if reader.object_exists(&keys.photos).await? {
                keys.photos
            } else {
                keys.received
            };
            let address = reader
                .signed_get_address(&key, ADDRESS_SECONDS)
                .await
                .context("a paper's address could not be signed")?;
            let line = json!({
                "sha256": paper.sha256, "media_format": paper.media_format,
                "url": address,
            });
            plan.push_str(&format!("{line}\n"));
        }
        let plan_at = directory.join(format!("plan-{number}.jsonl"));
        std::fs::write(&plan_at, plan)?;
        let cut = directory.join(format!("cut-{number}"));
        std::fs::create_dir(&cut)?;
        let lines = check(
            &plan_at,
            &directory.join(format!("checked-{number}.jsonl")),
            &cut,
        )
        .await?;
        // Its key pair is made anew within the hour, so each batch asks for it.
        let storage = R2ObjectStorage::from_env()?;
        let now = chrono::Utc::now();
        let at = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let mut rows = String::new();
        for paper in batch {
            let line = lines
                .get(&paper.sha256)
                .with_context(|| format!("the reader said nothing of {}", paper.sha256))?;
            let outcome = line["outcome"].as_str().context("a line has no outcome")?;
            // It keeps no row, so the next run owes it still.
            if outcome == "unreachable" {
                let because = line["because"].as_str().unwrap_or("no reason said");
                unreachable.insert(
                    &paper.sha256,
                    format!("a paper did not download: {because}"),
                );
                continue;
            }
            store_shown(paper, line, &cut, &prefix, &storage).await?;
            *outcomes.entry(outcome.to_owned()).or_default() += 1;
            pages += line["page_count"].as_u64().unwrap_or(0);
            scans += line["scan_count"].as_u64().unwrap_or(0);
            rows.push_str(&format!("{}\n", check_row(paper, line, &at)));
        }
        // Nothing of a whole batch came: the way to the files is broken, not a file.
        if rows.is_empty() {
            break;
        }
        std::fs::remove_dir_all(&cut)?;
        let path = directory.join(format!("rows-{number}.jsonl"));
        std::fs::write(&path, rows)?;
        let run_id = now.format("%Y%m%dT%H%M%SZ").to_string();
        lakehouse
            .append_run(None, &[(table, "", path)], &run_id)
            .await?;
    }
    let read: usize = outcomes.values().sum();
    let mut summary = json!({
        "checker_version": CODE_VERSION,
        "owed": all, "read": read, "outcomes": outcomes, "pages": pages, "scans": scans,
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
    use foundation_shared_kernel::document_key;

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
    fn a_paper_of_a_sale_still_open_is_owed_once_until_it_is_checked_by_these_rules(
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
            &["1 AS onbid_pbanc_no, '[{\"atchFileNm\": \"n\", \"sha256\": \"n\", \"media_format\": \"pdf\", \"size_bytes\": 3}, {\"atchFileNm\": \"w\", \"sha256\": \"w\", \"media_format\": \"hwp\", \"size_bytes\": 3}]' AS atch_file_list_json"],
        );
        hold(
            &mut at,
            &SILVER_COURT_AUCTION_ITEM,
            &[
                "'B' AS court_office_code, 'today' AS case_no, 'Y' AS item_in_progress_yn, DATE '2099-01-08' AS sale_date",
                "'B' AS court_office_code, 'held' AS case_no, 'Y' AS item_in_progress_yn, DATE '2099-01-07' AS sale_date",
            ],
        );
        hold(
            &mut at,
            &SILVER_COURT_AUCTION_APPRAISAL_REPORT,
            &[
                "'B' AS court_office_code, 'today' AS case_no, 'r' AS sha256, 'pdf' AS media_format",
                "'B' AS court_office_code, 'held' AS case_no, 'h' AS sha256, 'pdf' AS media_format",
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
        // 00:30 of the 8th in Korea, where a sale is held.
        let now = "2099-01-07T15:30:00Z".parse()?;
        let owed = |at: &HashMap<&str, String>| -> anyhow::Result<Vec<String>> {
            stage
                .json_rows(&owed_sql(now, at)?)?
                .iter()
                .map(|row| Ok(serde_json::from_str::<Paper>(row)?.sha256))
                .collect()
        };
        assert_eq!(owed(&at)?, ["r", "s", "a", "n", "q"]);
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
        assert_eq!(owed(&at)?, ["r", "s", "n"]);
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
        let row = |line: JsonValue| check_row(&paper, &line, "2099-01-01T00:00:00Z");
        let path = root.path().join("rows.jsonl");
        std::fs::write(
            &path,
            format!(
                "{}\n{}\n",
                row(json!({"outcome": "shown", "page_count": 3, "scan_count": 0,
                           "shown_sha256": "b", "shown_size_bytes": 9})),
                row(json!({"outcome": "withheld", "page_count": 3, "scan_count": 0})),
            ),
        )?;
        let columns: Vec<String> = SILVER_MEDIA_PAPER_CHECK
            .columns
            .iter()
            .map(|column| column.name.to_owned())
            .collect();
        assert_eq!(
            stage_run_rows(&stage, &SILVER_MEDIA_PAPER_CHECK, &columns, &path, "r1")?,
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
                json!({"outcome": "shown", "run_id": "r1", "shown_sha256": "b", "shown_size_bytes": 9}),
                json!({"outcome": "withheld", "run_id": "r1", "shown_sha256": null, "shown_size_bytes": null}),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_page_withheld_and_the_paper_itself_are_not_among_the_documents() -> anyhow::Result<()>
    {
        let root = tempfile::tempdir()?;
        let store = root.path().join("store");
        let storage = FileObjectStorage::new(&store)?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let left = |bytes: &[u8]| -> anyhow::Result<String> {
            let name = Sha256Hex::of(bytes).as_str().to_owned();
            std::fs::write(root.path().join(format!("{name}.pdf")), bytes)?;
            Ok(name)
        };
        let shown = left(b"%PDF-1.7 the pages that may be shown")?;
        let withheld = left(b"%PDF-1.7 withheld")?;
        let paper = Paper {
            sha256: left(b"%PDF-1.7 a paper")?,
            media_format: "pdf".to_owned(),
        };
        for line in [
            json!({"outcome": "shown", "shown_sha256": shown}),
            json!({"outcome": "withheld", "shown_sha256": withheld}),
            json!({"outcome": "unread"}),
        ] {
            store_shown(&paper, &line, root.path(), &prefix, &storage).await?;
        }
        let whole = json!({"outcome": "shown", "shown_sha256": paper.sha256});
        assert!(store_shown(&paper, &whole, root.path(), &prefix, &storage)
            .await
            .is_err());
        let documents = std::fs::read_dir(store.join("media/document/sha256"))?
            .map(|file| Ok(file?.file_name().to_string_lossy().into_owned()))
            .collect::<anyhow::Result<Vec<String>>>()?;
        assert_eq!(documents, [format!("{shown}.pdf")]);
        Ok(())
    }

    #[tokio::test]
    async fn a_paper_shown_is_the_file_it_names_among_the_documents_the_lane_may_write(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path().join("store"))?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let bytes = b"%PDF-1.7 synthetic";
        let paper = Paper {
            sha256: Sha256Hex::of(bytes).as_str().to_owned(),
            media_format: "pdf".to_owned(),
        };
        let another = b"%PDF-1.7 another";
        assert!(
            store_document(&paper.sha256, another.to_vec(), &prefix, &storage)
                .await
                .is_err()
        );
        let shown = document_key(&prefix, &Sha256Hex::of(bytes))?;
        assert!(storage.read_object_sha256(shown.as_str()).await?.is_none());
        store_document(&paper.sha256, bytes.to_vec(), &prefix, &storage).await?;
        assert!(storage.read_object_sha256(shown.as_str()).await?.is_some());
        let keys = paper.keys(&prefix)?;

        let platform = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let contract: JsonValue = serde_json::from_slice(&std::fs::read(
            platform.join("config/aws-platform.contract.json"),
        )?)?;
        let lane = &contract["collect"]["lanes"]["media_paper_check"];
        for (may, key) in [
            ("read_prefixes", keys.received.as_str()),
            ("read_prefixes", keys.photos.as_str()),
            ("write_prefixes", shown.as_str()),
        ] {
            assert!(
                lane[may]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(JsonValue::as_str)
                    .any(|prefix| key.starts_with(prefix)),
                "{may} {key}"
            );
        }
        // The edge serves every file among the documents, so only what checks a file first may write there.
        let writers: Vec<&str> = contract["collect"]["lanes"]
            .as_object()
            .context("the contract names no lane")?
            .iter()
            .filter(|(_, lane)| {
                lane["write_prefixes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(JsonValue::as_str)
                    .any(|may| shown.as_str().starts_with(may))
            })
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
