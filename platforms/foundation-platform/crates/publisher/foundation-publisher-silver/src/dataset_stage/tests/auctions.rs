//! The 공매 and 경매 folders on synthetic inputs (PNUs under `99999`, dates in 2099): every document is the one the
//! lane's stage builds of the same inputs, holds the registry's fields, and follows a parcel that took another number.
//!
//! Every column of every input holds a value of its own, so a field read from another column shows.

use std::collections::BTreeSet;

use anyhow::Context;
use duckdb::Connection;
use serde_json::Value;

use super::{json_paths, schema_paths};
use crate::{
    court_kind_stage::COURT_AUCTION,
    duckdb_parquet_stage::open_engine,
    kind_versions_stage::{partial_for_test, read_for_test, KindVersionsStage},
    onbid_kind_stage::{PAPER_CHECK_SOURCE, PUBLIC_AUCTION},
    place_id_join::BRIDGE_SOURCE,
};

const EDITION: &str = "synthetic__parcel-209906";
const PNU: &str = "9999910100100010000";
const OTHER: &str = "9999910100100020000";
/// The number [`PNU`] stood under before.
const OLD: &str = "9999910100100030000";
/// A parcel no one serves and no line leads from.
const GONE: &str = "9999910100100040000";
/// Served, and the number [`MOVED`]'s place stood under in the base of a partial run.
const LEFT: &str = "9999910100100050000";
const MOVED: &str = "9999910100100060000";

/// The columns the inputs are joined by: one value in every table.
const KEYS: [&str; 15] = [
    "appraisal_no",
    "case_no",
    "cltr_mng_no",
    "court_office_code",
    "item_seq",
    "object_seq",
    "onbid_pbanc_no",
    "pbanc_mng_no",
    "pbct_cdtn_no",
    "pbct_no",
    "property_seq",
    "round_seq",
    "source_snapshot_id",
    "user_case_no",
    "written_date",
];

struct Auction {
    folder: &'static str,
    stage: &'static (dyn KindVersionsStage + Sync),
    section: &'static str,
    schema: &'static str,
    /// The prefix of its own inputs' names.
    inputs: &'static str,
    /// The input its rounds are read from.
    items: &'static str,
    /// What the inputs hold beside one row each ([`fill`]).
    rows: &'static str,
}

