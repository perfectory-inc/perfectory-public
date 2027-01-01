//! `run-complex-document-facts`: each complex's 용지별 면적 as its newest notices print it, the 관리
//! 구역별 면적 of its 관리기본계획 as a table of its own, and the page of the same documents that prints
//! the 유치업종, as the Dagster lane `complex_document_facts`.
//!
//! A complex is owed a read when its newest notice, the register's area of it or the reading rules
//! are not the ones its row of `gold.industrial_complex_document_fact` was read with; nothing else is kept.
//! The owed complexes are read a batch at a time by the intelligence platform's reader
//! (`document_text.area_run`, a child process of this image), which opens a complex's notices
//! newest first and stops at the first table that proves itself. The pages of the table and of the
//! industries come back as small PDFs of their own, which are what a screen opens: they are stored where
//! the edge serves from, and the notice itself stays where it is. Each batch is one append, so
//! a run that was stopped goes on where it was. A complex whose notice did not come keeps its row
//! and is named to a person (`findings.to_see`); the others are published. How a table stands
//! against the register is said at the export
//! (`industrial_complex_gold_profile_export/document_facts.rs`), not here.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use foundation_outbox::object_storage::R2ObjectStorageConfig;
use foundation_outbox::{ObjectStorageService, R2ObjectStorage};
use foundation_publisher_core::code_change;
use foundation_publisher_silver::{
    duckdb_parquet_stage::rows_at,
    intelligence_documents_stage::{media_key, ATTACHMENT_TABLE, COMPLEX_FACTS, DETAIL_TABLE},
};
use foundation_shared_kernel::{settings, MediaFormat, ObjectKeyPrefix};
use lakehouse_infrastructure::{IcebergRestCatalog, SnapshotPin};
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use crate::complex_catalog_current;
use crate::document_words::{rules_and_tools, store_cut, Words};
use crate::intelligence_documents_load::{media_prefix, Lakehouse};
use crate::silver_load_lane::{contract, head};

/// The versions of the reader's rules (`document_text/area_table.py` with `area_run.py`,
/// `industry_page.py`, and `excerpt.py`) with that of what they ask (`document_words.rs`): raised with them, it goes
/// through every complex again. Those of [`KINDS`] come first, and are stated once the intelligence contract's hand check names them (`stated_kinds`).
pub(crate) const CODE_VERSION: &str =
    rules_and_tools!("land-use-area.v3+industry-page.v5+excerpt.v6");
/// The values read of a complex, by their name in the contract and in the document.
const KINDS: [&str; 1] = ["land_use_area"];
/// The 구역 of its 관리기본계획, read by the rules of [`KINDS`] and admitted with them. It counts something
/// else than the 용지 of the first, so neither stands for the other.
const ZONES: &str = "management_zone_area";
/// Where a reader's line keeps the table of [`ZONES`].
const ZONES_READ: &str = "zones";
/// The pages of the newest notice that print a complex's 유치업종: a place to open, which states nothing a hand check admits.
const INDUSTRY_PAGE: &str = "industry_page";
/// The newest notice after the one a kind was read from that may say otherwise, and why it is not that one:
/// it could not be read (`unread`), or its table is of another area (`other_area`).
const NEWER_UNREAD: &str = "newer_unread";
/// The pages a kind was read on, cut out of its notice (`excerpt.py`); absent when a page is not to be
/// shown or does not come out as it was.
const EXCERPT: &str = "excerpt";
const EXCERPT_FORMAT: MediaFormat = MediaFormat::Pdf;
/// Of 2,294 excerpts the largest is 1.5 MB (2026-12-27).
const EXCERPT_MAX_BYTES: u64 = 32 << 20;

/// The lane's environment prefix (contract collect.command_env_prefixes).
const PREFIX: &str = "FOUNDATION_PLATFORM_COMPLEX_DOCUMENT_FACTS";
/// An address outlives the batch it is read in, and so does the hour's key that signs it, asked for
/// anew by each batch.
const ADDRESS_SECONDS: u64 = 3000;
/// How many complexes one append holds: under an hour of four cores.
const COMPLEXES_PER_BATCH: usize = 48;

type Row = JsonMap<String, JsonValue>;

/// A notice's attachment as the plan and the served source name it.
#[derive(Clone, Debug)]
struct Attachment {
    notice_sequence: i64,
    sha256: String,
    media_format: String,
    file_title: Option<String>,
    size_bytes: i64,
    /// The other complexes whose notices hold the same file, as the reader tells their parts of it from this one's.
    others: Vec<JsonValue>,
}

/// A complex owed a read: its name and the area it is held to, and its attachments, newest notice first.
struct Owed {
    code: String,
    name: String,
    official_area_m2: f64,
    attachments: Vec<Attachment>,
}

fn text<'a>(row: &'a Row, name: &str) -> Option<&'a str> {
    row.get(name)
        .and_then(JsonValue::as_str)
        .filter(|value| !value.is_empty())
}

fn whole(row: &Row, name: &str) -> Option<i64> {
    let value = row.get(name)?;
    value.as_i64().or_else(|| value.as_str()?.parse().ok())
}

/// Whether the hand check admits what the rules read of `kind`.
fn is_stated(gate: &[JsonValue], kind: &str) -> bool {
    gate.iter().any(|admitted| admitted["fact_kind"] == kind)
}

/// What a complex's row was read with: its newest notice, the register's area, the rules, and the kinds
/// it could state.
fn read_with(newest_notice: i64, official_area_m2: f64, gate: &[JsonValue]) -> JsonValue {
    json!({
        "stated": KINDS.iter().filter(|kind| is_stated(gate, kind)).collect::<Vec<_>>(),
        "newest_notice_sequence": newest_notice,
        "official_area_m2": official_area_m2,
        "extractor_version": CODE_VERSION,
    })
}

