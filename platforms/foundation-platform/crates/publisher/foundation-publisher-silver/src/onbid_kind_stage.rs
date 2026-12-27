//! The 공매 (Onbid public sale) by-PNU kind's Gold in `DuckDB`.
//!
//! The twin of `onbid_public_auction_silver_to_gold.py` in the form its contract describes, not
//! Spark's bytes (coordinator, 2026-11-22: the takeover verdict compares the documents as values
//! and the switch re-bakes the lane once).
//!
//! A PNU's document carries the rounds the provider lists, soonest-closing first: a round whose
//! bidding ended stays until the provider takes it off its list, and the reader leaves it out by its
//! `bid_ends_at`, so no document changes because a day passed. Each round has the provider's names
//! of its codes, its media and the path it was placed by; and once per document the blocks of the
//! items and announcement rounds those rounds name. Rounds past the document
//! ceiling (256 KiB less an envelope) are left out, latest-closing first; a block counts with the
//! first round that names it. Where a round is served is `auction_placement_stage`'s (the 경매 Gold
//! places the same way). Each row carries its parcel's place id.
//!
//! The document's shape is the schema registry's current revision of the subject
//! (`parcel_public_auction_by_pnu`, written from `onbid_public_auction_document.document_shape`):
//! every field it names is read from the Silver column of that name, a list from the column's
//! `<name>_json` text in the provider's keys, so a document holds exactly the registry's fields.
//! Instants are written `YYYY-MM-DDTHH:MM:SSZ`.
//!
//! The kind is built whole when an input moved, from one read of its inputs (tens of thousands of
//! rounds): finding the changed parcels first would read every input twice.
//! The publisher appends only the PNUs whose digest changed.

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::LakehouseTableContract;
use serde_json::Value;

use crate::auction_placement_stage as placement;
use crate::kind_versions_stage::{
    elapsed, fill, input_pnus_check, is_plain, KindVersionsStage, ResultCheck, RowSet,
    CODE_CHANGE_SOURCE, PLACES_SOURCE, PLACE_IDS, SPOOL_SQL,
};
use crate::parcel_nearby_stage::Source;
use crate::place_id_join::BRIDGE_SOURCE;

/// The rounds (the item list).
pub const ITEM_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_REAL_ESTATE_ITEM.table_name;
/// The media index.
pub const PHOTO_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_REAL_ESTATE_ITEM_PHOTO.table_name;
/// An item's detail.
pub const DETAIL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_REAL_ESTATE_ITEM_DETAIL.table_name;
/// An item's bid information.
pub const BID_INFO_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_ITEM_BID_INFO.table_name;
/// An item's earlier rounds' results.
pub const RESULT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_ITEM_BID_RESULT.table_name;
/// The announcement rounds.
pub const ANNOUNCEMENT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_ANNOUNCEMENT.table_name;
/// Their opening state.
pub const ANNOUNCEMENT_RESULT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_ANNOUNCEMENT_BID_RESULT.table_name;
/// Their detail.
pub const ANNOUNCEMENT_DETAIL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ONBID_ANNOUNCEMENT_DETAIL.table_name;
/// The verdict on each paper: a document names the file it is shown as, and no other.
pub const PAPER_CHECK_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_MEDIA_PAPER_CHECK.table_name;
/// The parcel lineage a round on a retired PNU is carried by.
pub const LINEAGE_SOURCE: lakehouse_domain::TableName = crate::parcel_lineage_stage::LINEAGE_TABLE;
/// The lineage's run markers, read with it (`current_lineage`).
pub const LINEAGE_RUN_SOURCE: lakehouse_domain::TableName =
    crate::parcel_lineage_stage::LINEAGE_RUN_TABLE;
/// The registry's current revision of the document (`schema_registry` holds it current).
pub const SCHEMA: &str = include_str!(
    "../../../../contracts/schema-registry/parcel_public_auction_by_pnu/1/7.schema.json"
);
/// The Onbid source contract: which media kinds are a thumbnail's full-size original.
const SOURCE_CONTRACT: &str =
    include_str!("../../../../datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json");
/// One document's ceiling and the envelope it keeps for the rest.
pub const DOCUMENT_BYTE_LIMIT: u64 = 256 * 1024;
/// What the document keeps of its ceiling for its envelope.
pub const DOCUMENT_ENVELOPE_BYTES: u64 = 1024;
/// The detail of each announcement round: of its revisions' current rows, the revision the
/// round's list row names, else the newest by snapshot, then by revision.
const ONE_DETAIL_PER_ROUND: &str = "\
    SELECT * EXCLUDE (picked) FROM ( \
      SELECT revision.*, row_number() OVER ( \
          PARTITION BY revision.onbid_pbanc_no, revision.pbct_no \
          ORDER BY (revision.pbanc_mng_no IS NOT DISTINCT FROM named.pbanc_mng_no) DESC, \
            revision.source_snapshot_id DESC NULLS LAST, revision.pbanc_mng_no DESC NULLS LAST) AS picked \
      FROM announcement_detail_rows revision \
      LEFT JOIN announcement_rows named \
        ON named.onbid_pbanc_no = revision.onbid_pbanc_no AND named.pbct_no = revision.pbct_no) \
    WHERE picked = 1";