const PUBLIC: Auction = Auction {
    folder: "by-pnu/public-auction",
    stage: &PUBLIC_AUCTION,
    section: "public_auction",
    schema: include_str!(
        "../../../../../../contracts/schema-registry/parcel_public_auction_by_pnu/1/7.schema.json"
    ),
    inputs: "silver.onbid_",
    items: "silver_onbid_real_estate_item",
    rows: "\
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE (n AS pbct_cdtn_no, ends AS bid_ends_at, p AS pnu, raw AS ltno_pnu_raw) \
  FROM silver_onbid_real_estate_item base, (VALUES \
    (901, TIMESTAMPTZ '2098-02-01 00:00:00+00', NULL, '@old@'), \
    (902, NULL, '@pnu@', NULL), \
    (903, TIMESTAMPTZ '2099-02-01 00:00:00+00', '@gone@', NULL), \
    (904, TIMESTAMPTZ '2099-02-02 00:00:00+00', '@other@', NULL), \
    (905, TIMESTAMPTZ '2099-02-02 00:00:00+00', NULL, 'not a pnu')) more(n, ends, p, raw); \
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE (906 AS pbct_cdtn_no, 'removed' AS row_state) \
  FROM silver_onbid_real_estate_item base WHERE pbct_cdtn_no = 904; \
INSERT INTO silver_onbid_real_estate_item SELECT base.* REPLACE ('unknown' AS cltr_mng_no, i AS pbct_cdtn_no, \
    to_timestamp(4091904000 + i * 3600) AS bid_ends_at, NULL AS onbid_pbanc_no, \
    repeat('가', 90000) AS item_name) \
  FROM silver_onbid_real_estate_item base, range(910, 914) more(i) WHERE pbct_cdtn_no = 904; \
UPDATE silver_onbid_real_estate_item_photo SET media_kind = 'photo'; \
UPDATE silver_onbid_real_estate_item_detail SET apsl_evl_clg_list_json = \
  '[{\"apslEvlOrgNm\":\"first\",\"sha256\":\"paper-received\",\"media_format\":\"pdf\",\"size_bytes\":9},{\"apslEvlOrgNm\":\"second\",\"sha256\":\"paper-withheld\",\"media_format\":\"pdf\",\"size_bytes\":2},{\"apslEvlOrgNm\":\"third\",\"sha256\":\"paper-unchecked\",\"media_format\":\"pdf\",\"size_bytes\":3}]'; \
UPDATE silver_onbid_announcement_detail SET atch_file_list_json = \
  '[{\"btbdAtchFileNm\":\"1. 감정평가서(합성이름).pdf\",\"sha256\":\"paper-received\",\"media_format\":\"pdf\",\"size_bytes\":9},{\"btbdAtchFileNm\":\"공고문.pdf\",\"sha256\":\"paper-withheld\",\"media_format\":\"pdf\",\"size_bytes\":2},{\"btbdAtchFileNm\":\"합성이름.pdf\",\"sha256\":\"paper-unchecked\",\"media_format\":\"pdf\",\"size_bytes\":3}]'; \
INSERT INTO silver_onbid_real_estate_item_photo SELECT base.* REPLACE (kind AS media_kind, sha AS sha256, seq AS sequence, \
    CASE WHEN starts_with(sha, 'paper-') THEN 'pdf' ELSE 'jpg' END AS media_format, \
    to_timestamp(epoch_us(ingested_at_utc) // 1000000 + seq * 3600) AS ingested_at_utc) \
  FROM silver_onbid_real_estate_item_photo base, (SELECT sequence AS first FROM silver_onbid_real_estate_item_photo), LATERAL (VALUES \
    ('photo_original', 'b', first), ('map', 'c', first), ('map', 'd', NULL), ('appraisal', 'paper-received', 902), \
    ('appraisal', 'paper-withheld', 904), ('appraisal', 'paper-unchecked', 905), ('photo', 'f', 903), \
    ('photo', 'paper-photo', 906), ('photo_original', 'paper-original', 903), ('map', 'paper-map', 907), \
    ('announcement_attachment', 'attached-image', 908)) more(kind, sha, seq); \
INSERT INTO silver_onbid_item_bid_result SELECT base.* REPLACE (pbct_cdtn_no + 1 AS pbct_cdtn_no, NULL AS opened_at) \
  FROM silver_onbid_item_bid_result base; \
INSERT INTO silver_onbid_announcement_detail SELECT base.* REPLACE ('other revision' AS pbanc_mng_no, 'z' AS source_snapshot_id, \
    repeat('가', 20001) AS anncm_al_cont) FROM silver_onbid_announcement_detail base; \
UPDATE silver_onbid_announcement SET onbid_pbanc_nm = NULL;",
};