/// Each complex but `code` of `holders`: its name, its area, and whether it is `kin` (the whole, or a part of the same).
fn others(code: &str, holders: &BTreeSet<&str>, catalog: &HashMap<&str, &Row>) -> Vec<JsonValue> {
    let family = |code: &str| {
        let row = catalog.get(code)?;
        text(row, "parent_official_complex_code").or(text(row, "official_complex_code"))
    };
    holders
        .iter()
        .filter(|holder| **holder != code)
        .filter_map(|holder| {
            let row = catalog.get(holder)?;
            let area = text(row, "official_area_sqm").and_then(|area| area.parse::<f64>().ok());
            Some(json!({
                "name": text(row, "name"),
                "official_area_m2": area.unwrap_or_default(),
                "kin": family(holder) == family(code),
            }))
        })
        .collect()
}

/// The complexes whose row was not read with what is there now.
fn owed(
    catalog: &[Row],
    attachments: &[Row],
    held: &[Row],
    formats: &[String],
    gate: &[JsonValue],
) -> Vec<Owed> {
    let mut files: HashMap<&str, Vec<Attachment>> = HashMap::new();
    let mut holders: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    let by_code: HashMap<&str, &Row> = catalog
        .iter()
        .filter_map(|row| Some((text(row, "official_complex_code")?, row)))
        .collect();
    for row in attachments {
        let (Some(code), Some(sha256), Some(format), Some(notice_sequence)) = (
            text(row, "official_complex_code"),
            text(row, "sha256"),
            text(row, "media_format"),
            whole(row, "notice_sequence"),
        ) else {
            continue;
        };
        if !formats.iter().any(|read| read == format) {
            continue;
        }
        holders.entry(sha256).or_default().insert(code);
        files.entry(code).or_default().push(Attachment {
            notice_sequence,
            sha256: sha256.to_owned(),
            media_format: format.to_owned(),
            file_title: text(row, "file_title").map(ToOwned::to_owned),
            size_bytes: whole(row, "size_bytes").unwrap_or(i64::MAX),
            others: Vec::new(),
        });
    }
    let held: HashMap<&str, JsonValue> = held
        .iter()
        .filter_map(|row| {
            let document: JsonValue =
                serde_json::from_str(text(row, "document_facts_json")?).ok()?;
            Some((
                text(row, "official_complex_code")?,
                document["read_with"].clone(),
            ))
        })
        .collect();
    let mut owed: Vec<Owed> = catalog
        .iter()
        .filter_map(|row| {
            let code = text(row, "official_complex_code")?;
            let official_area_m2 = text(row, "official_area_sqm")?.parse::<f64>().ok()?;
            let mut attachments = files.remove(code)?;
            // A notice's short text before its long drawings, and a file two notices share once,
            // under the newer.
            attachments.sort_by(|a, b| {
                (b.notice_sequence, a.size_bytes, &a.sha256).cmp(&(
                    a.notice_sequence,
                    b.size_bytes,
                    &b.sha256,
                ))
            });
            let mut seen = std::collections::HashSet::new();
            attachments.retain(|file| seen.insert(file.sha256.clone()));
            let now = read_with(attachments[0].notice_sequence, official_area_m2, gate);
            let last = held.get(code).unwrap_or(&JsonValue::Null);
            let owes = code_change::moved(last["extractor_version"].as_str(), CODE_VERSION)
                || *last != now;
            if official_area_m2 <= 0.0 || !owes {
                return None;
            }
            for file in &mut attachments {
                file.others = others(code, &holders[file.sha256.as_str()], &by_code);
            }
            Some(Owed {
                code: code.to_owned(),
                name: text(row, "name").unwrap_or_default().to_owned(),
                official_area_m2,
                attachments,
            })
        })
        .collect();
    owed.sort_by(|a, b| a.code.cmp(&b.code));
    owed
}

/// The document a complex's line is about: the one its table was read from, else the one the
/// search ended at, else its newest notice's first.
fn document<'a>(owed: &'a Owed, line: &JsonValue) -> &'a Attachment {
    let named = if line["outcome"] == "read" {
        line["sha256"].as_str()
    } else {
        ended_at_a_plan(line).and_then(|last| last["sha256"].as_str())
    };
    owed.attachments
        .iter()
        .find(|file| Some(file.sha256.as_str()) == named)
        .unwrap_or(&owed.attachments[0])
}

/// A notice by its name, as the profile gives it.
fn notice(sequence: i64, notices: &HashMap<i64, Row>) -> JsonValue {
    let notice = notices.get(&sequence);
    let said = |name: &str| notice.and_then(|row| text(row, name));
    json!({
        "notice_sequence": sequence,
        "notice_number": said("notice_number"),
        "notice_title": said("notice_title"),
        "notice_date": said("notice_date"),
    })
}

/// The notice attachment a kind was read from.
fn source(file: &Attachment, notices: &HashMap<i64, Row>) -> JsonValue {
    let mut source = notice(file.notice_sequence, notices);
    source["sha256"] = json!(file.sha256);
    source["media_format"] = json!(file.media_format);
    source["file_title"] = json!(file.file_title);
    source
}

/// The parts of a reader's line that each name the notice's file they were read in, and an excerpt of it.
fn parts_of(line: &JsonValue) -> impl Iterator<Item = &JsonValue> {
    let ended = line["before"].as_array().and_then(|before| before.last());
    [
        Some(line),
        Some(&line[ZONES_READ]),
        Some(&line[INDUSTRY_PAGE]),
        ended,
    ]
    .into_iter()
    .flatten()
}

/// The excerpts a reader's line names: the industries' and the tables'.
fn excerpts_of(line: &JsonValue) -> BTreeSet<&str> {
    parts_of(line)
        .filter_map(|part| part[EXCERPT]["sha256"].as_str())
        .collect()
}

