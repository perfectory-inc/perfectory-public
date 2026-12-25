//! The stage's parts on the placement's own synthetic inputs (codes and PNUs of prefix 99999): a
//! deal written under a superseded code is built by the part its parcel lies in, each part's
//! documents are the ones one build of everything makes, and a row that names no part is counted
//! and left out. A test's codes share their first five digits, so its parts are their first eight.

use duckdb::Connection;

use super::*;
use crate::kind_versions_parts::{build_cut, Cut};
use crate::kind_versions_stage::{targets_from_spools, BASE_SUFFIX};
use crate::real_transaction_placement_stage::tests::{
    deal, inputs, pnu, NEW, NEW_NAME, OLD, OLD_NAME, OTHER, OTHER_NAME,
};

const TEST: RealTransactionKind = RealTransactionKind { part_digits: 8 };
const OLD_PART: &str = "99999101";
const NEW_PART: &str = "99999201";
const OTHER_PART: &str = "99999102";

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

/// The documents of `table`: `pnu → (transaction_total, row_digest)`.
type Documents = BTreeMap<String, (i64, String)>;

fn documents(connection: &Connection, table: &str) -> anyhow::Result<Documents> {
    let rows = connection
        .prepare(&format!(
            "SELECT pnu, transaction_total, row_digest FROM {table}"
        ))?
        .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

/// The registers [`inputs`] may leave empty.
const REGISTERS: [&str; 5] = [
    "titles",
    "ownership",
    "land_history",
    "sub_parcels",
    "permits",
];

/// The tables beside [`inputs`]' that the shared build and the spool leave.
fn shared(connection: &Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE TABLE {CODE_NAMES} AS SELECT * FROM code_names; \
         CREATE TABLE {CODE_CURRENT} AS SELECT * FROM code_current_read; \
         CREATE TABLE {LINEAGE_READ} AS SELECT * FROM lineage; \
         CREATE TABLE served AS SELECT pnu FROM parcels; \
         CREATE TABLE place_ids AS SELECT pnu, 'P-' || pnu AS place_id, \
         CAST(NULL AS VARCHAR) AS place_unit, CAST(NULL AS VARCHAR) AS place_code_until FROM parcels;"
    ))?;
    // A build drops the registers it read, and an empty spool leaves no file for the comparison: a
    // copy of each stays, with the row of a lot that has no parcel and no deal.
    for register in REGISTERS {
        connection.execute_batch(&format!(
            "CREATE TABLE {register}_read AS SELECT * FROM {register} \
             UNION ALL BY NAME SELECT '{}' AS pnu;",
            pnu(OTHER, 9999, 0)
        ))?;
    }
    Ok(())
}

/// Spools one side of the inputs, its deals and its land the rows of the tables `deals` and `land`,
/// and returns the rows of the deals no part reads.
fn spool_side(
    connection: &Connection,
    (deals, land): (&str, &str),
    suffix: &str,
    dir_text: &str,
) -> anyhow::Result<u64> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {DEALS_READ} AS SELECT * FROM {deals}; \
         COPY (SELECT pnu, substr(pnu, 1, 2) AS sido FROM served) TO '{dir_text}/served{suffix}' \
         (FORMAT parquet, PARTITION_BY (sido));"
    ))?;
    RealTransactionKind::reference(connection)?;
    TEST.links(connection)?;
    RealTransactionKind::lot_sources(connection, suffix)?;
    let mut spools = vec![
        (TEST.lineage_query(), "rt_lineage".to_owned()),
        (TEST.deals_query(), DEALS.to_owned()),
        (TEST.pnu_query("served"), "rt_parcels".to_owned()),
        (TEST.pnu_query(land), "rt_land".to_owned()),
    ];
    spools.extend(REGISTERS.map(|register| {
        (
            TEST.pnu_query(&format!("{register}_read")),
            format!("rt_{register}"),
        )
    }));
    let mut unkeyed = 0;
    for (query, name) in &spools {
        let without = spool_by_part(connection, query, name, suffix, dir_text)?;
        assert!(name == DEALS || without == 0, "{name}");
        unkeyed += without;
    }
    Ok(unkeyed)
}