const COURT: Auction = Auction {
    folder: "by-pnu/court-auction",
    stage: &COURT_AUCTION,
    section: "court_auction",
    schema: include_str!(
        "../../../../../../contracts/schema-registry/parcel_court_auction_by_pnu/1/13.schema.json"
    ),
    inputs: "silver.court_auction_",
    items: "silver_court_auction_item",
    rows: "\
UPDATE silver_court_auction_item SET item_in_progress_yn = 'Y'; \
UPDATE silver_court_auction_appraisal_report SET sha256 = 'paper-received'; \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE (n AS item_seq, on_day AS sale_date, p AS pnu, raw AS source_code_pnu_raw, \
    listed AS item_in_progress_yn) \
  FROM silver_court_auction_item base, (VALUES \
    (901, DATE '2098-02-01', NULL, '@old@', 'Y'), \
    (902, NULL, '@pnu@', NULL, 'Y'), \
    (903, DATE '2099-02-01', '@gone@', NULL, 'Y'), \
    (904, DATE '2099-02-02', '@other@', NULL, 'Y'), \
    (905, DATE '2099-02-02', '@other@', NULL, 'N')) more(n, on_day, p, raw, listed); \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE (906 AS item_seq, 'removed' AS row_state) \
  FROM silver_court_auction_item base WHERE item_seq = 904; \
INSERT INTO silver_court_auction_item SELECT base.* REPLACE ('unread' AS case_no, i AS item_seq, repeat('가', 80000) AS building_name) \
  FROM silver_court_auction_item base, range(910, 913) more(i) WHERE item_seq = 904; \
INSERT INTO silver_court_auction_sale_result SELECT base.* REPLACE (900 + i AS item_seq, \
    CASE WHEN i < 60 THEN DATE '2098-01-01' + CAST(i % 7 AS INTEGER) END AS sale_date, \
    CASE i WHEN 0 THEN '@old@' WHEN 1 THEN '@gone@' WHEN 2 THEN '@other@' ELSE '@pnu@' END AS pnu) \
  FROM silver_court_auction_sale_result base, range(61) more(i); \
INSERT INTO silver_court_auction_item_photo SELECT base.* REPLACE ('b' AS sha256, NULL AS sequence) FROM silver_court_auction_item_photo base; \
INSERT INTO silver_court_auction_item_photo SELECT base.* REPLACE ('paper-photo' AS sha256, 'pdf' AS media_format) \
  FROM silver_court_auction_item_photo base WHERE sha256 = 'b'; \
INSERT INTO silver_court_auction_item_schedule SELECT base.* REPLACE (901 AS schedule_seq, 'no such code' AS result_code) \
  FROM silver_court_auction_item_schedule base; \
INSERT INTO silver_court_auction_item_schedule SELECT base.* REPLACE ('earlier' AS source_snapshot_id, 'an older read' AS schedule_place) \
  FROM silver_court_auction_item_schedule base; \
INSERT INTO silver_court_auction_case_party SELECT base.* REPLACE (n AS party_seq, coalesce(kind, party_kind_name) AS party_kind_name) \
  FROM silver_court_auction_case_party base, (VALUES (901, 'another'), (902, NULL)) more(n, kind); \
INSERT INTO silver_court_auction_survey SELECT base.* REPLACE (0 AS round_seq, 'an earlier round' AS lease_text) FROM silver_court_auction_survey base; \
INSERT INTO silver_court_auction_appraisal SELECT base.* REPLACE (0 AS round_seq, 'an earlier round' AS opinion) FROM silver_court_auction_appraisal base; \
UPDATE silver_court_auction_sale_notice_item SET list = 'correction'; \
INSERT INTO silver_court_auction_sale_notice_item SELECT base.* REPLACE (which AS list, 901 AS list_seq, p AS property_seq) \
  FROM silver_court_auction_sale_notice_item base, (SELECT property_seq AS seq FROM silver_court_auction_sale_notice_item), \
    LATERAL (VALUES ('cancellation', seq), ('sale', seq), ('correction', NULL)) more(which, p);",
};

/// A value for `column` of `table`, as SQL: its name's, so two columns hold two values.
fn value(table: &str, column: &str, kind: &str) -> String {
    let named = if KEYS.contains(&column) {
        column.to_owned()
    } else {
        format!("{table}.{column}")
    };
    let number = named.bytes().map(u32::from).sum::<u32>() % 800 + 1;
    match (column, kind) {
        ("row_state", _) => "NULL".to_owned(),
        ("pnu", _) => format!("'{PNU}'"),
        (list, "string") if list.ends_with("_json") => "'[{}]'".to_owned(),
        (_, "long" | "int") => number.to_string(),
        (_, "double") => format!("{number}.5"),
        (_, "date") => format!("DATE '2099-01-01' + {number}"),
        // The linked DuckDB has no ICU, which adding an interval to a TIMESTAMPTZ needs.
        (_, "timestamp") => format!("to_timestamp(4070908800 + {number} * 3600)"),
        _ => format!("'{named}'"),
    }
}

