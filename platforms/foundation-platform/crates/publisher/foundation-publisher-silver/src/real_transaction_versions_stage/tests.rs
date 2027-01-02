//! The stage's parts on the placement's own synthetic inputs (codes and PNUs of prefix 99999): a
//! deal is built by the part its parcel was born in, whatever code it is written under, each part's
//! documents are the ones one build of everything makes, and a row that names no part is counted
//! and left out. A test's codes share their first five digits, so its parts are their first eight.

use std::path::Path;

use duckdb::Connection;

use super::*;
use crate::kind_versions_parts::{build_cut, Cut};
use crate::kind_versions_stage::{load_region, targets_from_spools, BASE_SUFFIX};
use crate::real_transaction_placement_stage::tests::{
    deal, had, inputs, pnu, NEW, NEW_NAME, OLD, OLD_NAME, OTHER, OTHER_NAME,
};

const TEST: RealTransactionKind = RealTransactionKind { part_digits: 8 };
const OLD_PART: &str = "99999101";
const NEW_PART: &str = "99999201";
const OTHER_PART: &str = "99999102";

fn pair(a: &str, b: &str) -> (String, String) {
    (a.to_owned(), b.to_owned())
}

/// The documents of `table`: the number of its place → `(transaction_total, row_digest)`.
type Documents = BTreeMap<String, (i64, String)>;

fn documents(connection: &Connection, table: &str) -> anyhow::Result<Documents> {
    let rows = connection
        .prepare(&format!(
            "SELECT substr(place_id, 3), transaction_total, row_digest FROM {table}"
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
         CREATE TABLE gold_place_id_registry AS SELECT 'parcel' AS unit, left(place_unit, 2) AS scope, place_id, \
           'current' AS status, pnu AS current_code, 1::BIGINT AS version_seq FROM served; \
         CREATE TABLE gold_place_number AS SELECT n.pnu, n.place_id, s.place_unit, 1::BIGINT AS version_seq \
           FROM place_numbers n JOIN served s USING (place_id); \
         CREATE TABLE silver_legal_dong_code_current AS SELECT * FROM code_current_read;"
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

/// Spools one side of the inputs under `dir`, its deals and its land the rows of the tables `deals` and `land`,
/// and returns the rows of the deals no part reads.
fn spool_side(
    connection: &Connection,
    (deals, land): (&str, &str),
    suffix: &str,
    dir: &Path,
) -> anyhow::Result<u64> {
    let dir_text = text_of(dir)?;
    place_door::spool_places(connection, &Source::Local, suffix, &dir_text)?;
    place_door::leave_door(connection, suffix, &dir_text)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {DEALS_READ} AS SELECT * FROM {deals};"
    ))?;
    placement::address_tables(connection, CODE_NAMES, CODE_CURRENT)?;
    assert_eq!(TEST.spool_numbers(connection, suffix, &dir_text)?, 0);
    let mut spools = vec![
        (TEST.deals_query(), DEALS.to_owned()),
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
        let without = spool_by_part(connection, query, name, suffix, &dir_text)?;
        assert!(name == DEALS || without == 0, "{name}");
        unkeyed += without;
    }
    place_door::keep_other_numbers(connection, dir, &[], suffix, suffix)?;
    Ok(unkeyed)
}

/// Builds the documents of the side spooled under `dir`: every one, or those `targets` names.
fn build_side(connection: &Connection, dir: &Path, all: bool) -> anyhow::Result<(u64, Documents)> {
    load_region(&TEST, connection, dir, "", "99")?;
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

fn text_of(dir: &Path) -> anyhow::Result<String> {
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
    // 가동 (OLD) became 신구 가동 (NEW). Lot 12 was born under the old code and lots 20 and 21 under the new one, so a deal
    // of either name may belong to the other's part. Of lot 20 a deal, and of lot 21 the land register, says the number
    // it had under the old code, which the registry does not know.
    let day = "2098-02-01";
    let deals = [
        deal("a-1", OLD_NAME, "12", day, 1000.0),
        deal("b-1", NEW_NAME, "20", day, 1000.0),
        deal("c-1", OTHER_NAME, "30", day, 1000.0),
        // An address no 법정동 has: the deal names no part.
        deal("d-1", "합성도 합성시 없는동", "40", day, 1000.0),
        deal("e-1", NEW_NAME, "12", day, 1000.0),
        deal("f-1", OLD_NAME, "20", day, 1000.0),
    ];
    // The parcel born under the old code, the new code's own two, the other part's, and a factory lot no deal is on.
    let parcels = [
        pnu(NEW, 12, 0),
        pnu(NEW, 20, 0),
        pnu(NEW, 21, 0),
        pnu(OTHER, 30, 0),
        pnu(OTHER, 77, 0),
    ];
    let mut written = parcels.clone();
    written[2] = pnu(OLD, 21, 0);
    let land: Vec<(String, &str, f64)> = written
        .iter()
        .map(|parcel| (parcel.clone(), "공장용지", 1000.0))
        .collect();
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &[])?;
    had(&connection, &parcels[0], &pnu(OLD, 12, 0))?;
    shared(&connection)?;
    // The one build of everything is told what the parts work out.
    connection.execute_batch(&format!(
        "INSERT INTO place_numbers SELECT '{OLD}' || substr(pnu, 11), place_id, shown_pnu \
         FROM place_numbers WHERE pnu IN ('{}', '{}');",
        parcels[1], parcels[2]
    ))?;
    connection.execute_batch(
        "CREATE TABLE all_deals AS SELECT * FROM deals_raw; CREATE TABLE all_land AS SELECT * FROM land;",
    )?;

    // Everything in one build.
    placement::place(&connection, &rt_contract()?["place_inference"])?;
    connection
        .execute_batch("CREATE TABLE factory_lots AS SELECT DISTINCT lot AS place_id FROM land;")?;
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
            .zip([2, 2, 0, 1, 0])
            .collect::<BTreeMap<_, _>>()
    );

    // The same inputs, spooled by the part that reads each row.
    let dir = tempfile::tempdir()?;
    let deals_without_a_part = spool_side(&connection, ("all_deals", "all_land"), "", dir.path())?;
    assert_eq!(deals_without_a_part, 1);
    let (parts, built) = build_side(&connection, dir.path(), true)?;
    // A deal of either code is read by both codes' parts; the deal without a part is nowhere.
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
            pair("e-1", OLD_PART),
            pair("e-1", NEW_PART),
            pair("f-1", OLD_PART),
            pair("f-1", NEW_PART),
        ]
    );
    assert_eq!(parts, 3);
    assert_eq!(built, whole);
    Ok(())
}