/// Builds the documents of one spooled side: every one, or those `targets` names.
fn build_side(
    connection: &Connection,
    dir: &std::path::Path,
    side: &str,
    all: bool,
) -> anyhow::Result<(u64, Documents)> {
    let dir_text = text_of(dir)?;
    let read = |name: &str| {
        let spool = format!("{name}{side}/sido=99");
        dir.join(&spool).is_dir().then(|| {
            format!("read_parquet('{dir_text}/{spool}/*.parquet', hive_partitioning = false)")
        })
    };
    TEST.load_more(connection, &read, "")?;
    TEST.create_built(connection)?;
    let parts = build_cut(
        &TEST,
        connection,
        all,
        "999990000000000001",
        "2099-03-01T00:00:00Z",
        &Cut { digits: 8, rows: 1 },
    )?;
    Ok((parts, documents(connection, "built")?))
}

fn text_of(dir: &std::path::Path) -> anyhow::Result<String> {
    Ok(dir
        .to_str()
        .context("the spool directory is UTF-8")?
        .replace('\\', "/"))
}

#[test]
fn a_chain_of_links_is_one_group_whose_members_read_each_other() {
    // c -> b -> a: a's build must see c's rows, which no single link says.
    let found = readers(&[pair("c", "b"), pair("b", "a"), pair("x", "y")]);
    let expected: BTreeSet<(String, String)> = [
        ("a", "b"),
        ("a", "c"),
        ("b", "a"),
        ("b", "c"),
        ("c", "a"),
        ("c", "b"),
        ("x", "y"),
        ("y", "x"),
    ]
    .into_iter()
    .map(|(node, part)| pair(node, part))
    .collect();
    assert_eq!(found, expected);
    assert!(readers(&[]).is_empty());
}

#[test]
fn each_part_builds_the_documents_one_build_of_everything_makes() -> anyhow::Result<()> {
    // 가동 (OLD) became 신구 가동 (NEW): the served parcels carry the new code only, so the deal written
    // under the old name belongs to the new code's part.
    let day = "2098-02-01";
    let deals = [
        deal("a-1", OLD_NAME, "12", day, 1000.0),
        deal("b-1", NEW_NAME, "20", day, 1000.0),
        deal("c-1", OTHER_NAME, "30", day, 1000.0),
        // An address no 법정동 has: the deal names no part.
        deal("d-1", "합성도 합성시 없는동", "40", day, 1000.0),
    ];
    // The parcel the old code's deal is carried to, the new code's own, the other part's, and a
    // factory lot no deal is on.
    let parcels = [
        pnu(NEW, 12, 0),
        pnu(NEW, 20, 0),
        pnu(OTHER, 30, 0),
        pnu(OTHER, 77, 0),
    ];
    let land: Vec<(String, &str, f64)> = parcels
        .iter()
        .map(|parcel| (parcel.clone(), "공장용지", 1000.0))
        .collect();
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &[])?;
    shared(&connection)?;
    connection.execute_batch(
        "CREATE TABLE all_deals AS SELECT * FROM deals_raw; \
         CREATE TABLE factory_lots AS SELECT pnu FROM land;",
    )?;

    // Everything in one build.
    placement::place(&connection, &rt_contract()?["place_inference"])?;
    gold::gold_rows(&connection)?;
    let whole = documents(&connection, "gold_rows")?;
    assert_eq!(
        whole
            .iter()
            .map(|(pnu, (total, _))| (pnu.clone(), *total))
            .collect::<BTreeMap<_, _>>(),
        parcels
            .iter()
            .cloned()
            .zip([1, 1, 1, 0])
            .collect::<BTreeMap<_, _>>()
    );

    // The same inputs, spooled by the part that reads each row.
    let dir = tempfile::tempdir()?;
    assert_eq!(
        spool_side(
            &connection,
            ("all_deals", "land"),
            "",
            &text_of(dir.path())?
        )?,
        1
    );
    let (parts, built) = build_side(&connection, dir.path(), "", true)?;
    // The deal under the old code is read by its own part and by the part the code became; the
    // deal without a part is nowhere.
    let copies = connection
        .prepare("SELECT row_key, part FROM rt_deals ORDER BY 1, 2")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        copies,
        [
            pair("a-1", OLD_PART),
            pair("a-1", NEW_PART),
            pair("b-1", OLD_PART),
            pair("b-1", NEW_PART),
            pair("c-1", OTHER_PART),
        ]
    );
    assert_eq!(parts, 3);
    assert_eq!(built, whole);
    Ok(())
}