/// Every table `auction` reads of its own source, each with one row on [`PNU`], and the checks of its papers.
fn fill(connection: &Connection, auction: &Auction) -> anyhow::Result<()> {
    for table in auction.stage.inputs() {
        if !table.starts_with(auction.inputs) && table != PAPER_CHECK_SOURCE.as_str() {
            continue;
        }
        let columns = crate::dataset_stage::contract(table)?
            .columns
            .iter()
            .map(|column| {
                let kind = match column.logical_type {
                    "long" => "BIGINT",
                    "int" => "INTEGER",
                    "double" => "DOUBLE",
                    "date" => "DATE",
                    "timestamp" => "TIMESTAMPTZ",
                    _ => "VARCHAR",
                };
                format!(
                    "CAST({} AS {kind}) AS {}",
                    value(table, column.name, column.logical_type),
                    column.name
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE {} AS SELECT {columns};",
            table.replace('.', "_")
        ))?;
    }
    Ok(())
}

/// The site's name of the code each column a contract names holds here.
fn name_codes(connection: &Connection) -> anyhow::Result<()> {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"
    ))?;
    connection.execute_batch("DELETE FROM silver_court_auction_code;")?;
    for group in contract["common_codes"]["groups"]
        .as_array()
        .context("the contract lists the code groups")?
    {
        let text = |field: &str| group[field].as_str();
        let system = text("system").context("a group's system")?;
        for column in group["names"].as_array().into_iter().flatten() {
            let column = column.as_str().context("a column's name")?;
            connection.execute(
                "INSERT INTO silver_court_auction_code (system_code, owner_code, group_code, code, name, \
                   source_snapshot_id) VALUES (?, ?, ?, ?, 'the name of ' || ?, 'source_snapshot_id')",
                duckdb::params![
                    system,
                    text("owner").unwrap_or(system),
                    text("group").context("a group's name")?,
                    column,
                    column
                ],
            )?;
        }
    }
    Ok(())
}