/// An announcement's text past this many characters is not served (`anncm_al_cont_omitted`).
pub const ANNOUNCEMENT_TEXT_LIMIT: u32 = 20_000;
/// The datasets a served round comes from (data.go.kr ids).
pub const SOURCE_DATASETS: [&str; 7] = [
    "data.go.kr:15157207",
    "data.go.kr:15157254",
    "data.go.kr:15157247",
    "data.go.kr:15157251",
    "data.go.kr:15157216",
    "data.go.kr:15157222",
    "data.go.kr:15157218",
];
/// The media kinds a round's `photos` keep; every other kind is the item's `media`.
pub const ROUND_MEDIA_KINDS: [&str; 2] = ["photo", "appraisal"];
/// A round's key.
const KEY: [&str; 2] = ["cltr_mng_no", "pbct_cdtn_no"];
/// An announcement round's key.
const ANNOUNCEMENT_KEY: [&str; 2] = ["onbid_pbanc_no", "pbct_no"];
/// The stored-file facts a media list's element carries in our keys.
const STORED_FILE: [&str; 3] = ["sha256", "media_format", "size_bytes"];
/// Those a paper that is not shown leaves out; its format stays, for a row without one never had a file.
const NAMES_THE_FILE: [&str; 2] = ["sha256", "size_bytes"];

/// The served key that says what an attached paper is, and the function that reads it from the provider's file name.
const PAPER_KIND: &str = "paper_kind";
const PAPER_KIND_FUNCTION: &str =
    include_str!("../../../../datasets/functions/onbid_paper_kind.sql");
/// The tables whose rows hold a list of papers, as (the rows, the list's text).
const PAPER_LISTS: [(&str, &str); 2] = [
    ("detail_rows", "apsl_evl_clg_list_json"),
    ("announcement_detail_rows", "atch_file_list_json"),
];

/// The kind's spool: one row per served round and PNU, with its rendered parts.
const ENTRIES: &str = "entries";

/// `built` of the PNUs of `@targets@`, from `entries`: the rounds kept under the ceiling, the
/// blocks the first round naming them carries, and the place id.
const DOCUMENT_SQL: &str = "\
INSERT INTO built \
WITH e AS ( \
  SELECT *, \
    row_number() OVER (PARTITION BY pnu, cltr_mng_no ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no) = 1 AS first_item, \
    row_number() OVER (PARTITION BY pnu, onbid_pbanc_no, pbct_no ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no) = 1 \
      AS first_announcement \
  FROM entries WHERE @targets@), \
sized AS ( \
  SELECT *, length(entry_json) + 1 \
    + CASE WHEN first_item AND item_json IS NOT NULL THEN length(item_json) + 1 ELSE 0 END \
    + CASE WHEN first_announcement AND announcement_json IS NOT NULL THEN length(announcement_json) + 1 ELSE 0 END \
    AS bytes FROM e), \
kept AS ( \
  SELECT * FROM ( \
    SELECT *, sum(bytes) OVER (PARTITION BY pnu ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no \
      ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running FROM sized) \
  WHERE running <= @limit@), \
documents AS ( \
  SELECT pnu, \
    '{\"rounds\":[' || string_agg(entry_json, ',' ORDER BY ends_us, cltr_mng_no, pbct_cdtn_no) \
    || '],\"items\":[' || coalesce(string_agg(item_json, ',' ORDER BY cltr_mng_no) \
         FILTER (WHERE first_item AND item_json IS NOT NULL), '') \
    || '],\"announcements\":[' || coalesce(string_agg(announcement_json, ',' \
         ORDER BY onbid_pbanc_no NULLS FIRST, pbct_no NULLS FIRST) \
         FILTER (WHERE first_announcement AND announcement_json IS NOT NULL), '') \
    || '],\"source_datasets\":@datasets@}' AS public_auction_json, \
    CASE WHEN bool_or(attached_via IS NULL) THEN NULL ELSE min(attached_via) END AS attached_via \
  FROM kept GROUP BY pnu) \
SELECT d.pnu, d.public_auction_json, d.attached_via, p.place_id, \
  sha256('{\"pnu\":' || to_json(d.pnu)::VARCHAR \
    || ',\"public_auction_json\":' || to_json(d.public_auction_json)::VARCHAR \
    || CASE WHEN d.attached_via IS NULL THEN '' ELSE ',\"attached_via\":' || to_json(d.attached_via)::VARCHAR END \
    || CASE WHEN p.place_id IS NULL THEN '' ELSE ',\"place_id\":' || to_json(p.place_id)::VARCHAR END || '}') \
    AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM documents d LEFT JOIN @place_ids@ p USING (pnu)";

const BUILT_TABLE: &str =
    "CREATE OR REPLACE TABLE built (pnu VARCHAR, public_auction_json VARCHAR, \
    attached_via VARCHAR, place_id VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, \
    published_at_utc VARCHAR);";

/// The 공매 kind.
#[derive(Clone, Copy, Debug)]
pub struct PublicAuctionKind;