/// Builds the parcels the two spooled sides' difference names, holds the base's documents with those
/// in their place to a build of everything, and returns the parcels named.
fn built_from_the_change(
    connection: &Connection,
    dir: &std::path::Path,
) -> anyhow::Result<Vec<String>> {
    targets_from_spools(&TEST, connection, dir, &[])?;
    let targets = connection
        .prepare("SELECT pnu FROM targets ORDER BY 1")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let (_, mut documents) = build_side(connection, dir, BASE_SUFFIX, true)?;
    let (_, some) = build_side(connection, dir, "", false)?;
    let (_, whole) = build_side(connection, dir, "", true)?;
    assert_ne!(documents, whole, "the change moves a document");
    assert!(some.keys().all(|pnu| targets.contains(pnu)));
    for pnu in &targets {
        documents.remove(pnu);
    }
    documents.extend(some);
    assert_eq!(documents, whole);
    Ok(targets)
}

/// A changed deal names the parcels of its group of lots and those the lineage carries the group's
/// deals to; building those alone gives the documents a build of everything gives, and no other
/// parcel's document differs.
#[test]
fn a_changed_deal_builds_its_group_of_lots_and_the_rest_stand() -> anyhow::Result<()> {
    let day = "2098-02-01";
    let base = [
        deal("a-1", OLD_NAME, "12", day, 1000.0),
        deal("b-1", OTHER_NAME, "30", day, 1000.0),
        deal("c-1", OTHER_NAME, "3**", day, 810.0),
        deal("d-1", OTHER_NAME, "45", day, 1000.0),
    ];
    let parcels: Vec<String> = [
        (NEW, 12),
        (NEW, 20),
        (OTHER, 30),
        (OTHER, 31),
        (OTHER, 45),
        (OTHER, 300),
        (OTHER, 301),
        // Lot 40 was renumbered to it.
        (OTHER, 600),
    ]
    .into_iter()
    .map(|(code, lot)| pnu(code, lot, 0))
    .collect();
    let land: Vec<(String, &str, f64)> = parcels
        .iter()
        .zip([1000.0, 900.0, 1000.0, 700.0, 1000.0, 810.0, 950.0, 640.0])
        .map(|(parcel, area)| (parcel.clone(), "공장용지", area))
        .collect();
    // The deal that changes or is new, and the parcels the change names.
    for (changed, named) in [
        (
            deal("n-1", OTHER_NAME, "31", day, 700.0),
            vec![pnu(OTHER, 30, 0), pnu(OTHER, 31, 0)],
        ),
        (
            deal("c-1", OTHER_NAME, "3**", day, 950.0),
            vec![pnu(OTHER, 300, 0), pnu(OTHER, 301, 0)],
        ),
        (
            deal("n-2", OTHER_NAME, "40", day, 640.0),
            vec![pnu(OTHER, 45, 0), pnu(OTHER, 600, 0)],
        ),
        (
            deal("a-1", OLD_NAME, "12", day, 990.0),
            vec![pnu(NEW, 12, 0)],
        ),
    ] {
        let connection = inputs(&base, &[(OLD, NEW)], &parcels, &land, &[])?;
        connection.execute_batch(&format!(
            "INSERT INTO lineage VALUES ('{from}', '{to}', 'jibun_change', 'official', 'synthetic', 'synthetic'); \
             CREATE TABLE old_deals AS SELECT * FROM deals_raw; \
             CREATE TABLE changed AS SELECT * FROM deals_raw LIMIT 0; \
             INSERT INTO changed VALUES {changed}; \
             CREATE TABLE new_deals AS SELECT * FROM deals_raw ANTI JOIN changed USING (row_key) \
             UNION ALL SELECT * FROM changed;",
            from = pnu(OTHER, 40, 0),
            to = pnu(OTHER, 600, 0),
        ))?;
        shared(&connection)?;
        let dir = tempfile::tempdir()?;
        let dir_text = text_of(dir.path())?;
        spool_side(&connection, ("old_deals", "land"), BASE_SUFFIX, &dir_text)?;
        spool_side(&connection, ("new_deals", "land"), "", &dir_text)?;

        assert_eq!(
            built_from_the_change(&connection, dir.path())?,
            named,
            "{changed}"
        );
    }
    Ok(())
}