/// Builds the parcels the two spooled sides' difference names, holds the documents of the base (spooled alone under
/// `base`) with those in their place to a build of everything, and returns the parcels named.
fn built_from_the_change(
    connection: &Connection,
    dir: &Path,
    base: &Path,
) -> anyhow::Result<Vec<String>> {
    place_door::leave_moved_places(connection, dir, true)?;
    targets_from_spools(&TEST, connection, dir, &[])?;
    let targets = connection
        .prepare("SELECT substr(place_id, 3) FROM targets ORDER BY 1")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let (_, mut documents) = build_side(connection, base, true)?;
    let (_, some) = build_side(connection, dir, false)?;
    let (_, whole) = build_side(connection, dir, true)?;
    assert_ne!(documents, whole, "the change moves a document");
    assert!(some.keys().all(|pnu| targets.contains(pnu)));
    for pnu in &targets {
        documents.remove(pnu);
    }
    documents.extend(some);
    assert_eq!(documents, whole);
    Ok(targets)
}

/// A changed deal names the parcels that have had a number of its group of lots; building those alone gives the
/// documents a build of everything gives, and no other parcel's document differs.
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
        // It was lot 40 before.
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
        had(&connection, &pnu(NEW, 12, 0), &pnu(OLD, 12, 0))?;
        had(&connection, &pnu(OTHER, 600, 0), &pnu(OTHER, 40, 0))?;
        connection.execute_batch(&format!(
            "CREATE TABLE old_deals AS SELECT * FROM deals_raw; \
             CREATE TABLE all_land AS SELECT * FROM land; \
             CREATE TABLE changed AS SELECT * FROM deals_raw LIMIT 0; \
             INSERT INTO changed VALUES {changed}; \
             CREATE TABLE new_deals AS SELECT * FROM deals_raw ANTI JOIN changed USING (row_key) \
             UNION ALL SELECT * FROM changed;"
        ))?;
        shared(&connection)?;
        let (dir, base) = (tempfile::tempdir()?, tempfile::tempdir()?);
        spool_side(&connection, ("old_deals", "all_land"), "", base.path())?;
        spool_side(
            &connection,
            ("old_deals", "all_land"),
            BASE_SUFFIX,
            dir.path(),
        )?;
        spool_side(&connection, ("new_deals", "all_land"), "", dir.path())?;

        assert_eq!(
            built_from_the_change(&connection, dir.path(), base.path())?,
            named,
            "{changed}"
        );
    }
    Ok(())
}