/// The inputs of `auction` with `served` standing, and `lines` (`place, code, until`) their places' numbers.
fn setup(
    connection: &Connection,
    auction: &Auction,
    served: &[&str],
    lines: &[(&str, &str, Option<&str>)],
) -> anyhow::Result<()> {
    let places = crate::place_id_join::test_places(served, &[]);
    let lines = lines
        .iter()
        .map(|(place, code, until)| {
            let until = until.map_or_else(|| "NULL".to_owned(), |until| format!("'{until}'"));
            format!(
                "('parcel', '99', '{place}', '{code}', '2098-01-01', {until}, 'synthetic-release', \
                 TIMESTAMP '2099-01-01', 1)"
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "{places} {bridge} INSERT INTO gold_place_id_bridge VALUES {lines}; \
         CREATE OR REPLACE TABLE silver_legal_dong_code_change (kind VARCHAR, old_code VARCHAR, \
           new_code VARCHAR, level VARCHAR, effective_date VARCHAR, source VARCHAR); \
         CREATE OR REPLACE TABLE silver_legal_dong_code_current (code VARCHAR, level VARCHAR, \
           current_code VARCHAR, status VARCHAR, hops INTEGER, last_hop_effective VARCHAR); \
         CREATE OR REPLACE TABLE silver_parcel_lineage AS SELECT '{OLD}' AS predecessor_pnu, \
           '{PNU}' AS successor_pnu, 'parcel_number_change' AS relation, 'official' AS grade, \
           'official' AS evidence_kind, 'official:x' AS evidence_ref, 'a' AS from_snapshot_id, \
           'b' AS to_snapshot_id, '3' AS rules_version, TIMESTAMPTZ '2099-01-01 00:00:00+00' AS derived_at_utc, \
           'run' AS derivation_run_id; \
         CREATE OR REPLACE TABLE silver_parcel_lineage_run AS SELECT 'a' AS from_snapshot_id, \
           'b' AS to_snapshot_id, '99' AS sido, '3' AS rules_version, 'run' AS derivation_run_id, \
           1::BIGINT AS row_count, TIMESTAMPTZ '2099-01-01 00:00:00+00' AS derived_at_utc, 'm' AS marker_id;",
        bridge = crate::place_id_join::TEST_BRIDGE
    ))?;
    fill(connection, auction)?;
    connection.execute_batch(
        "UPDATE silver_media_paper_check SET sha256 = 'paper-received', shown_sha256 = 'paper-shown', shown_size_bytes = 1; \
         INSERT INTO silver_media_paper_check SELECT base.* REPLACE ('paper-withheld' AS sha256, NULL AS shown_sha256, NULL AS shown_size_bytes) \
           FROM silver_media_paper_check base;",
    )?;
    connection.execute_batch(
        &auction
            .rows
            .replace("@pnu@", PNU)
            .replace("@old@", OLD)
            .replace("@other@", OTHER)
            .replace("@gone@", GONE),
    )?;
    if auction.section == COURT.section {
        name_codes(connection)?;
    }
    Ok(())
}

type Row = (String, String, Option<String>, String);

fn built(connection: &Connection, auction: &Auction) -> anyhow::Result<Vec<Row>> {
    Ok(connection
        .prepare(&format!(
            "SELECT pnu, {}_json, place_id, row_digest FROM built ORDER BY pnu",
            auction.section
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?)
}

/// Every document `stage` builds of the inputs of `auction`.
fn documents(auction: &Auction, stage: &dyn KindVersionsStage) -> anyhow::Result<Vec<Row>> {
    documents_after(auction, stage, "")
}

/// Every document `stage` builds of the inputs of `auction` once `change` is made to them.
fn documents_after(
    auction: &Auction,
    stage: &dyn KindVersionsStage,
    change: &str,
) -> anyhow::Result<Vec<Row>> {
    let connection = open_engine(None, None)?;
    setup(
        &connection,
        auction,
        &[PNU, OTHER],
        &[
            ("P-1", OLD, Some("2099-01-01")),
            ("P-1", PNU, None),
            ("P-2", OTHER, None),
        ],
    )?;
    connection.execute_batch(change)?;
    read_for_test(stage, &connection, EDITION, "")?;
    stage.build(
        &connection,
        true,
        "999990000000000001",
        "2099-01-01T00:00:00Z",
    )?;
    crate::kind_versions_stage::ensure_no_commit_tables(&connection)?;
    built(&connection, auction)
}

/// How many `list` of the document holds, and the path each was placed by.
fn paths(document: &str, list: &str) -> anyhow::Result<Vec<Option<String>>> {
    let document: Value = serde_json::from_str(document)?;
    Ok(document[list]
        .as_array()
        .with_context(|| format!("the document lists its {list}"))?
        .iter()
        .map(|entry| entry["attached_via"].as_str().map(str::to_owned))
        .collect())
}

#[test]
fn a_folder_s_documents_are_the_stage_s() -> anyhow::Result<()> {
    for auction in [&PUBLIC, &COURT] {
        let of_folder = documents(auction, crate::dataset_folders::stage(auction.folder)?)?;
        let of_stage = documents(auction, auction.stage)?;
        assert_eq!(of_stage.len(), 2, "{}", auction.folder);
        for (folder, stage) in of_folder.iter().zip(&of_stage) {
            let values = |row: &Row| serde_json::from_str::<Value>(&row.1);
            assert_eq!(values(folder)?, values(stage)?, "{}", auction.folder);
        }
        // Byte for byte, with the place and the digest.
        assert!(of_folder == of_stage, "{}", auction.folder);
        // The number the parcel stood under before leads to it; the ceiling leaves rounds of the other parcel out.
        let own = |rounds: usize| vec![None; rounds];
        let carried = Some("lineage:official".to_owned());
        assert_eq!(paths(&of_folder[0].1, "rounds")?, [carried, None]);
        let kept = paths(&of_folder[1].1, "rounds")?;
        assert_eq!(kept, own(3), "{}", auction.folder);
    }
    Ok(())
}

/// A paper is named by the file it is shown as. One the checks withhold, or have not read, keeps its name, its format and its
/// place in its list and loses its file.
#[test]
fn a_document_names_the_files_of_the_shown_papers_only() -> anyhow::Result<()> {
    let of = |entries: &Value, key: &str| -> Vec<Value> {
        let entries = entries.as_array().into_iter().flatten();
        entries.map(|entry| entry[key].clone()).collect()
    };
    let files = ["shown", "withheld", "unchecked"].map(|paper| format!("paper-{paper}"));
    let folder = crate::dataset_folders::stage(PUBLIC.folder)?;
    for stage in [folder, PUBLIC.stage as &dyn KindVersionsStage] {
        let text = &documents(&PUBLIC, stage)?[0].1;
        let named = files.each_ref().map(|file| text.contains(file.as_str()));
        assert_eq!(named, [true, false, false]);
        // A PDF is a paper whatever list it came in, and a file of a paper list is one whatever its format.
        for file in [
            "paper-received",
            "paper-photo",
            "paper-original",
            "paper-map",
            "attached-image",
            // The provider names a file as it likes, a person's name included.
            "합성이름",
        ] {
            assert!(!text.contains(file), "{file}");
        }
        let document: Value = serde_json::from_str(text)?;
        assert!(of(&document["rounds"][0]["photos"], "sha256").contains(&"paper-shown".into()));
        for (list, name, said) in [
            (
                &document["items"][0]["detail"]["apsl_evl_clg_list"],
                "apsl_evl_org_nm",
                ["first", "second", "third"].map(Value::from),
            ),
            (
                &document["announcements"][0]["atch_file_list"],
                "paper_kind",
                ["appraisal".into(), "notice".into(), Value::Null],
            ),
        ] {
            assert_eq!(of(list, name), said);
            for (key, shown) in [("sha256", "paper-shown"), ("size_bytes", "1")] {
                assert_eq!(of(list, key), [shown.into(), Value::Null, Value::Null]);
            }
            assert_eq!(of(list, "media_format"), ["pdf", "pdf", "pdf"]);
        }
    }
    let folder = crate::dataset_folders::stage(COURT.folder)?;
    for stage in [folder, COURT.stage as &dyn KindVersionsStage] {
        for (change, shown) in [
            ("", true),
            (
                "UPDATE silver_media_paper_check SET shown_sha256 = NULL;",
                false,
            ),
            ("DELETE FROM silver_media_paper_check;", false),
        ] {
            let text = &documents_after(&COURT, stage, change)?[0].1;
            assert_eq!(text.contains("paper-shown"), shown, "{change}");
            assert!(!text.contains("paper-photo"));
            assert!(!text.contains("paper-received"));
            let document: Value = serde_json::from_str(text)?;
            let appraisal = &document["rounds"][0]["detail"]["appraisal"];
            assert!(appraisal["opinion"].is_string());
            assert_eq!(appraisal["report"].is_object(), shown);
        }
    }
    Ok(())
}

#[test]
fn a_document_holds_the_registry_s_fields_and_no_other() -> anyhow::Result<()> {
    for auction in [&PUBLIC, &COURT] {
        let documents = documents(auction, crate::dataset_folders::stage(auction.folder)?)?;
        let schema: Value = serde_json::from_str(auction.schema)?;
        let (mut recorded, mut written) = (BTreeSet::new(), BTreeSet::new());
        schema_paths(
            &schema["properties"][auction.section],
            auction.section,
            &mut recorded,
        );
        json_paths(
            &serde_json::from_str(&documents[0].1)?,
            auction.section,
            &mut written,
        );
        assert_eq!(written, recorded);
    }
    Ok(())
}

/// Only the bridge moves: the place that stood under [`LEFT`] stands under [`MOVED`] now, and both are built again.
#[test]
fn a_place_s_new_number_builds_both_its_numbers_again() -> anyhow::Result<()> {
    for auction in [&PUBLIC, &COURT] {
        let folder = crate::dataset_folders::stage(auction.folder)?;
        assert!(folder.inputs().contains(&BRIDGE_SOURCE.as_str()));
        let connection = open_engine(None, None)?;
        let state = |lines: &[(&str, &str, Option<&str>)]| -> anyhow::Result<()> {
            setup(&connection, auction, &[PNU, OTHER, LEFT, MOVED], lines)?;
            connection.execute_batch(&format!(
                "UPDATE {} SET pnu = '{LEFT}' WHERE pnu = '{OTHER}';",
                auction.items
            ))?;
            Ok(())
        };
        let (_, targets) = partial_for_test(
            folder,
            &connection,
            EDITION,
            &[BRIDGE_SOURCE.as_str()],
            &|| state(&[("P-1", PNU, None), ("P-3", LEFT, None)]),
            &|| {
                state(&[
                    ("P-1", PNU, None),
                    ("P-3", LEFT, Some("2099-01-01")),
                    ("P-3", MOVED, None),
                ])
            },
        )?;
        let named: Vec<String> = connection
            .prepare("SELECT pnu FROM targets ORDER BY pnu")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        assert_eq!(
            (targets, named),
            (2, vec![LEFT.to_owned(), MOVED.to_owned()])
        );
        folder.build(
            &connection,
            false,
            "999990000000000002",
            "2099-01-02T00:00:00Z",
        )?;
        let rows = built(&connection, auction)?;
        assert_eq!(rows.len(), 1, "{}", auction.folder);
        assert_eq!(
            (rows[0].0.as_str(), rows[0].2.as_deref()),
            (MOVED, Some("P-3"))
        );
        assert!(paths(&rows[0].1, "rounds")?
            .iter()
            .all(|via| via.as_deref() == Some("lineage:official")));
    }
    Ok(())
}