/// Hundreds of deals on hundreds of lots of three 법정동 (unmasked, masked, under a retired code and on
/// renumbered lots): whatever changes, the build of what the change names and a build of everything
/// give the same documents.
#[test]
fn a_build_of_the_change_is_a_build_of_everything() -> anyhow::Result<()> {
    let mut seed = 7_u32;
    let mut below = |bound: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) % bound
    };
    let mut lots = BTreeSet::new();
    for _ in 0..360 {
        let code = if below(3) == 0 { NEW } else { OTHER };
        lots.insert(pnu(code, below(399) + 1, below(3)));
    }
    let parcels: Vec<String> = lots.iter().cloned().collect();
    let land: Vec<(String, &str, f64)> = parcels
        .iter()
        .map(|parcel| {
            let category = if below(2) == 0 { "공장용지" } else { "대" };
            (
                parcel.clone(),
                category,
                f64::from(below(9000)) / 10.0 + 50.0,
            )
        })
        .collect();
    let mut deals = Vec::new();
    for index in 0..700 {
        let (parcel, _, area) = &land[usize::try_from(below(u32::try_from(land.len())?))?];
        let (main, sub): (u32, u32) = (parcel[11..15].parse()?, parcel[15..19].parse()?);
        let main_text = main.to_string();
        let jibun = match below(3) {
            0 => format!("{}{}", &main_text[..1], "*".repeat(main_text.len() - 1)),
            1 if sub > 0 => format!("{main}-{sub}"),
            // A lot that may have no parcel.
            1 => (below(399) + 1).to_string(),
            _ => main_text,
        };
        let name = match (parcel.starts_with(NEW), below(2)) {
            (true, 0) => OLD_NAME,
            (true, _) => NEW_NAME,
            _ => OTHER_NAME,
        };
        let day = format!("2097-{:02}-{:02}", below(12) + 1, below(28) + 1);
        deals.push(deal(&format!("k-{index:04}"), name, &jibun, &day, *area));
    }
    let carried = parcels
        .iter()
        .step_by(9)
        .map(|parcel| {
            let from = pnu(&parcel[..10], below(399) + 1, 0);
            format!("('{from}', '{parcel}', 'jibun_change', 'official', 'synthetic', 'synthetic')")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &[])?;
    connection.execute_batch(&format!(
        "INSERT INTO lineage VALUES {carried}; \
         CREATE TABLE old_deals AS SELECT * FROM deals_raw WHERE right(row_key, 2) <> '99'; \
         CREATE TABLE old_land AS SELECT * FROM land;"
    ))?;
    shared(&connection)?;
    let named = |change: &str| -> anyhow::Result<usize> {
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TABLE new_deals AS SELECT * FROM old_deals; \
                 CREATE OR REPLACE TABLE new_land AS SELECT * FROM old_land; {change}"
            ))
            .with_context(|| change.to_owned())?;
        let dir = tempfile::tempdir()?;
        let dir_text = text_of(dir.path())?;
        spool_side(
            &connection,
            ("old_deals", "old_land"),
            BASE_SUFFIX,
            &dir_text,
        )?;
        spool_side(&connection, ("new_deals", "new_land"), "", &dir_text)?;
        Ok(built_from_the_change(&connection, dir.path())?.len())
    };
    let added = "INSERT INTO new_deals SELECT * FROM all_deals WHERE right(row_key, 2) = '99';";
    connection.execute_batch("CREATE TABLE all_deals AS SELECT * FROM deals_raw;")?;
    let corrected =
        "UPDATE new_deals SET deal_amount_10k_krw = 77, land_area_m2 = land_area_m2 + 3.1 \
                     WHERE right(row_key, 2) = '11';";
    let cancelled = "UPDATE new_deals SET cancelled = true, cancel_date = DATE '2098-01-05' \
                     WHERE right(row_key, 2) = '22';";
    let withdrawn = "DELETE FROM new_deals WHERE right(row_key, 2) = '33';";
    for change in [added, corrected, cancelled, withdrawn] {
        let count = named(change)?;
        assert!(count < parcels.len(), "{change}: {count}");
    }
    // The register moves the parcels a masked deal may be on.
    let register = "UPDATE new_land SET area_m2 = area_m2 + 40 WHERE hash(pnu) % 7 = 0;";
    named(register)?;
    named(&[added, corrected, cancelled, withdrawn, register].concat())?;
    Ok(())
}

/// 분양권·입주권 is collected and loaded but out of the launch (owner 2026-12-18): the contract's one
/// switch leaves it out of the documents.
#[test]
fn the_contract_serves_every_dataset_but_the_presale_rights() -> anyhow::Result<()> {
    assert_eq!(
        unserved_sql()?.as_deref(),
        Some("'real_transaction_apartment_presale'")
    );
    Ok(())
}