/// Stores the excerpts of `lines` where the edge serves documents from, each once, before the rows that name them, and
/// nothing else: not a page the reader withheld, which no line names, nor a notice's own file.
async fn store_excerpts<'a>(
    lines: impl Iterator<Item = &'a JsonValue>,
    folder: &Path,
    prefix: &ObjectKeyPrefix,
    storage: &dyn ObjectStorageService,
) -> anyhow::Result<()> {
    let lines: Vec<&JsonValue> = lines.collect();
    let whole: BTreeSet<&str> = lines
        .iter()
        .flat_map(|line| parts_of(line))
        .filter_map(|part| part["sha256"].as_str())
        .collect();
    let named: BTreeSet<&str> = lines.iter().flat_map(|line| excerpts_of(line)).collect();
    for sha256 in named {
        ensure!(
            !whole.contains(sha256),
            "the reader's excerpt {sha256} is the notice's own file"
        );
        let path = folder.join(format!("{sha256}.{}", EXCERPT_FORMAT.extension()));
        ensure!(
            std::fs::metadata(&path).map_or(0, |file| file.len()) <= EXCERPT_MAX_BYTES,
            "the reader's excerpt {sha256} is larger than an excerpt is"
        );
        store_cut(sha256, folder, prefix, storage).await?;
    }
    Ok(())
}

/// The attachment a part of the reader's line names.
fn own<'a>(owed: &'a Owed, part: &JsonValue) -> anyhow::Result<&'a Attachment> {
    owed.attachments
        .iter()
        .find(|file| part["sha256"] == file.sha256.as_str())
        .with_context(|| format!("{}: a document read is not its own", owed.code))
}

/// The notice that prints the industries of a complex and its pages that do, as its row keeps the reader's `page`: a notice
/// with no pages names them where they are not known to be this complex's, or not to be shown.
fn industries(
    owed: &Owed,
    page: &JsonValue,
    notices: &HashMap<i64, Row>,
) -> anyhow::Result<JsonValue> {
    let mut industries = json!({ "source": source(own(owed, page)?, notices) });
    if !page[EXCERPT].is_null() {
        ensure!(
            page[EXCERPT]["pages"]
                .as_array()
                .is_some_and(|pages| !pages.is_empty()),
            "{}: the industries' excerpt names no page",
            owed.code
        );
        industries[EXCERPT] = page[EXCERPT].clone();
    }
    Ok(with_newer_unread(industries, page, notices))
}

/// `kind` with the newest of the notices the reader's `said` lists after its own. The reader goes by their
/// numbers, which are the source's own order: one numbered later may be dated no later, and is not newer.
fn with_newer_unread(
    mut kind: JsonValue,
    said: &JsonValue,
    notices: &HashMap<i64, Row>,
) -> JsonValue {
    let of = kind["source"]["notice_date"].as_str();
    let newest = said[NEWER_UNREAD]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|said| {
            let sequence = said["notice_sequence"].as_i64()?;
            let mut newer = notice(sequence, notices);
            newer["because"] = said["because"].clone();
            let date = newer["notice_date"].as_str().map(str::to_owned);
            let is_newer = of.zip(date.as_deref()).is_none_or(|(of, date)| date > of);
            is_newer.then_some(((date, sequence), newer))
        })
        .max_by(|(one, _), (other, _)| one.cmp(other));
    if let Some((_, newest)) = newest {
        kind[NEWER_UNREAD] = newest;
    }
    kind
}

/// The areas of a complex as its row keeps them: the notice, and the reader's `table` when it proved one.
fn area(
    file: &Attachment,
    table: Option<&JsonValue>,
    notices: &HashMap<i64, Row>,
) -> anyhow::Result<JsonValue> {
    let mut area = json!({ "source": source(file, notices), "facts": [] });
    let Some(table) = table else {
        return Ok(area);
    };
    let rows = table["rows"].as_array().filter(|rows| !rows.is_empty());
    let rows = rows.context("the reader's table has no rows")?;
    ensure!(
        table["total_m2"].is_number(),
        "the reader's table has no total"
    );
    area["facts"] = rows
        .iter()
        .map(|row| {
            json!({
                "value": {
                    "label": row["label"], "parent": row["parent"],
                    "area_m2": row["area_m2"], "ratio_pct": row["ratio_pct"],
                },
                "page_number": table["page_number"],
                "quote": format!("{} {}", row["label"].as_str().unwrap_or_default(), row["area_m2"]),
                "method": "rule", "page_method": "text_layer", "check": "table_total",
            })
        })
        .collect();
    for name in ["plan", "total_m2", "replaced_m2"] {
        area[name] = table[name].clone();
    }
    if !table[EXCERPT].is_null() {
        area[EXCERPT] = table[EXCERPT].clone();
    }
    Ok(area)
}

/// The document whose newer plan ended the search, when one did.
fn ended_at_a_plan(line: &JsonValue) -> Option<&JsonValue> {
    let last = line["before"].as_array()?.last()?;
    last["outcome"]
        .as_str()?
        .starts_with("newer_plan")
        .then_some(last)
}