/// Numbers that look random and are the same in every run.
struct Seeded(u32);

impl Seeded {
    fn below(&mut self, bound: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 16) % bound
    }
}

/// A parcel with its 지목 and area.
type Lot = (String, &'static str, f64);

/// Hundreds of lots of two 법정동 and 700 deals on them: unmasked, masked, under a retired code and on lots nobody has.
fn hundreds_of_deals(seeded: &mut Seeded) -> anyhow::Result<(Vec<Lot>, Vec<String>)> {
    let mut lots = BTreeSet::new();
    for _ in 0..360 {
        let code = if seeded.below(3) == 0 { NEW } else { OTHER };
        lots.insert(pnu(code, seeded.below(399) + 1, seeded.below(3)));
    }
    let land: Vec<Lot> = lots
        .into_iter()
        .map(|parcel| {
            let category = if seeded.below(2) == 0 {
                "공장용지"
            } else {
                "대"
            };
            (
                parcel,
                category,
                f64::from(seeded.below(9000)) / 10.0 + 50.0,
            )
        })
        .collect();
    let mut deals = Vec::new();
    for index in 0..700 {
        let (parcel, _, area) = &land[usize::try_from(seeded.below(u32::try_from(land.len())?))?];
        let (main, sub): (u32, u32) = (parcel[11..15].parse()?, parcel[15..19].parse()?);
        let main_text = main.to_string();
        let jibun = match seeded.below(3) {
            0 => format!("{}{}", &main_text[..1], "*".repeat(main_text.len() - 1)),
            1 if sub > 0 => format!("{main}-{sub}"),
            // A lot that may have no parcel.
            1 => (seeded.below(399) + 1).to_string(),
            _ => main_text,
        };
        let name = match (parcel.starts_with(NEW), seeded.below(2)) {
            (true, 0) => OLD_NAME,
            (true, _) => NEW_NAME,
            _ => OTHER_NAME,
        };
        let day = format!(
            "2097-{:02}-{:02}",
            seeded.below(12) + 1,
            seeded.below(28) + 1
        );
        deals.push(deal(&format!("k-{index:04}"), name, &jibun, &day, *area));
    }
    Ok((land, deals))
}

const ADDED: &str = "INSERT INTO new_deals SELECT * FROM all_deals WHERE right(row_key, 2) = '99';";
const CORRECTED: &str =
    "UPDATE new_deals SET deal_amount_10k_krw = 77, land_area_m2 = land_area_m2 + 3.1 \
     WHERE right(row_key, 2) = '11';";
const CANCELLED: &str = "UPDATE new_deals SET cancelled = true, cancel_date = DATE '2098-01-05' \
     WHERE right(row_key, 2) = '22';";
const WITHDRAWN: &str = "DELETE FROM new_deals WHERE right(row_key, 2) = '33';";
/// The register moves the parcels a masked deal may be on.
const REGISTER: &str = "UPDATE new_land SET area_m2 = area_m2 + 40 WHERE hash(pnu) % 7 = 0;";
/// Parcels are renumbered: their documents, and those of the parcels sold with them, show the new number.
const RENUMBERED: &str =
    "UPDATE gold_place_id_registry SET current_code = left(current_code, 11) || '7' || right(current_code, 7) \
      WHERE hash(place_id) % 11 = 0; \
     INSERT INTO gold_place_number SELECT r.current_code, n.place_id, n.place_unit, 1 \
      FROM gold_place_number n JOIN old_registry o ON o.place_id = n.place_id AND o.current_code = n.pnu \
      JOIN gold_place_id_registry r ON r.place_id = n.place_id AND r.current_code <> n.pnu;";

/// Of hundreds of deals ([`hundreds_of_deals`]), some on lots that had another number: whichever of `changes` comes, the
/// build of what it names and a build of everything give the same documents. How many documents each built, and how many
/// parcels there are.
fn built_alike(changes: &[&str]) -> anyhow::Result<(Vec<usize>, usize)> {
    let mut seeded = Seeded(7);
    let (land, deals) = hundreds_of_deals(&mut seeded)?;
    let parcels: Vec<String> = land.iter().map(|(parcel, ..)| parcel.clone()).collect();
    let mut lots: BTreeSet<String> = parcels.iter().cloned().collect();
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &[])?;
    // Every fourth parcel had another number before: another lot's, or its own under the retired code.
    for (index, parcel) in parcels.iter().step_by(4).enumerate() {
        let former = if index % 2 == 0 || !parcel.starts_with(NEW) {
            pnu(&parcel[..10], seeded.below(399) + 1, 0)
        } else {
            format!("{OLD}{}", &parcel[10..])
        };
        if lots.insert(former.clone()) {
            had(&connection, parcel, &former)?;
        }
    }
    connection.execute_batch(
        "CREATE TABLE old_deals AS SELECT * FROM deals_raw WHERE right(row_key, 2) <> '99'; \
         CREATE TABLE old_land AS SELECT * FROM land;",
    )?;
    shared(&connection)?;
    connection.execute_batch(
        "CREATE TABLE old_registry AS SELECT * FROM gold_place_id_registry; \
         CREATE TABLE old_number AS SELECT * FROM gold_place_number;",
    )?;
    let base = tempfile::tempdir()?;
    spool_side(&connection, ("old_deals", "old_land"), "", base.path())?;
    let named = |change: &str| -> anyhow::Result<usize> {
        let dir = tempfile::tempdir()?;
        spool_side(
            &connection,
            ("old_deals", "old_land"),
            BASE_SUFFIX,
            dir.path(),
        )?;
        connection
            .execute_batch(&format!(
                "CREATE OR REPLACE TABLE new_deals AS SELECT * FROM old_deals; \
                 CREATE OR REPLACE TABLE new_land AS SELECT * FROM old_land; {change}"
            ))
            .with_context(|| change.to_owned())?;
        spool_side(&connection, ("new_deals", "new_land"), "", dir.path())?;
        connection.execute_batch(
            "CREATE OR REPLACE TABLE gold_place_id_registry AS SELECT * FROM old_registry; \
             CREATE OR REPLACE TABLE gold_place_number AS SELECT * FROM old_number;",
        )?;
        Ok(built_from_the_change(&connection, dir.path(), base.path())?.len())
    };
    connection.execute_batch("CREATE TABLE all_deals AS SELECT * FROM deals_raw;")?;
    let built = changes
        .iter()
        .map(|change| named(change))
        .collect::<Result<_, _>>()?;
    Ok((built, parcels.len()))
}

// One build of everything takes seconds, so the changes are three tests side by side.
#[test]
fn a_build_of_changed_deals_is_a_build_of_everything() -> anyhow::Result<()> {
    let (built, parcels) = built_alike(&[ADDED, CORRECTED, CANCELLED, WITHDRAWN])?;
    assert!(
        built.iter().all(|count| *count < parcels),
        "{built:?} of {parcels}"
    );
    Ok(())
}

#[test]
fn a_build_of_changed_lots_is_a_build_of_everything() -> anyhow::Result<()> {
    built_alike(&[REGISTER, RENUMBERED]).map(drop)
}

#[test]
fn a_build_of_every_change_at_once_is_a_build_of_everything() -> anyhow::Result<()> {
    built_alike(&[&[ADDED, CORRECTED, CANCELLED, WITHDRAWN, REGISTER, RENUMBERED].concat()])
        .map(drop)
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