/// The one 공매 kind.
pub const PUBLIC_AUCTION: PublicAuctionKind = PublicAuctionKind;

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The logical type of `column` of `table`, if the table has it.
pub(crate) fn column_type(table: &str, column: &str) -> anyhow::Result<Option<&'static str>> {
    Ok(contract(table)?
        .columns
        .iter()
        .find(|candidate| candidate.name == column)
        .map(|candidate| candidate.logical_type))
}

/// The SQL value of `alias.column` as the document writes it: an instant as `YYYY-MM-DDTHH:MM:SSZ`
/// (whatever the session's time zone), every other type as `DuckDB`'s `to_json` writes it.
pub(crate) fn value(alias: &str, column: &str, logical_type: &str) -> String {
    if logical_type == "timestamp" {
        format!("strftime(make_timestamp(epoch_us({alias}.{column})), '%Y-%m-%dT%H:%M:%SZ')")
    } else {
        format!("{alias}.{column}")
    }
}

/// A provider key of a served key (`onbid_public_auction_document.provider_key`): the stored
/// file's facts are ours, every other key the provider's camel case.
fn provider_key(key: &str) -> String {
    if STORED_FILE.contains(&key) {
        return key.to_owned();
    }
    if key == PAPER_KIND {
        return "btbdAtchFileNm".to_owned();
    }
    let mut parts = key.split('_');
    let head = parts.next().unwrap_or_default().to_owned();
    parts.fold(head, |mut text, part| {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            text.extend(first.to_uppercase());
            text.push_str(chars.as_str());
        }
        text
    })
}

/// The element keys of a list field of the registry (`[{..}]` items' properties), in order.
fn element_keys(field: &Value) -> anyhow::Result<Vec<String>> {
    Ok(field["items"]["properties"]
        .as_object()
        .context("a list field names its element's properties")?
        .keys()
        .cloned()
        .collect())
}

/// Whether a registry field is a list.
fn is_list(field: &Value) -> bool {
    match &field["type"] {
        Value::String(kind) => kind == "array",
        Value::Array(kinds) => kinds.iter().any(|kind| kind == "array"),
        _ => false,
    }
}

/// The list `text` holds, an object read as a list of one.
fn list_text(text: &str) -> String {
    format!("CASE WHEN starts_with(trim({text}), '{{') THEN '[' || {text} || ']' ELSE {text} END")
}