/// The row of `gold.industrial_complex_document_fact` a reader's line becomes.
fn fact_row(
    owed: &Owed,
    line: &JsonValue,
    notices: &HashMap<i64, Row>,
    gate: &[JsonValue],
    now: &str,
) -> anyhow::Result<JsonValue> {
    // The table itself: the one read, or the newer plan of another area.
    let table = if line["outcome"] == "read" {
        Some(line)
    } else {
        ended_at_a_plan(line).filter(|last| last["outcome"] == "newer_plan_other_area")
    };
    let land_use = area(document(owed, line), table, notices)
        .with_context(|| format!("{}: its 용지", owed.code))?;
    let land_use = with_newer_unread(land_use, line, notices);
    let zones = &line[ZONES_READ];
    let mut read = Row::new();
    // A notice that states a plan is named even when the plan could not be read; one that states none is
    // not, beside the 구역 it states.
    if table.is_some() || zones.is_null() || ended_at_a_plan(line).is_some() {
        read.insert(KINDS[0].to_owned(), land_use);
    }
    if !zones.is_null() {
        let area = area(own(owed, zones)?, Some(zones), notices)
            .with_context(|| format!("{}: its 구역", owed.code))?;
        read.insert(ZONES.to_owned(), with_newer_unread(area, zones, notices));
    }
    // What no hand check has admitted yet is kept apart: a person checks it there, and no screen reads it.
    let (mut kinds, unmeasured): (Row, Row) =
        read.into_iter().partition(|_| is_stated(gate, KINDS[0]));
    let fact_count: usize = kinds
        .values()
        .filter_map(|kind| kind["facts"].as_array())
        .map(Vec::len)
        .sum();
    let page = &line[INDUSTRY_PAGE];
    if !page.is_null() {
        kinds.insert(INDUSTRY_PAGE.to_owned(), industries(owed, page, notices)?);
    }
    let excerpts: Vec<JsonValue> = excerpts_of(line)
        .iter()
        .map(|sha256| json!({ "sha256": sha256, "media_format": EXCERPT_FORMAT.extension() }))
        .collect();
    let document = json!({
        "schema": "complex-document-facts.v1",
        "read_with": read_with(
            owed.attachments[0].notice_sequence,
            owed.official_area_m2,
            gate,
        ),
        "kinds": kinds,
        "unmeasured": unmeasured,
        "excerpts": excerpts,
    });
    Ok(json!({
        "official_complex_code": owed.code,
        "document_facts_json": document.to_string(),
        "fact_count": fact_count,
        "fact_extractor_version": CODE_VERSION,
        "accuracy_gate_json": JsonValue::from(gate).to_string(),
        "folded_at_utc": now,
    }))
}

/// What `now` says otherwise than `last`, two documents of one complex: each kind whose notice or values moved, and
/// `<kind>.excerpt` where the pages it shows did. The name of an excerpt's file is not compared.
fn said_otherwise(last: &JsonValue, now: &JsonValue) -> BTreeSet<String> {
    let said = |document: &JsonValue| -> BTreeMap<String, JsonValue> {
        let mut said = BTreeMap::new();
        for (kind, of) in document["kinds"].as_object().into_iter().flatten() {
            let mut of = of.clone();
            if let Some(mut pages) = of.as_object_mut().and_then(|of| of.remove(EXCERPT)) {
                if let Some(pages) = pages.as_object_mut() {
                    pages.remove("sha256");
                }
                said.insert(format!("{kind}.{EXCERPT}"), pages);
            }
            said.insert(kind.clone(), of);
        }
        said
    };
    let (last, now) = (said(last), said(now));
    last.keys()
        .chain(now.keys())
        .filter(|kind| last.get(*kind) != now.get(*kind))
        .cloned()
        .collect()
}

/// The hand checks that admit what the rules read, one of each kind whose check is of this version of
/// its rule and passes.
fn stated_kinds(extraction: &JsonValue) -> Vec<JsonValue> {
    let gate = &extraction["accuracy_gate"];
    let number = |value: &JsonValue| value.as_f64().unwrap_or(f64::NAN);
    KINDS
        .into_iter()
        .zip(CODE_VERSION.split('+'))
        .filter_map(|(kind, version)| {
            let measured = gate["measured"].as_array()?.iter().find(|row| {
                row["fact_kind"] == kind
                    && row["method"] == "rule"
                    && row["page_method"] == "text_layer"
                    && row["extractor_version"] == version
            })?;
            let checked = number(&measured["checked"]);
            (checked >= number(&gate["hand_checked_sample_min"])
                && number(&measured["correct"]) >= checked * number(&gate["min_precision"]))
            .then(|| {
                json!({
                    "fact_kind": kind, "method": "rule", "page_method": "text_layer",
                    "checked": measured["checked"], "correct": measured["correct"],
                })
            })
        })
        .collect()
}

/// A table's current rows at its head; none for a table with no snapshot.
async fn current(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Vec<Row>> {
    let contract = contract(table.as_str())?;
    let Some(snapshot) = head(catalog, table).await? else {
        return Ok(Vec::new());
    };
    let rows = rows_at(contract, SnapshotPin::head(snapshot))?;
    Ok(contract.current_rows(&rows)?.into_iter().cloned().collect())
}

/// The reader's plan of a batch, each attachment with an address its bytes are fetched from.
async fn write_plan(
    media: &R2ObjectStorage,
    prefix: &str,
    batch: &[Owed],
    path: &Path,
) -> anyhow::Result<()> {
    let mut lines = String::new();
    for complex in batch {
        let mut attachments = Vec::with_capacity(complex.attachments.len());
        for file in &complex.attachments {
            let key = media_key(prefix, &file.sha256, &file.media_format)?;
            let address = media
                .signed_get_address(&key, ADDRESS_SECONDS)
                .await
                .context("a notice's address could not be signed")?;
            attachments.push(json!({
                "sha256": file.sha256, "media_format": file.media_format,
                "notice_sequence": file.notice_sequence, "url": address, "others": file.others,
            }));
        }
        lines.push_str(
            &json!({
                "official_complex_code": complex.code,
                "name": complex.name,
                "official_area_m2": complex.official_area_m2,
                "attachments": attachments,
            })
            .to_string(),
        );
        lines.push('\n');
    }
    std::fs::write(path, lines).with_context(|| format!("cannot write {}", path.display()))
}

/// Runs the reader over a plan and returns its lines by complex.
async fn read(
    plan: &Path,
    out: &Path,
    excerpts: &Path,
    words: &Path,
) -> anyhow::Result<HashMap<String, JsonValue>> {
    let jobs = std::thread::available_parallelism()?;
    let status = tokio::process::Command::new(settings::required(&format!("{PREFIX}_PYTHON"))?)
        .args(["-m", "document_text.area_run", "--plan"])
        .arg(plan)
        .arg("--out")
        .arg(out)
        .arg("--excerpts")
        .arg(excerpts)
        .arg("--words")
        .arg(words)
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
            let code = line["official_complex_code"]
                .as_str()
                .context("a reader's line names no complex")?
                .to_owned();
            Ok((code, line))
        })
        .collect()
}

/// Reads every owed complex and appends its row.
pub(crate) async fn run() -> anyhow::Result<()> {
    let setting = |name: &str| settings::required(&format!("{PREFIX}_{name}"));
    let extraction: JsonValue = serde_json::from_slice(&std::fs::read(setting("EXTRACTION")?)?)
        .context("the intelligence contract is not JSON")?;
    let formats: Vec<String> = ["pdf_formats", "converted_formats"]
        .iter()
        .flat_map(|name| extraction["document_text"][name].as_array())
        .flatten()
        .filter_map(|format| format.as_str().map(ToOwned::to_owned))
        .collect();
    let gate = stated_kinds(&extraction);
    let prefix = media_prefix(Path::new(&setting("PLATFORM_DIR")?), &extraction)?;
    let directory = PathBuf::from(setting("WORK_ROOT")?);
    let excerpts = directory.join("excerpts");
    let media_root = ObjectKeyPrefix::parse(&prefix)?;
    let lakehouse = Lakehouse::open(&directory, &[COMPLEX_FACTS.as_str()]).await?;

    let versions = complex_catalog_current::versions_contract()?;
    let catalog = match head(&lakehouse.catalog, versions.table_name).await? {
        Some(snapshot) => {
            complex_catalog_current::current_rows(&rows_at(versions, SnapshotPin::head(snapshot))?)?
        }
        None => Vec::new(),
    };
    let attachments = current(&lakehouse.catalog, ATTACHMENT_TABLE).await?;
    let notices: HashMap<i64, Row> = current(&lakehouse.catalog, DETAIL_TABLE)
        .await?
        .into_iter()
        .filter_map(|row| Some((whole(&row, "notice_sequence")?, row)))
        .collect();
    let held = current(&lakehouse.catalog, COMPLEX_FACTS).await?;
    let last_said: HashMap<&str, &str> = held
        .iter()
        .filter_map(|row| {
            Some((
                text(row, "official_complex_code")?,
                text(row, "document_facts_json")?,
            ))
        })
        .collect();
    let mut owed = owed(&catalog, &attachments, &held, &formats, &gate);
    let all = owed.len();
    if let Some(limit) = settings::one(&format!("{PREFIX}_MAX_COMPLEXES"))? {
        owed.truncate(limit.parse().context("MAX_COMPLEXES is a whole number")?);
    }

    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let (mut zones, mut industry_pages, mut excerpts_named) = (0_usize, 0_usize, 0_usize);
    let mut newer_unread = BTreeMap::from([(KINDS[0], 0_usize), (ZONES, 0), (INDUSTRY_PAGE, 0)]);
    let mut otherwise: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut unreachable: BTreeMap<&str, String> = BTreeMap::new();
    for (number, batch) in owed.chunks(COMPLEXES_PER_BATCH).enumerate() {
        let plan = directory.join(format!("plan-{number}.jsonl"));
        // An address dies with the key pair that signed it, which lives an hour: each batch asks for its own.
        let reader =
            R2ObjectStorage::from_config(R2ObjectStorageConfig::lakehouse_reader_from_env()?);
        write_plan(&reader, &prefix, batch, &plan).await?;
        let words = Words::bring(
            directory.join(format!("words-{number}")),
            &media_root,
            batch
                .iter()
                .flat_map(|complex| &complex.attachments)
                .map(|file| file.sha256.clone())
                .collect(),
            &reader,
            &R2ObjectStorage::from_env()?,
        )
        .await?;
        let read_to = directory.join(format!("read-{number}.jsonl"));
        let lines = read(&plan, &read_to, &excerpts, words.folder()).await?;
        let media = R2ObjectStorage::from_env()?;
        store_excerpts(lines.values(), &excerpts, &media_root, &media).await?;
        words.keep(&media).await?;
        std::fs::remove_dir_all(&excerpts)?;
        let now = chrono::Utc::now();
        let mut rows = String::new();
        for complex in batch {
            let line = lines
                .get(&complex.code)
                .with_context(|| format!("the reader said nothing of {}", complex.code))?;
            // Its row stays as it was, so the next run owes it still.
            if line["outcome"] == "unreachable" {
                let because = line["because"].as_str().unwrap_or("no reason said");
                unreachable.insert(
                    &complex.code,
                    format!("a notice did not download: {because}"),
                );
                continue;
            }
            *outcomes.entry(outcome(line)).or_default() += 1;
            industry_pages += usize::from(!line[INDUSTRY_PAGE].is_null());
            zones += usize::from(!line[ZONES_READ].is_null());
            for (kind, said) in [
                (KINDS[0], line),
                (ZONES, &line[ZONES_READ]),
                (INDUSTRY_PAGE, &line[INDUSTRY_PAGE]),
            ] {
                *newer_unread.entry(kind).or_default() +=
                    usize::from(!said[NEWER_UNREAD].is_null());
            }
            excerpts_named += excerpts_of(line).len();
            let at = now.format("%Y-%m-%dT%H:%M:%SZ").to_string();
            let row = fact_row(complex, line, &notices, &gate, &at)?;
            if let Some(last) = last_said.get(complex.code.as_str()) {
                let now = row["document_facts_json"].as_str().unwrap_or_default();
                for kind in
                    said_otherwise(&serde_json::from_str(last)?, &serde_json::from_str(now)?)
                {
                    otherwise.entry(kind).or_default().push(&complex.code);
                }
            }
            rows.push_str(&row.to_string());
            rows.push('\n');
        }
        // Nothing of a whole batch came: the way to the files is broken, not a file.
        if rows.is_empty() {
            break;
        }
        let path = directory.join(format!("rows-{number}.jsonl"));
        std::fs::write(&path, rows)?;
        let run_id = now.format("%Y%m%dT%H%M%SZ").to_string();
        lakehouse.append_run(COMPLEX_FACTS, &path, &run_id).await?;
    }
    let read: usize = outcomes.values().sum();
    let mut summary = json!({
        "extractor_version": CODE_VERSION,
        "owed": all, "read": read, "outcomes": outcomes, "zones": zones, "industry_pages": industry_pages,
        "newer_unread": newer_unread, "excerpts": excerpts_named, "said_otherwise": otherwise,
        "findings": { "to_see": unreachable },
    });
    // A row names the rules it was read with, so a code change that is not theirs owes nothing.
    if let Some(version) = code_change::rebuild()?.filter(|_| all == read) {
        summary[code_change::REBUILT_UNDER] = version.into();
    }
    println!("complex-document-facts {summary}");
    foundation_publisher_core::pipes::outcome(
        if read == 0 { "unchanged" } else { "changed" },
        Some(&summary),
    );
    Ok(())
}