/// The list a `*_json` text holds (`alias.<name>_json`), in the document's keys: parsed by the
/// provider's keys, each value as text (the provider writes some numbers as text), an object the
/// provider's V2 made an array of 0..1 (공매재산명세) read as that array.
///
/// No text is the empty list: the provider sends `[]` for a list with no entry and Silver keeps
/// no text for it, and the registry's schema says a list is an array (2026-11-22: every document
/// of the takeover verdict's 시도, 863 of 863, was refused for a null list).
///
/// A list that names stored files names the shown ones of its row ([`keep_shown_papers`]).
fn parsed_list(alias: &str, name: &str, keys: &[String]) -> String {
    let wrapped = list_text(&format!("{alias}.{name}_json"));
    let structure = format!(
        "[{{{}}}]",
        keys.iter()
            .map(|key| format!("\"{}\":\"VARCHAR\"", provider_key(key)))
            .collect::<Vec<_>>()
            .join(",")
    );
    let element = keys
        .iter()
        .map(|key| {
            let value = format!("e.\"{}\"", provider_key(key));
            if NAMES_THE_FILE.contains(&key.as_str()) {
                format!("'{key}': {alias}.shown_papers[e.\"sha256\"].{key}::VARCHAR")
            } else if key == PAPER_KIND {
                format!("'{key}': onbid_paper_kind({value})")
            } else {
                format!("'{key}': {value}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("coalesce(list_transform(from_json({wrapped}, '{structure}'), lambda e: {{{element}}}), [])")
}

/// The struct of a block from `table` (aliased `alias`) by the registry's `properties`: a list from
/// its `<name>_json` column, a scalar from its column of that name, a name it does not hold null.
fn object(table: &str, alias: &str, properties: &Value) -> anyhow::Result<String> {
    let fields = properties
        .as_object()
        .context("a block names its properties")?
        .iter()
        .map(|(name, field)| {
            let expression = if is_list(field) {
                if column_type(table, &format!("{name}_json"))?.is_some() {
                    parsed_list(alias, name, &element_keys(field)?)
                } else {
                    "[]".to_owned()
                }
            } else {
                column_type(table, name)?
                    .map_or_else(|| "NULL".to_owned(), |kind| value(alias, name, kind))
            };
            Ok(format!("'{name}': {expression}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("{{{}}}", fields.join(", ")))
}

/// The registry's properties at `path` (each step a property, `[]` an array's items).
fn shape(path: &[&str]) -> anyhow::Result<Value> {
    let schema: Value = serde_json::from_str(SCHEMA)?;
    let mut at = &schema;
    for step in path {
        at = if *step == "[]" {
            &at["items"]
        } else {
            &at["properties"][*step]
        };
    }
    ensure!(
        !at.is_null(),
        "the registry's document has no {}",
        path.join(".")
    );
    Ok(at.clone())
}

/// The media kind of each thumbnail list's full-size originals → the kind of the thumbnails they
/// belong to (`onbid_public_auction_document.original_kinds`).
fn original_kinds() -> anyhow::Result<Vec<(String, String)>> {
    let contract: Value = serde_json::from_str(SOURCE_CONTRACT)?;
    let fields = &contract["media"]["fields"];
    let mut kinds = Vec::new();
    if let Some(originals) = fields["originals"].as_object() {
        for (field, rule) in originals {
            let original = rule["media_kind"]
                .as_str()
                .context("an original names its kind")?;
            let thumbnail = fields["list"][field]
                .as_str()
                .with_context(|| format!("no thumbnail list {field}"))?;
            kinds.push((original.to_owned(), thumbnail.to_owned()));
        }
    }
    Ok(kinds)
}

/// The media kinds of the lists the source contract calls papers.
fn paper_kinds() -> anyhow::Result<Vec<String>> {
    let contract: Value = serde_json::from_str(SOURCE_CONTRACT)?;
    let fields = &contract["media"]["fields"];
    fields["papers"]
        .as_array()
        .context("the source contract names no papers")?
        .iter()
        .map(|field| {
            let kind = field
                .as_str()
                .and_then(|field| fields["list"][field].as_str());
            Ok(kind
                .with_context(|| format!("no media list {field}"))?
                .to_owned())
        })
        .collect()
}

fn quoted_list(values: &[&str]) -> String {
    values
        .iter()
        .map(|value| format!("'{value}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The current rows of `table` at `source` into the temporary table `into` (the contract's one
/// rendering): every column of its contract.
pub(crate) fn load_current(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    into: &str,
) -> anyhow::Result<u64> {
    let at = Instant::now();
    let contract = contract(table)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let columns: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {into} AS {}",
        source.current_rows_sql(connection, contract, &columns, "TRUE")?
    ))?;
    if !latest.keep_ties {
        let key = latest.key.join(", ");
        let (rows, keys): (i64, i64) = connection.query_row(
            &format!("SELECT count(*), count(DISTINCT ({key})) FROM {into}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows == keys,
            "{table} holds {} current rows tied on their version order",
            rows - keys
        );
    }
    Ok(elapsed(at))
}

/// The papers a document may open into the temporary table `shown_papers`, each with the file it is `shown` as: its own,
/// or of an appraisal the pages that may be.
pub(crate) fn load_shown_papers(
    connection: &Connection,
    source: &Source<'_>,
) -> anyhow::Result<u64> {
    let millis = load_current(
        connection,
        source,
        PAPER_CHECK_SOURCE.as_str(),
        "paper_check_rows",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE shown_papers AS \
           SELECT sha256, {{'sha256': shown_sha256, 'size_bytes': shown_size_bytes}} AS shown \
           FROM paper_check_rows WHERE shown_sha256 IS NOT NULL;"
    ))?;
    Ok(millis)
}

/// The statement that makes each paper of `rows` the file it is shown as.
pub(crate) fn name_the_shown(rows: &str) -> String {
    format!(
        "UPDATE {rows} SET sha256 = shown.sha256, size_bytes = shown.size_bytes \
         FROM shown_papers WHERE shown_papers.sha256 = {rows}.sha256;"
    )
}

/// Leave the session's rows naming the shown papers only: a paper among the media, a PDF of any kind included, is
/// a row and leaves with it (the registry's photo always has a file), a list keeps its entry and gets the files it may name
/// beside it (`shown_papers`, which [`parsed_list`] reads: `DuckDB` takes no subquery inside a lambda).
fn keep_shown_papers(connection: &Connection) -> anyhow::Result<()> {
    let kinds = paper_kinds()?;
    let kinds: Vec<&str> = kinds.iter().map(String::as_str).collect();
    connection.execute_batch(&format!(
        "DELETE FROM photo_rows WHERE (media_format = 'pdf' OR media_kind IN ({})) \
           AND sha256 NOT IN (SELECT sha256 FROM shown_papers); {}",
        quoted_list(&kinds),
        name_the_shown("photo_rows")
    ))?;
    for (rows, text) in PAPER_LISTS {
        connection.execute_batch(&format!(
            "ALTER TABLE {rows} ADD COLUMN shown_papers \
               MAP(VARCHAR, STRUCT(sha256 VARCHAR, size_bytes BIGINT)); \
             UPDATE {rows} SET shown_papers = named.papers FROM ( \
               SELECT paper_row, map_from_entries(list((sha256, shown))) AS papers FROM ( \
                 SELECT DISTINCT rowid AS paper_row, \
                   unnest(from_json({list}, '[{{\"sha256\":\"VARCHAR\"}}]')).sha256 AS sha256 FROM {rows}) \
               JOIN shown_papers USING (sha256) GROUP BY paper_row) named \
             WHERE {rows}.rowid = named.paper_row;",
            list = list_text(text)
        ))?;
    }
    Ok(())
}

/// The round's entry as a struct expression over `s` (a servable placed round with `photos`).
fn entry() -> anyhow::Result<String> {
    let rounds = shape(&["public_auction", "rounds", "[]"])?;
    let fields = rounds["properties"]
        .as_object()
        .context("a round names its properties")?
        .keys()
        .map(|name| {
            let expression = match name.as_str() {
                "photos" => "coalesce(ph.photos, [])".to_owned(),
                "attached_via" => "s.attached_via".to_owned(),
                // The provider's name of a usage code, as every list row carries it
                // (`cltr_usg_<level>_ctgr_nm`); never a name of ours.
                usage if usage.starts_with("usg_") && usage.ends_with("_ctgr_name") => {
                    let level = usage
                        .trim_start_matches("usg_")
                        .trim_end_matches("_ctgr_name");
                    let inline = format!("cltr_usg_{level}_ctgr_nm");
                    column_type(ITEM_SOURCE.as_str(), &inline)?
                        .map_or_else(|| "NULL".to_owned(), |_| format!("s.{inline}"))
                }
                column => {
                    let kind = column_type(ITEM_SOURCE.as_str(), column)?.with_context(|| {
                        format!("the round field {column} is no column of {ITEM_SOURCE}")
                    })?;
                    value("s", column, kind)
                }
            };
            Ok(format!("'{name}': {expression}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("{{{}}}", fields.join(", ")))
}

/// The statements that leave `item_blocks(cltr_mng_no, item_json)` of the items `servable` names.
fn item_blocks() -> anyhow::Result<String> {
    let item = shape(&["public_auction", "items", "[]"])?;
    let detail = object(
        DETAIL_SOURCE.as_str(),
        "d",
        &item["properties"]["detail"]["properties"],
    )?;
    let bid_info = object(
        BID_INFO_SOURCE.as_str(),
        "b",
        &item["properties"]["bid_info"]["properties"],
    )?;
    let history_fields = element_keys(&item["properties"]["history"])?
        .iter()
        .map(|name| {
            let kind = column_type(RESULT_SOURCE.as_str(), name)?.with_context(|| {
                format!("the history field {name} is no column of {RESULT_SOURCE}")
            })?;
            Ok(format!("'{name}': {}", value("r", name, kind)))
        })
        .collect::<anyhow::Result<Vec<_>>>()?
        .join(", ");
    let media_fields = element_keys(&item["properties"]["media"])?
        .iter()
        .map(|name| format!("'{name}': m.{name}"))
        .collect::<Vec<_>>()
        .join(", ");
    let originals: Vec<String> = original_kinds()?
        .into_iter()
        .map(|(original, _)| original)
        .collect();
    let not_item_media: Vec<&str> = ROUND_MEDIA_KINDS
        .iter()
        .copied()
        .chain(originals.iter().map(String::as_str))
        .collect();
    Ok(format!(
            "CREATE OR REPLACE TEMP TABLE item_history AS \
               SELECT r.cltr_mng_no, list({{{history_fields}}} ORDER BY r.opened_at NULLS FIRST, \
                 r.pbct_cdtn_no NULLS FIRST) AS history \
               FROM result_rows r WHERE r.cltr_mng_no IN (SELECT cltr_mng_no FROM servable) GROUP BY 1; \
             CREATE OR REPLACE TEMP TABLE item_media AS \
               SELECT m.cltr_mng_no, list({{{media_fields}}} ORDER BY m.media_kind NULLS FIRST, \
                 m.sequence NULLS FIRST, m.sha256) AS media \
               FROM photo_rows m WHERE m.media_kind NOT IN ({not_item}) \
                 AND m.cltr_mng_no IN (SELECT cltr_mng_no FROM servable) GROUP BY 1; \
             CREATE OR REPLACE TEMP TABLE item_blocks AS \
               SELECT k.cltr_mng_no, to_json({{'cltr_mng_no': k.cltr_mng_no, \
                 'detail': (SELECT {detail} FROM detail_rows d WHERE d.cltr_mng_no = k.cltr_mng_no), \
                 'bid_info': (SELECT {bid_info} FROM bid_info_rows b WHERE b.cltr_mng_no = k.cltr_mng_no), \
                 'history': coalesce(h.history, []), 'media': coalesce(m.media, [])}})::VARCHAR AS item_json \
               FROM (SELECT DISTINCT cltr_mng_no FROM servable) k \
               LEFT JOIN item_history h USING (cltr_mng_no) LEFT JOIN item_media m USING (cltr_mng_no);",
            not_item = quoted_list(&not_item_media),
        ))
}

/// The statements that leave `announcement_blocks(onbid_pbanc_no, pbct_no, announcement_json)`
/// of the announcement rounds `servable` names: the list's value of a field, else its opening
/// state's, else its detail's; the text past its limit left out and said so.
///
/// An announcement round has one detail: the detail table keeps a row per revision of the
/// announcement (`pbanc_mng_no`, `…-00`, `…-01`), so the round's is the revision its list names,
/// else the one that landed last. 2026-11-22: joined on the round alone, 238 rounds got two or three
/// details, each of their served rounds was repeated as often (246 repeats in 45 parcels), and
/// which revision's fields a parcel showed was an accident of the engine.
fn announcement_blocks() -> anyhow::Result<String> {
    let announcement = shape(&["public_auction", "announcements", "[]"])?;
    let tables = [
        ("l", ANNOUNCEMENT_SOURCE),
        ("r", ANNOUNCEMENT_RESULT_SOURCE),
        ("d", ANNOUNCEMENT_DETAIL_SOURCE),
    ];
    let fields = announcement["properties"]
            .as_object()
            .context("an announcement names its properties")?
            .iter()
            .map(|(name, field)| {
                let expression = if ANNOUNCEMENT_KEY.contains(&name.as_str()) {
                    format!("k.{name}")
                } else if name == "anncm_al_cont_omitted" {
                    format!("coalesce(length(d.anncm_al_cont) > {ANNOUNCEMENT_TEXT_LIMIT}, false)")
                } else if name == "anncm_al_cont" {
                    format!(
                        "CASE WHEN length(d.anncm_al_cont) > {ANNOUNCEMENT_TEXT_LIMIT} THEN NULL ELSE d.anncm_al_cont END"
                    )
                } else if is_list(field) {
                    parsed_list("d", name, &element_keys(field)?)
                } else {
                    let mut found = tables
                        .iter()
                        .filter_map(|(alias, table)| {
                            column_type(table, name)
                                .transpose()
                                .map(|kind| kind.map(|kind| value(alias, name, kind)))
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;
                    match found.len() {
                        0 => "NULL".to_owned(),
                        1 => found.remove(0),
                        _ => format!("coalesce({})", found.join(", ")),
                    }
                };
                Ok(format!("'{name}': {expression}"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!(
            "CREATE OR REPLACE TEMP TABLE announcement_blocks AS \
               SELECT k.onbid_pbanc_no, k.pbct_no, to_json({{{fields}}})::VARCHAR AS announcement_json \
               FROM (SELECT DISTINCT onbid_pbanc_no, pbct_no FROM servable \
                     WHERE onbid_pbanc_no IS NOT NULL AND pbct_no IS NOT NULL) k \
               LEFT JOIN announcement_rows l USING (onbid_pbanc_no, pbct_no) \
               LEFT JOIN announcement_result_rows r USING (onbid_pbanc_no, pbct_no) \
               LEFT JOIN ({ONE_DETAIL_PER_ROUND}) d USING (onbid_pbanc_no, pbct_no);",
            fields = fields.join(", ")
        ))
}

/// The statement that leaves `round_photos(cltr_mng_no, photos)`: each item's round media, by
/// kind then the provider's order, each with its full-size original (the latest landed).
fn round_photos() -> anyhow::Result<String> {
    let kinds = original_kinds()?;
    let mapped = kinds
        .iter()
        .map(|(original, thumbnail)| format!("WHEN '{original}' THEN '{thumbnail}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let originals = kinds
        .iter()
        .map(|(original, _)| format!("'{original}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let originals_sql = if kinds.is_empty() {
        "SELECT CAST(NULL AS VARCHAR) AS cltr_mng_no, CAST(NULL AS VARCHAR) AS media_kind, \
             CAST(NULL AS INTEGER) AS sequence, NULL AS original WHERE FALSE"
            .to_owned()
    } else {
        format!(
                "SELECT cltr_mng_no, CASE media_kind {mapped} END AS media_kind, sequence, \
                   arg_max({{'sha256': sha256, 'media_format': media_format, 'size_bytes': size_bytes}}, \
                     ingested_at_utc) AS original \
                 FROM photo_rows WHERE media_kind IN ({originals}) GROUP BY 1, 2, 3"
            )
    };
    Ok(format!(
            "CREATE OR REPLACE TEMP TABLE round_photos AS \
               SELECT p.cltr_mng_no, list({{'sha256': p.sha256, 'media_kind': p.media_kind, \
                 'sequence': p.sequence, 'title': p.title, 'media_format': p.media_format, \
                 'size_bytes': p.size_bytes, 'original': o.original}} \
                 ORDER BY p.media_kind, p.sequence NULLS FIRST, p.sha256) AS photos \
               FROM photo_rows p LEFT JOIN ({originals_sql}) o USING (cltr_mng_no, media_kind, sequence) \
               WHERE p.media_kind IN ({round}) GROUP BY 1;",
            round = quoted_list(&ROUND_MEDIA_KINDS),
        ))
}

/// The served rounds of `built` that carry no photo though their item has current round media
/// in the session's `photo_rows`: each as its item, `select` naming what is selected of them.
fn rounds_without_their_media(select: &str) -> String {
    format!(
        "SELECT {select} \
         FROM (SELECT json_extract_string(round, '$.cltr_mng_no') AS cltr_mng_no, \
                 coalesce(json_array_length(round, '$.photos'), 0) AS photos \
               FROM (SELECT unnest(json_extract(public_auction_json, '$.rounds[*]')) AS round \
                     FROM built)) served \
         JOIN (SELECT DISTINCT cltr_mng_no FROM photo_rows WHERE media_kind IN ({round})) media \
           USING (cltr_mng_no) \
         WHERE served.photos = 0",
        round = quoted_list(&ROUND_MEDIA_KINDS),
    )
}

/// The block tables a served round is joined to by their key, each with the name of its check: a
/// table with two rows of one key repeats every round that names it.
const BLOCK_TABLES: [(&str, &str, &str); 3] = [
    ("round_photos_once_per_item", "round_photos", "cltr_mng_no"),
    ("item_blocks_once_per_item", "item_blocks", "cltr_mng_no"),
    (
        "announcement_blocks_once_per_round",
        "announcement_blocks",
        "onbid_pbanc_no, pbct_no",
    ),
];

/// The keys of `table` that hold more than one row, as `block_key` (the key's values joined by
/// `|`), `select` naming what is selected of them.
fn repeated_block_keys(table: &str, key: &str, select: &str) -> String {
    format!(
        "SELECT {select} \
         FROM (SELECT concat_ws('|', {key}) AS block_key FROM {table} \
               GROUP BY {key} HAVING count(*) > 1)"
    )
}

impl KindVersionsStage for PublicAuctionKind {
    fn section_column(&self) -> &'static str {
        "public_auction_json"
    }

    /// A served round whose item has current round media carries its photos. 2026-11-04: the photo
    /// Silver had rows while the served rounds showed none (the Trino check
    /// `rounds_carry_their_media`, which read the Spark table; this is the producer's own, over the
    /// media it read).
    ///
    /// A block table a round is joined to holds one row per key ([`BLOCK_TABLES`]). 2026-11-22: an
    /// announcement round got a detail per revision of its announcement, and 246 served rounds were
    /// repeated in 45 parcels; nothing refused it.
    fn result_checks(&self) -> Vec<ResultCheck> {
        let mut checks = vec![ResultCheck {
            name: "rounds_carry_their_media",
            sql: rounds_without_their_media("count(*)"),
            blocking: true,
            samples_sql: Some(rounds_without_their_media("DISTINCT cltr_mng_no")),
        }];
        checks.extend(BLOCK_TABLES.iter().map(|&(name, table, key)| ResultCheck {
            name,
            sql: repeated_block_keys(table, key, "count(*)"),
            blocking: true,
            samples_sql: Some(repeated_block_keys(table, key, "block_key")),
        }));
        // The documents are the placed rounds.
        checks.push(input_pnus_check(ENTRIES, self.section_column()));
        checks
    }

    fn inputs(&self) -> Vec<&'static str> {
        vec![
            PLACES_SOURCE.as_str(),
            ITEM_SOURCE.as_str(),
            CODE_CHANGE_SOURCE.as_str(),
            placement::CODE_CURRENT_SOURCE.as_str(),
            DETAIL_SOURCE.as_str(),
            BID_INFO_SOURCE.as_str(),
            RESULT_SOURCE.as_str(),
            ANNOUNCEMENT_SOURCE.as_str(),
            ANNOUNCEMENT_RESULT_SOURCE.as_str(),
            ANNOUNCEMENT_DETAIL_SOURCE.as_str(),
            PHOTO_SOURCE.as_str(),
            PAPER_CHECK_SOURCE.as_str(),
            LINEAGE_SOURCE.as_str(),
            LINEAGE_RUN_SOURCE.as_str(),
            BRIDGE_SOURCE.as_str(),
        ]
    }

    fn whole_table_inputs(&self) -> Vec<&'static str> {
        self.inputs()
    }

    fn row_sets(&self) -> Vec<RowSet> {
        Vec::new()
    }

    fn carries_place_id(&self) -> bool {
        true
    }

    fn pnu_spools(&self) -> Vec<&'static str> {
        vec![ENTRIES]
    }

    fn spool_more(
        &self,
        connection: &Connection,
        source: &Source<'_>,
        _edition: &str,
        suffix: &str,
        dir_text: &str,
    ) -> anyhow::Result<BTreeMap<String, u64>> {
        let mut read_millis = BTreeMap::new();
        for (table, into) in [
            (ITEM_SOURCE, "item_versions_current"),
            (PHOTO_SOURCE, "photo_rows"),
            (DETAIL_SOURCE, "detail_rows"),
            (BID_INFO_SOURCE, "bid_info_rows"),
            (RESULT_SOURCE, "result_rows"),
            (ANNOUNCEMENT_SOURCE, "announcement_rows"),
            (ANNOUNCEMENT_RESULT_SOURCE, "announcement_result_rows"),
            (ANNOUNCEMENT_DETAIL_SOURCE, "announcement_detail_rows"),
        ] {
            read_millis.insert(
                table.to_string(),
                load_current(connection, source, table.as_str(), into)?,
            );
        }
        read_millis.insert(
            PAPER_CHECK_SOURCE.to_string(),
            load_shown_papers(connection, source)?,
        );
        keep_shown_papers(connection)?;
        connection.execute_batch(PAPER_KIND_FUNCTION)?;
        // A round without a close time is never served: no reader can tell whether it is open.
        connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE dated_rounds AS SELECT * FROM item_versions_current \
             WHERE bid_ends_at IS NOT NULL;",
        )?;
        placement::crosswalk(
            connection,
            &source.of(placement::CODE_CURRENT_SOURCE.as_str())?,
        )?;
        placement::locate(connection, "dated_rounds", "pnu", "ltno_pnu_raw")?;
        let at = Instant::now();
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE lineage AS SELECT predecessor_pnu, successor_pnu, relation, grade, \
               evidence_kind, evidence_ref FROM {lineage}; \
             CREATE OR REPLACE TEMP TABLE carry_sources AS SELECT DISTINCT source_pnu AS pnu FROM located \
               WHERE source_pnu IS NOT NULL AND source_pnu NOT IN ( \
                 SELECT pnu FROM read_parquet('{dir_text}/served{suffix}/*/*.parquet'));",
            lineage = crate::parcel_lineage_stage::current_lineage(
                &source.of(LINEAGE_SOURCE.as_str())?,
                Some(&source.of(LINEAGE_RUN_SOURCE.as_str())?)
            )
        ))?;
        read_millis.insert(LINEAGE_SOURCE.to_string(), elapsed(at));
        crate::lineage_carry_stage::carry_tables(connection)?;
        placement::place(
            connection,
            &format!("read_parquet('{dir_text}/served{suffix}/*/*.parquet')"),
        )?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE servable AS {};",
            placement::SERVABLE_SQL
        ))?;
        connection.execute_batch(&round_photos()?)?;
        connection.execute_batch(&item_blocks()?)?;
        connection.execute_batch(&announcement_blocks()?)?;
        let entry = entry()?;
        let keys = KEY
            .iter()
            .chain(ANNOUNCEMENT_KEY.iter())
            .map(|k| format!("s.{k}"))
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&fill(
            SPOOL_SQL,
            &[
                (
                    "query",
                    &format!(
                        "SELECT s.pnu, epoch_us(s.bid_ends_at) AS ends_us, {keys}, s.attached_via, \
                           to_json({entry})::VARCHAR AS entry_json, i.item_json, a.announcement_json \
                         FROM servable s LEFT JOIN round_photos ph USING (cltr_mng_no) \
                         LEFT JOIN item_blocks i USING (cltr_mng_no) \
                         LEFT JOIN announcement_blocks a USING (onbid_pbanc_no, pbct_no)"
                    ),
                ),
                ("dir", dir_text),
                ("name", &format!("{ENTRIES}{suffix}")),
            ],
        ))?;
        Ok(read_millis)
    }

    fn load_more(
        &self,
        connection: &Connection,
        read: &dyn Fn(&str) -> Option<String>,
        suffix: &str,
    ) -> anyhow::Result<u64> {
        let name = format!("{ENTRIES}{suffix}");
        let body = read(&name).map_or_else(
            || {
                "SELECT CAST(NULL AS VARCHAR) AS pnu, CAST(NULL AS BIGINT) AS ends_us, \
                 CAST(NULL AS VARCHAR) AS cltr_mng_no, CAST(NULL AS BIGINT) AS pbct_cdtn_no, \
                 CAST(NULL AS BIGINT) AS onbid_pbanc_no, CAST(NULL AS BIGINT) AS pbct_no, \
                 CAST(NULL AS VARCHAR) AS attached_via, CAST(NULL AS VARCHAR) AS entry_json, \
                 CAST(NULL AS VARCHAR) AS item_json, CAST(NULL AS VARCHAR) AS announcement_json WHERE FALSE"
                    .to_owned()
            },
            // The 시도 is the spool's directory, not a column of its files.
            |read| format!("SELECT * FROM {read}"),
        );
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE entries AS {body} WHERE pnu IN (SELECT pnu FROM served{suffix});"
        ))?;
        let rows: i64 =
            connection.query_row("SELECT count(*) FROM entries", [], |row| row.get(0))?;
        Ok(u64::try_from(rows)?)
    }

    fn create_built(&self, connection: &Connection) -> anyhow::Result<()> {
        connection.execute_batch(BUILT_TABLE)?;
        Ok(())
    }

    fn build(
        &self,
        connection: &Connection,
        all: bool,
        source_snapshot_id: &str,
        published_at_utc: &str,
    ) -> anyhow::Result<()> {
        ensure!(
            is_plain(source_snapshot_id) && is_plain(published_at_utc),
            "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
        );
        ensure!(all, "the 공매 kind is built whole on every run");
        let datasets = format!(
            "[{}]",
            SOURCE_DATASETS
                .iter()
                .map(|dataset| format!("\"{dataset}\""))
                .collect::<Vec<_>>()
                .join(",")
        );
        let limit = (DOCUMENT_BYTE_LIMIT - DOCUMENT_ENVELOPE_BYTES).to_string();
        let at = Instant::now();
        connection
            .execute_batch(&fill(
                DOCUMENT_SQL,
                &[
                    ("targets", "TRUE"),
                    ("limit", &limit),
                    ("datasets", &datasets),
                    ("place_ids", PLACE_IDS),
                    ("source_snapshot_id", source_snapshot_id),
                    ("published_at_utc", published_at_utc),
                ],
            ))
            .map_err(|error| {
                anyhow::anyhow!(
                    "DuckDB refused the public-auction document statement after {} ms: {error}",
                    elapsed(at)
                )
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