/// `read`, or why a complex has no table: what its search ended at, else the likeliest reason.
fn outcome(line: &JsonValue) -> String {
    if line["outcome"] == "read" {
        return "read".to_owned();
    }
    let before: Vec<&str> = line["before"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|document| document["outcome"].as_str())
        .collect();
    [
        "newer_plan_other_area",
        "newer_plan_unread",
        "other_area",
        "scan",
        "too_slow",
        "failed",
        "no_table",
    ]
    .into_iter()
    .find(|reason| before.contains(reason))
    .unwrap_or("no_document")
    .to_owned()
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::FileObjectStorage;
    use foundation_publisher_silver::{
        duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::stage_run_rows,
    };

    use foundation_shared_kernel::Sha256Hex;

    use super::*;

    fn rows(value: &JsonValue) -> Vec<Row> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row.as_object().cloned())
            .collect()
    }

    fn file(notice: i64, sha256: &str, size: i64) -> JsonValue {
        json!({"official_complex_code": "999990", "notice_sequence": notice, "sha256": sha256,
               "media_format": "pdf", "file_title": "t", "size_bytes": size})
    }

    fn planned(attachments: &JsonValue, held: &JsonValue) -> Vec<Owed> {
        let catalog = json!([
            {"official_complex_code": "999990", "name": "one", "official_area_sqm": "1000.00"},
            {"official_complex_code": "999991", "name": "two", "official_area_sqm": "1000.00"},
            {"official_complex_code": "999992", "name": "part", "official_area_sqm": "300.00", "parent_official_complex_code": "999990"},
        ]);
        owed(
            &rows(&catalog),
            &rows(attachments),
            &rows(held),
            &["pdf".to_owned()],
            &gate(&["land_use_area"]),
        )
    }

    fn gate(kinds: &[&str]) -> Vec<JsonValue> {
        kinds
            .iter()
            .map(|kind| json!({"fact_kind": kind}))
            .collect()
    }

    #[test]
    fn a_notice_is_asked_at_the_key_it_is_stored_at_and_the_lane_may_read() -> anyhow::Result<()> {
        let platform = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |path: &str| -> anyhow::Result<JsonValue> {
            Ok(serde_json::from_slice(&std::fs::read(
                platform.join(path),
            )?)?)
        };
        let lanes = read("config/aws-platform.contract.json")?["collect"]["lanes"].clone();
        let extraction = read("../intelligence-platform/config/document-extraction.contract.json")?;
        let key = media_key(
            &media_prefix(&platform, &extraction)?,
            &"a".repeat(64),
            "hwp",
        )?;
        assert_eq!(key, format!("media/received/sha256/{}.hwp", "a".repeat(64)));
        // Its excerpts are stored where the edge serves them.
        for (may, at) in [
            ("read_prefixes", key.as_str()),
            ("write_prefixes", "media/document/sha256/"),
        ] {
            assert!(lanes["complex_document_facts"][may]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(JsonValue::as_str)
                .any(|prefix| at.starts_with(prefix)));
        }
        Ok(())
    }

    #[test]
    fn a_complex_is_read_again_only_when_its_notice_area_or_rules_moved() -> anyhow::Result<()> {
        let files = json!([
            file(7, "a", 9),
            file(8, "b", 9),
            file(8, "c", 1),
            file(8, "a", 5)
        ]);
        let first = planned(&files, &json!([]));
        assert_eq!(first.len(), 1, "a complex with no notice owes nothing");
        let order: Vec<&str> = first[0]
            .attachments
            .iter()
            .map(|f| f.sha256.as_str())
            .collect();
        assert_eq!(order, ["c", "a", "b"]);

        let line = json!({"outcome": "unread", "before": [{"outcome": "scan", "sha256": "c"}]});
        let held = fact_row(
            &first[0],
            &line,
            &HashMap::new(),
            &gate(&["land_use_area"]),
            "t",
        )?;
        assert!(planned(&files, &json!([held])).is_empty());
        // A kind the hand check admits since is stated by reading again.
        let before = fact_row(&first[0], &line, &HashMap::new(), &[], "t")?;
        assert_eq!(planned(&files, &json!([before])).len(), 1);
        let newer = json!([file(9, "d", 1), file(8, "b", 9)]);
        assert_eq!(planned(&newer, &json!([held])).len(), 1);
        Ok(())
    }

    #[test]
    fn a_file_names_the_other_complexes_that_hold_it() {
        let held_by = |code: &str| {
            let mut file = file(8, "a", 1);
            file["official_complex_code"] = json!(code);
            file
        };
        let files = json!([
            held_by("999990"),
            held_by("999991"),
            held_by("999992"),
            file(7, "b", 1)
        ]);
        let owed = planned(&files, &json!([]));
        let other = |name: &str, area: f64, kin: bool| json!({"name": name, "official_area_m2": area, "kin": kin});
        assert_eq!(owed[0].name, "one");
        assert_eq!(
            owed[0].attachments[0].others,
            [other("two", 1000.0, false), other("part", 300.0, true)]
        );
        assert!(owed[0].attachments[1].others.is_empty());
        assert_eq!(
            owed[2].attachments[0].others,
            [other("one", 1000.0, true), other("two", 1000.0, false)]
        );
    }

    #[test]
    fn a_row_carries_the_table_its_notice_and_the_plan_it_changes() -> anyhow::Result<()> {
        let owed = planned(&json!([file(8, "c", 1), file(7, "a", 9)]), &json!([]));
        let notices = HashMap::from([(
            7,
            rows(&json!([{"notice_number": "n", "notice_date": "2099-01-01"}])).remove(0),
        )]);
        let table = json!({
            "outcome": "newer_plan_other_area", "sha256": "a", "plan": "land_use_plan", "page_number": 3, "total_m2": 1100.0,
            "replaced_m2": [1000.0],
            "excerpt": {"sha256": "e1", "first_page": 3, "last_page": 4},
            "rows": [{"label": "산업시설용지", "parent": null, "depth": 0, "area_m2": 1100.0, "ratio_pct": 100.0}],
        });
        let mut line = json!({"outcome": "unread", "before": [{"outcome": "scan", "sha256": "c"}, table],
                   "industry_page": null});
        let row = fact_row(&owed[0], &line, &notices, &gate(&KINDS), "t")?;
        assert_eq!(row["fact_count"], 1);
        let document: JsonValue =
            serde_json::from_str(row["document_facts_json"].as_str().unwrap_or(""))?;
        let land_use = &document["kinds"]["land_use_area"];
        assert_eq!(land_use["source"]["sha256"], "a");
        assert_eq!(land_use["source"]["notice_date"], "2099-01-01");
        assert_eq!(land_use["replaced_m2"], json!([1000.0]));
        assert_eq!(land_use["plan"], "land_use_plan");
        assert_eq!(land_use["facts"][0]["page_number"], 3);
        assert_eq!(outcome(&line), "newer_plan_other_area");
        assert!(document["kinds"].get(INDUSTRY_PAGE).is_none());
        assert_eq!(land_use[EXCERPT]["last_page"], 4);
        assert_eq!(
            document["excerpts"],
            json!([{"sha256": "e1", "media_format": "pdf"}])
        );

        // The 구역 are a table of their own notice beside it, and alone when no notice stated a plan.
        let mut with_zones = line.clone();
        with_zones[ZONES_READ] = json!({
            "sha256": "c", "notice_sequence": 8, "plan": "management_plan", "page_number": 5, "total_m2": 1000.0,
            "replaced_m2": [], "excerpt": {"sha256": "e2", "first_page": 5, "last_page": 5},
            "rows": [{"label": "산업시설구역", "parent": null, "area_m2": 1000.0, "ratio_pct": 100.0}],
        });
        for (ended, kinds) in [
            ("newer_plan_other_area", vec!["land_use_area", ZONES]),
            ("no_table", vec![ZONES]),
        ] {
            with_zones["before"][1]["outcome"] = json!(ended);
            let row = fact_row(&owed[0], &with_zones, &notices, &gate(&KINDS), "t")?;
            let count = kinds.len();
            assert_eq!(row["fact_count"], count);
            let document: JsonValue =
                serde_json::from_str(row["document_facts_json"].as_str().unwrap_or(""))?;
            let held = document["kinds"].as_object().context("kinds")?;
            assert!(held.keys().eq(kinds), "{ended}");
            let zones = &document["kinds"][ZONES];
            assert_eq!(zones["source"]["notice_sequence"], 8);
            assert_eq!(zones["plan"], "management_plan");
            assert_eq!(zones[EXCERPT]["sha256"], "e2");
        }

        // The page of the industries is its own document's, and no table's hand check holds it back.
        line[INDUSTRY_PAGE] =
            json!({"sha256": "c", "media_format": "pdf", "notice_sequence": 8, "excerpt": null});
        for (admitted, fact_count) in [(gate(&[]), 0), (gate(&KINDS), 1)] {
            let row = fact_row(&owed[0], &line, &notices, &admitted, "t")?;
            assert_eq!(row["fact_count"], fact_count);
            let document: JsonValue =
                serde_json::from_str(row["document_facts_json"].as_str().unwrap_or(""))?;
            let page = &document["kinds"][INDUSTRY_PAGE];
            assert_eq!(page["source"]["notice_sequence"], 8);
            assert!(page.get(EXCERPT).is_none());
        }
        let mut cut = line.clone();
        cut[INDUSTRY_PAGE][EXCERPT] = json!({"sha256": "e3", "pages": [2, 5]});
        let row = fact_row(&owed[0], &cut, &notices, &[], "t")?;
        let document: JsonValue =
            serde_json::from_str(row["document_facts_json"].as_str().unwrap_or(""))?;
        assert_eq!(
            document["kinds"][INDUSTRY_PAGE][EXCERPT]["pages"],
            json!([2, 5])
        );
        cut[INDUSTRY_PAGE][EXCERPT]["pages"] = json!([]);
        assert!(fact_row(&owed[0], &cut, &notices, &[], "t").is_err());
        // The latest dated of the notices that could not be read is named beside it, unless none is newer.
        for (date, named) in [
            ("2099-01-02", true),
            ("2099-01-01", false),
            ("2098-12-31", false),
        ] {
            let mut line = line.clone();
            let said = |because: &str| json!([{"notice_sequence": 9, "because": because}, {"notice_sequence": 10, "because": "unread"}]);
            line[INDUSTRY_PAGE][NEWER_UNREAD] = said("unread");
            line[NEWER_UNREAD] = said("other_area");
            let dated = |date: &str| json!([{"notice_number": "n", "notice_date": date}]);
            let notices = HashMap::from([
                (7, rows(&dated("2099-01-01")).remove(0)),
                (8, rows(&dated("2099-01-01")).remove(0)),
                (9, rows(&dated(date)).remove(0)),
                (10, rows(&dated("2098-01-01")).remove(0)),
            ]);
            let row = fact_row(&owed[0], &line, &notices, &[], "t")?;
            let document: JsonValue =
                serde_json::from_str(row["document_facts_json"].as_str().unwrap_or(""))?;
            for (kind, because) in [
                (&document["kinds"][INDUSTRY_PAGE], "unread"),
                (&document["unmeasured"][KINDS[0]], "other_area"),
            ] {
                let newer = &kind[NEWER_UNREAD];
                assert_eq!(newer["notice_sequence"] == 9, named, "{date}");
                assert_eq!(newer["because"] == because, named, "{date}");
            }
        }
        line[INDUSTRY_PAGE]["sha256"] = json!("z");
        assert!(fact_row(&owed[0], &line, &notices, &[], "t").is_err());
        Ok(())
    }

    #[tokio::test]
    async fn an_excerpt_is_stored_where_the_edge_serves_from_once_it_is_the_file_named(
    ) -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let storage = FileObjectStorage::new(root.path().join("store"))?;
        let prefix = ObjectKeyPrefix::parse("media")?;
        let bytes = b"%PDF-1.7 synthetic";
        let named = Sha256Hex::of(bytes);
        let line = json!({ INDUSTRY_PAGE: { EXCERPT: { "sha256": named.as_str() } } });
        let store = || store_excerpts([&line].into_iter(), root.path(), &prefix, &storage);
        let path = root.path().join(format!("{}.pdf", named.as_str()));
        assert!(store().await.is_err(), "the reader left no such file");
        std::fs::write(&path, b"%PDF-1.7 another")?;
        assert!(store().await.is_err());
        std::fs::write(&path, bytes)?;
        store().await?;
        store().await?;
        let key = format!("media/document/sha256/{}.pdf", named.as_str());
        assert!(storage.read_object_sha256(&key).await?.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn a_page_withheld_and_a_notices_own_file_are_not_among_the_documents(
    ) -> anyhow::Result<()> {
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
        let (withheld, notice) = (left(b"%PDF-1.7 withheld")?, left(b"%PDF-1.7 a notice")?);
        // One notice whose table may be shown and whose industries' page may not, and one nothing of which may.
        let lines = [
            json!({"sha256": notice, EXCERPT: {"sha256": shown},
                   INDUSTRY_PAGE: {"sha256": notice, EXCERPT: null}}),
            json!({"sha256": withheld, EXCERPT: null}),
        ];
        store_excerpts(lines.iter(), root.path(), &prefix, &storage).await?;
        let documents = || -> anyhow::Result<Vec<String>> {
            std::fs::read_dir(store.join("media/document/sha256"))?
                .map(|file| Ok(file?.file_name().to_string_lossy().into_owned()))
                .collect()
        };
        assert_eq!(documents()?, [format!("{shown}.pdf")]);
        let whole = json!({"sha256": notice, EXCERPT: {"sha256": notice}});
        assert!(
            store_excerpts([&whole].into_iter(), root.path(), &prefix, &storage)
                .await
                .is_err()
        );
        assert_eq!(documents()?, [format!("{shown}.pdf")]);
        Ok(())
    }

    #[test]
    fn what_a_complex_says_otherwise_than_its_last_row_is_told_apart_from_the_pages_it_shows() {
        let last = json!({"kinds": {
            "land_use_area": {"source": {"notice_title": "n"}, "total_m2": 1000.0, EXCERPT: {"sha256": "e1", "first_page": 1}},
            INDUSTRY_PAGE: {"source": {"notice_title": "n"}, EXCERPT: {"sha256": "e2", "pages": [2, 5]}},
        }});
        let otherwise =
            |now: &JsonValue| -> Vec<String> { said_otherwise(&last, now).into_iter().collect() };
        let mut now = last.clone();
        now["kinds"][INDUSTRY_PAGE][EXCERPT]["sha256"] = json!("e3");
        assert!(otherwise(&now).is_empty(), "the same pages as another file");
        now["kinds"][INDUSTRY_PAGE][EXCERPT]["pages"] = json!([2]);
        assert_eq!(otherwise(&now), [format!("{INDUSTRY_PAGE}.{EXCERPT}")]);
        now["kinds"]["land_use_area"]["total_m2"] = json!(1100.0);
        now["kinds"]["land_use_area"]["source"]["notice_title"] = json!("m");
        assert_eq!(
            otherwise(&now),
            [
                format!("{INDUSTRY_PAGE}.{EXCERPT}"),
                "land_use_area".to_owned()
            ]
        );
        now["kinds"] = json!({ INDUSTRY_PAGE: last["kinds"][INDUSTRY_PAGE] });
        assert_eq!(
            otherwise(&now),
            [
                "land_use_area".to_owned(),
                format!("land_use_area.{EXCERPT}")
            ]
        );
    }

    #[test]
    fn a_row_is_one_the_table_takes() -> anyhow::Result<()> {
        let owed = planned(&json!([file(8, "c", 1)]), &json!([]));
        let line = json!({"outcome": "unread", "before": [{"outcome": "scan", "sha256": "c"}]});
        let row = fact_row(
            &owed[0],
            &line,
            &HashMap::new(),
            &[],
            "2099-01-01T00:00:00Z",
        )?;
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
        let path = root.path().join("rows.jsonl");
        std::fs::write(&path, format!("{row}\n"))?;
        let table = contract(COMPLEX_FACTS.as_str())?;
        assert_eq!(stage_run_rows(&stage, table, &path, "r1")?, 1);
        Ok(())
    }

    #[test]
    fn rules_whose_hand_check_is_of_another_version_or_short_state_nothing() -> anyhow::Result<()> {
        let contract: JsonValue = serde_json::from_slice(&std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../intelligence-platform/config/document-extraction.contract.json"),
        )?)?;
        assert!(is_stated(&stated_kinds(&contract), "land_use_area"));
        for (name, value) in [("extractor_version", json!("v0")), ("correct", json!(29))] {
            let mut contract = contract.clone();
            contract["accuracy_gate"]["measured"][0][name] = value;
            assert!(
                !is_stated(&stated_kinds(&contract), "land_use_area"),
                "{name}"
            );
        }
        Ok(())
    }
}
