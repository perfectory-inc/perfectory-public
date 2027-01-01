//! The placement rules on the Spark job's own cases (`scripts/lakehouse/tests/test_real_transaction_gold.py`,
//! `DocumentSparkTest`), as far as they place a deal: synthetic codes and PNUs (prefix 99999). The
//! national verdict against the served Gold is the slice's evidence; these hold the rules a verdict
//! on one day's data may not exercise.

use duckdb::Connection;
use serde_json::{json, Value};

use super::*;

pub const OLD: &str = "9999910100";
pub const NEW: &str = "9999920100";
pub const OTHER: &str = "9999910200";
pub const OLD_NAME: &str = "합성도 합성시 가동";
pub const NEW_NAME: &str = "합성도 합성시 신구 가동";
pub const OTHER_NAME: &str = "합성도 합성시 나동";
pub const INDUSTRIAL: &str = "real_transaction_industrial_trade";

pub fn pnu(code: &str, main: u32, sub: u32) -> String {
    format!("{code}1{main:04}{sub:04}")
}

/// `place_inference` as the contract holds it; `scored` gives 공장창고 a model of two
/// comparisons, area exact (m 0.8, u 0.01) or else, and a sale 0..120 days after the deal (m 0.5,
/// u 0.01) or else, whose p >= 0.9 measured 0.995 (Wilson low 0.992, over the 0.99 bar: linked) and
/// 0.05..0.9 measured 0.4; otherwise no dataset is scored.
pub fn inference(scored: bool) -> Value {
    let (models, accuracy) = if scored {
        (
            json!({INDUSTRIAL: {"comparisons": [
                {"output_column_name": "area", "comparison_levels": [
                    {"sql_condition": "area_l IS NULL OR area_r IS NULL", "is_null_level": true},
                    {"sql_condition": "abs(area_l - area_r) < 0.05", "m_probability": 0.8, "u_probability": 0.01},
                    {"sql_condition": "ELSE", "m_probability": 0.2, "u_probability": 0.99}]},
                {"output_column_name": "owner", "comparison_levels": [
                    {"sql_condition": "deal_date_l > owner_file_end_r", "is_null_level": true},
                    {"sql_condition": "len(list_filter(coalesce(sold_on_r, []), lambda x: date_diff('day', deal_date_l, x) BETWEEN 0 AND 120)) > 0",
                     "m_probability": 0.5, "u_probability": 0.01},
                    {"sql_condition": "ELSE", "m_probability": 0.5, "u_probability": 0.99}]}]}}),
            json!({INDUSTRIAL: [
                {"p_min": 0.9, "p_max": 1.0, "precision": 0.995, "precision_wilson_low": 0.992},
                {"p_min": 0.05, "p_max": 0.9, "precision": 0.4, "precision_wilson_low": 0.35}]}),
        )
    } else {
        (json!({}), json!({}))
    };
    json!({"prior_in_block": 0.95, "min_pair_weight": -6.0, "precision_bar": 0.99, "candidate_floor": 0.05,
           "max_candidates": 5, "ownership_causes": ["소유권이전"],
           "bundle": {"min_parcels": 2, "max_parcels": 3, "max_sold_same_day": 6, "days_before_sale": 365},
           "models": models, "accuracy": accuracy})
}

/// One 공장창고 deal of 5억, 500 m² of building, as `DocumentSparkTest.deal` builds it by default.
pub fn deal(key: &str, address: &str, jibun: &str, day: &str, land: f64) -> String {
    Deal::new(key, address, jibun, day).land(land).row()
}

/// One deal row in the job's `DEAL_COLUMNS` order (`DocumentSparkTest.deal`): a cancelled deal is
/// cancelled on 2098-04-01.
#[derive(Clone)]
pub struct Deal {
    pub key: String,
    pub address: String,
    pub jibun: String,
    pub day: String,
    pub dataset: String,
    pub amount: i64,
    pub land: f64,
    pub building: Option<f64>,
    pub name: Option<String>,
    pub cancelled: bool,
}

impl Deal {
    pub fn new(key: &str, address: &str, jibun: &str, day: &str) -> Self {
        Self {
            key: key.to_owned(),
            address: address.to_owned(),
            jibun: jibun.to_owned(),
            day: day.to_owned(),
            dataset: INDUSTRIAL.to_owned(),
            amount: 50000,
            land: 1000.0,
            building: Some(500.0),
            name: None,
            cancelled: false,
        }
    }

    pub fn land(mut self, land: f64) -> Self {
        self.land = land;
        self
    }

    pub fn row(&self) -> String {
        let jibun = self.jibun.as_str();
        let bonbun = if jibun.bytes().all(|b| b.is_ascii_digit()) {
            jibun
        } else {
            ""
        };
        let bubun = if bonbun.is_empty() { "" } else { "0" };
        let building = self
            .building
            .map_or_else(|| "NULL".to_owned(), |b| format!("{b:?}"));
        let name = self
            .name
            .as_ref()
            .map_or_else(|| "NULL".to_owned(), |n| format!("'{n}'"));
        let cancel_date = if self.cancelled {
            "DATE '2098-04-01'"
        } else {
            "NULL"
        };
        format!(
            "('{dataset}', '{ym}', '{key}', DATE '{day}', {amount}, NULL, NULL, NULL, '{address}', '{jibun}', \
             '{bonbun}', '{bubun}', '일반', '공장', {name}, {building}, 'total_floor', {land:?}, 'plottage', NULL, \
             2001, '계획관리', NULL, NULL, '중개거래', {cancelled}, {cancel_date})",
            dataset = self.dataset,
            ym = self.day.get(..7).unwrap_or_default().replace('-', ""),
            key = self.key,
            day = self.day,
            amount = self.amount,
            address = self.address,
            land = self.land,
            cancelled = self.cancelled,
        )
    }
}

/// The tables `place` reads: `deals`, the code pairs, the snapshot, the standing `parcels` by the number each shows (its
/// place is `P-<number>`, born under it) and their `land`, `ownership` rows; no titles, no 토지이동이력, no 부속지번 and no
/// housing projects.
pub fn inputs(
    deals: &[String],
    pairs: &[(&str, &str)],
    parcels: &[String],
    land: &[(String, &str, f64)],
    ownership: &[(String, &str, &str)],
) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let pairs: Vec<String> = pairs
        .iter()
        .map(|(old, new)| {
            format!("('pair', '{old}', '{new}', 'eupmyeondong', '2098-01-01', 'synthetic')")
        })
        .collect();
    let values = |rows: Vec<String>, empty: &str| {
        if rows.is_empty() {
            format!("SELECT * FROM ({empty}) WHERE false")
        } else {
            format!("VALUES {}", rows.join(", "))
        }
    };
    connection.execute_batch(&format!(
        "CREATE TABLE deals_raw (dataset_slug VARCHAR, deal_ym VARCHAR, row_key VARCHAR, deal_date DATE, \
           deal_amount_10k_krw BIGINT, deposit_10k_krw BIGINT, monthly_rent_10k_krw BIGINT, rent_kind VARCHAR, \
           address_raw VARCHAR, jibun_raw VARCHAR, bonbun VARCHAR, bubun VARCHAR, building_type VARCHAR, \
           building_use VARCHAR, building_name VARCHAR, building_area_m2 DOUBLE, building_area_kind VARCHAR, \
           land_area_m2 DOUBLE, land_area_kind VARCHAR, floor VARCHAR, build_year BIGINT, land_use VARCHAR, \
           jimok VARCHAR, share_dealing_type VARCHAR, dealing_gbn VARCHAR, cancelled BOOLEAN, cancel_date DATE); \
         INSERT INTO deals_raw VALUES {deals}; \
         CREATE TABLE code_changes (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, level VARCHAR, \
           effective_date VARCHAR, source VARCHAR); \
         INSERT INTO code_changes {pairs}; \
         CREATE TABLE code_names AS SELECT * FROM (VALUES ('{OLD}', '{OLD_NAME}', '존재'), \
           ('{NEW}', '{NEW_NAME}', '존재'), ('{OTHER}', '{OTHER_NAME}', '존재')) AS t(region_cd, full_name, status); \
         CREATE TABLE served AS SELECT 'P-' || pnu AS place_id, left(pnu, 10) AS place_unit, pnu \
           FROM (VALUES {parcels}) AS t(pnu); \
         CREATE TABLE place_numbers AS SELECT pnu, place_id, pnu AS shown_pnu FROM served; \
         CREATE TABLE land AS SELECT * FROM (VALUES {land}) \
           AS t(pnu, land_category, area_m2, zone_name_1, data_reference_date); \
         CREATE TABLE land_history (pnu VARCHAR, land_category VARCHAR, area_m2 DOUBLE, moved_at VARCHAR, \
           erased_at VARCHAR); \
         CREATE TABLE titles (pnu VARCHAR, approval_year INTEGER, floor_area_m2 DOUBLE); \
         CREATE TABLE sub_parcels (mgmt_key VARCHAR, pnu VARCHAR, sub_pnu VARCHAR); \
         CREATE TABLE permits (mgm_hsrgst_pk VARCHAR, pnu VARCHAR, cmplx_nm VARCHAR); \
         CREATE TABLE ownership (pnu VARCHAR, ownership_changed_on VARCHAR, ownership_change_reason VARCHAR, \
           data_reference_date VARCHAR); \
         INSERT INTO ownership {ownership};",
        deals = deals.join(", "),
        pairs = values(pairs, "SELECT * FROM code_changes"),
        parcels = parcels.iter().map(|p| format!("('{p}')")).collect::<Vec<_>>().join(", "),
        land = land
            .iter()
            .map(|(p, category, area)| {
                format!("('{p}', '{category}', {area}::DOUBLE, '계획관리지역', '2098-01-01')")
            })
            .collect::<Vec<_>>()
            .join(", "),
        ownership = values(
            ownership
                .iter()
                .map(|(p, on, why)| format!("('{p}', '{on}', '{why}', '2099-12-31')"))
                .collect(),
            "SELECT * FROM ownership"
        ),
    ))?;
    crate::legal_dong_code_change_stage::fixture_code_current(
        &connection,
        "code_changes",
        "code_current_read",
    )?;
    Ok(connection)
}

/// Has the parcel that shows the number `shown` born under another, `former`.
pub fn had(connection: &Connection, shown: &str, former: &str) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "INSERT INTO place_numbers VALUES ('{former}', 'P-{shown}', '{shown}'); \
         UPDATE served SET place_unit = left('{former}', 10) WHERE pnu = '{shown}';"
    ))?;
    Ok(())
}

/// A bundle's parcels as `place_lots` lists them.
fn sold_together(parcels: &[&str]) -> String {
    json!(parcels).to_string()
}

/// `(row_key, the number its parcel shows, place_identity_grade)` of one placed row.
type Placed = (String, Option<String>, Option<String>);

/// Every placed row, sorted.
fn placed(connection: &Connection) -> anyhow::Result<Vec<Placed>> {
    Ok(connection
        .prepare("SELECT row_key, substr(place_id, 3), place_identity_grade FROM placed ORDER BY 1, 2 NULLS LAST")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?)
}

#[test]
fn an_unmasked_lot_stays_on_its_current_parcel_and_a_masked_one_without_a_model_is_unplaced(
) -> anyhow::Result<()> {
    let (factory, house) = (pnu(OTHER, 5, 0), pnu(OTHER, 7, 0));
    let deals = [
        deal("m-1", OTHER_NAME, "3**", "2098-04-02", 1000.0),
        deal("o-1", OTHER_NAME, "5", "2098-02-01", 800.0),
    ];
    let land = [
        (factory.clone(), "공장용지", 800.0),
        (house.clone(), "대", 300.0),
    ];
    let connection = inputs(&deals, &[], &[factory.clone(), house], &land, &[])?;
    place(&connection, &inference(false))?;
    let rows = placed(&connection)?;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!((rows[0].0.as_str(), rows[0].1.as_deref()), ("m-1", None));
    assert_eq!(
        (rows[1].0.as_str(), rows[1].1.as_deref()),
        ("o-1", Some(factory.as_str()))
    );
    Ok(())
}

/// A development zone's block is no lot of the 법정동, though the provider's 본번 column holds its number.
#[test]
fn a_block_s_number_is_no_lot() -> anyhow::Result<()> {
    let factory = pnu(OTHER, 5, 0);
    let block = deal("b-1", OTHER_NAME, "BL-5", "2098-02-01", 800.0);
    let numbered = block.replace("'BL-5', '', ''", "'BL-5', '5', '0'");
    assert_ne!(numbered, block);
    let land = [(factory.clone(), "공장용지", 800.0)];
    let connection = inputs(&[numbered], &[], &[factory], &land, &[])?;
    place(&connection, &inference(false))?;
    assert_eq!(
        placed(&connection)?,
        [("b-1".to_owned(), None, Some("unresolved".to_owned()))]
    );
    Ok(())
}

/// A number the parcel had places the deal, and nothing else does.
#[test]
fn a_deal_at_a_number_its_parcel_once_had_is_on_the_parcel() -> anyhow::Result<()> {
    let (moved, stayed) = (pnu(NEW, 12, 0), pnu(OTHER, 7, 0));
    let deals = [
        deal("a-1", OLD_NAME, "12", "2098-03-10", 1000.0),
        deal("a-2", OTHER_NAME, "40", "2098-03-10", 1000.0),
        // A number no parcel standing today had.
        deal("a-3", OTHER_NAME, "41", "2098-03-10", 1000.0),
        // A lot of the retired code whose parcel is not known to have had it: what became of the code does not say.
        deal("a-4", OLD_NAME, "13", "2098-03-10", 1000.0),
    ];
    let land = [(moved.clone(), "공장용지", 1000.0)];
    let parcels = [moved.clone(), stayed.clone(), pnu(NEW, 13, 0)];
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &[])?;
    had(&connection, &moved, &pnu(OLD, 12, 0))?;
    had(&connection, &stayed, &pnu(OTHER, 40, 0))?;
    place(&connection, &inference(false))?;
    let exact = Some("code_exact".to_owned());
    assert_eq!(
        placed(&connection)?,
        [
            ("a-1".to_owned(), Some(moved), exact.clone()),
            ("a-2".to_owned(), Some(stayed), exact),
            ("a-3".to_owned(), None, Some("unresolved".to_owned())),
            ("a-4".to_owned(), None, Some("unresolved".to_owned())),
        ]
    );
    Ok(())
}

/// `(row_key, the number its parcel shows, place_tier, place_accuracy, place_lots)` of every scored row, sorted.
type Scored = (String, String, String, f64, Option<String>);

fn scored(connection: &Connection) -> anyhow::Result<Vec<Scored>> {
    Ok(connection
        .prepare(
            "SELECT row_key, substr(place_id, 3), place_tier, place_accuracy, CAST(to_json(place_lots) AS VARCHAR) \
             FROM placed WHERE place_tier IS NOT NULL ORDER BY 1, 2",
        )?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
        })?
        .collect::<Result<_, _>>()?)
}

#[test]
fn a_masked_lot_is_linked_to_the_parcel_its_weights_single_out() -> anyhow::Result<()> {
    // 300 matches the area and was sold 29 days after the deal (w = log2 80 + log2 50);
    // 300-1 and 301 match neither. p of 300 is about 0.9999, in the band that measured 0.995: linked.
    let (pick, neighbour, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 300, 1), pnu(OTHER, 301, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (pick.clone(), "공장용지", 800.0),
        (neighbour.clone(), "공장용지", 500.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [(pick.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(
        &deals,
        &[],
        &[pick.clone(), neighbour, other],
        &land,
        &ownership,
    )?;
    place(&connection, &inference(true))?;
    let grade = Some(SCORED_GRADE.to_owned());
    assert_eq!(
        placed(&connection)?,
        [("m-1".to_owned(), Some(pick.clone()), grade)]
    );
    assert_eq!(
        scored(&connection)?,
        [("m-1".to_owned(), pick, LINKED.to_owned(), 0.995, None)]
    );
    Ok(())
}

#[test]
fn a_band_its_truths_left_unmeasured_links_nothing_and_says_so() -> anyhow::Result<()> {
    // The training's rule: the 0.9..1 band's two truths disagree, so it
    // carries no accuracy. 300 (p about 0.9999) is the one candidate, an estimate whose accuracy is unmeasured.
    let (pick, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 301, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (pick.clone(), "공장용지", 800.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [(pick.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(&deals, &[], &[pick.clone(), other], &land, &ownership)?;
    let mut inference = inference(true);
    inference["accuracy"][INDUSTRIAL][0]["precision"] = Value::Null;
    inference["accuracy"][INDUSTRIAL][0]["precision_wilson_low"] = Value::Null;
    place(&connection, &inference)?;
    let rows: Vec<(String, String, Option<f64>, String, bool)> = connection
        .prepare(
            "SELECT substr(place_id, 3), place_tier, place_accuracy, place_accuracy_state, \
             place_probability > 0.99 AND place_candidate_count = 1 FROM placed \
             WHERE place_tier IS NOT NULL ORDER BY 1",
        )?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        rows,
        [(pick, SOLE.to_owned(), None, UNMEASURED.to_owned(), true)]
    );
    Ok(())
}

#[test]
fn a_parcel_whose_history_rows_overlap_is_one_candidate_on_the_deal_day() -> anyhow::Result<()> {
    // The 토지이동이력 leaves an older row open (no erased_at) after a newer one. The
    // newer row's moved_at ends the older, so 300 is one candidate on the deal day, not two that
    // split its probability in half and leave the deal a candidate.
    let (pick, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 301, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (pick.clone(), "공장용지", 800.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [(pick.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(&deals, &[], &[pick.clone(), other], &land, &ownership)?;
    connection.execute_batch(&format!(
        "INSERT INTO land_history VALUES ('{pick}', '공장용지', 800.0, '2090-01-01', NULL), \
           ('{pick}', '공장용지', 800.0, '2095-01-01', NULL);"
    ))?;
    place(&connection, &inference(true))?;
    assert_eq!(
        scored(&connection)?,
        [("m-1".to_owned(), pick, LINKED.to_owned(), 0.995, None)]
    );
    Ok(())
}

#[test]
fn parcels_sold_together_are_one_bundle_and_no_deal_spreads_over_its_main_lot() -> anyhow::Result<()>
{
    // 300 (500 m²) and 300-1 (300 m²) were sold on one day; their 800 m² is the deal's. The bundle is
    // linked (both parcels, their list on each row); 301, of the same 본번 range, carries nothing.
    let (first, second, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 300, 1), pnu(OTHER, 301, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (first.clone(), "공장용지", 500.0),
        (second.clone(), "공장용지", 300.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [
        (first.clone(), "2098-05-01", "소유권이전"),
        (second.clone(), "2098-05-01", "소유권이전"),
    ];
    let connection = inputs(
        &deals,
        &[],
        &[first.clone(), second.clone(), other],
        &land,
        &ownership,
    )?;
    place(&connection, &inference(true))?;
    let lots = Some(sold_together(&[&first, &second]));
    assert_eq!(
        scored(&connection)?,
        [
            (
                "m-1".to_owned(),
                first,
                LINKED.to_owned(),
                0.995,
                lots.clone()
            ),
            ("m-1".to_owned(), second, LINKED.to_owned(), 0.995, lots),
        ]
    );
    Ok(())
}

#[test]
fn a_register_s_site_is_one_bundle_and_a_day_s_bundle_that_is_it_is_not_counted_twice(
) -> anyhow::Result<()> {
    // 300 is a register's main parcel and 300-1 its 부속지번; sold together on one day,
    // they are a site and a day's bundle at once. One candidate, linked; two would split p in half.
    let (first, second, other) = (pnu(OTHER, 300, 0), pnu(OTHER, 300, 1), pnu(OTHER, 301, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (first.clone(), "공장용지", 500.0),
        (second.clone(), "공장용지", 300.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [
        (first.clone(), "2098-05-01", "소유권이전"),
        (second.clone(), "2098-05-01", "소유권이전"),
    ];
    let connection = inputs(
        &deals,
        &[],
        &[first.clone(), second.clone(), other],
        &land,
        &ownership,
    )?;
    connection.execute_batch(&format!(
        "INSERT INTO sub_parcels VALUES ('synthetic-register', '{first}', '{second}');"
    ))?;
    place(&connection, &inference(true))?;
    let candidates: i64 = connection.query_row(
        "SELECT count(*) FROM score_candidates WHERE len(lots) = 2",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(candidates, 1);
    let lots = Some(sold_together(&[&first, &second]));
    assert_eq!(
        scored(&connection)?,
        [
            (
                "m-1".to_owned(),
                first,
                LINKED.to_owned(),
                0.995,
                lots.clone()
            ),
            ("m-1".to_owned(), second, LINKED.to_owned(), 0.995, lots),
        ]
    );
    Ok(())
}

#[test]
fn a_deal_no_candidate_links_lists_its_candidates_with_their_accuracy() -> anyhow::Result<()> {
    // Two parcels match the area and neither was sold: each p is about 0.5, a band whose Wilson low
    // is under the bar, so both are listed as candidates with that band's 0.4.
    let (first, second) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (first.clone(), "공장용지", 800.0),
        (second.clone(), "공장용지", 800.0),
    ];
    let ownership = [(pnu(OTHER, 999, 0), "2098-06-01", "소유권이전")];
    let connection = inputs(
        &deals,
        &[],
        &[first.clone(), second.clone()],
        &land,
        &ownership,
    )?;
    place(&connection, &inference(true))?;
    assert_eq!(
        scored(&connection)?,
        [
            ("m-1".to_owned(), first, CANDIDATE.to_owned(), 0.4, None),
            ("m-1".to_owned(), second, CANDIDATE.to_owned(), 0.4, None),
        ]
    );
    Ok(())
}

#[test]
fn a_candidate_the_records_contradict_is_not_listed() -> anyhow::Result<()> {
    // One parcel has the deal's area and kept its owner; the other was sold in time and is 1% off
    // the area. The deal is on neither.
    let (sized, sold) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (sized.clone(), "공장용지", 800.0),
        (sold.clone(), "공장용지", 792.0),
    ];
    let parcels = [sized.clone(), sold.clone()];
    let of = |owner_changed: &str, known_until: &str| -> anyhow::Result<Vec<Scored>> {
        let ownership = [
            (sold.clone(), "2098-05-01", "소유권이전"),
            (sized.clone(), owner_changed, "주소변경"),
        ];
        let connection = inputs(&deals, &[], &parcels, &land, &ownership)?;
        connection.execute_batch(&format!(
            "UPDATE ownership SET data_reference_date = '{known_until}';"
        ))?;
        place(&connection, &inference(true))?;
        scored(&connection)
    };
    assert!(of("2090-01-01", "2099-12-31")?.is_empty());
    let listed = [("m-1".to_owned(), sized.clone(), SOLE.to_owned(), 0.4, None)];
    // The register is of a day the sale may not have reached yet.
    assert_eq!(of("2090-01-01", "2098-12-31")?, listed);
    // A later change of the owner's row stands over the sale's.
    assert_eq!(of("2099-10-01", "2099-12-31")?, listed);
    Ok(())
}

#[test]
fn a_main_building_whose_floor_area_is_the_deal_s_links_the_parcel_it_stands_on(
) -> anyhow::Result<()> {
    // Two parcels match the area and neither was sold (each about 0.5 alone);
    // the deal's 500 m² building is the main title on one of them, which the floor comparison links.
    let (first, second) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (first.clone(), "공장용지", 800.0),
        (second.clone(), "공장용지", 800.0),
    ];
    let ownership = [(pnu(OTHER, 999, 0), "2098-06-01", "소유권이전")];
    let connection = inputs(&deals, &[], &[first.clone(), second], &land, &ownership)?;
    connection.execute_batch(&format!(
        "INSERT INTO titles VALUES ('{first}', 2001, 500.0);"
    ))?;
    place(
        &connection,
        &comparing_floors("abs(floor_sum_r - floor_area_l) < 0.05 OR len(list_filter(coalesce(floors_r, []), lambda f: abs(f - floor_area_l) < 0.05)) > 0")?,
    )?;
    assert_eq!(
        scored(&connection)?,
        [("m-1".to_owned(), first, LINKED.to_owned(), 0.995, None)]
    );
    Ok(())
}

/// The scored model with the deal's floor area compared too, alike where `alike` holds.
fn comparing_floors(alike: &str) -> anyhow::Result<Value> {
    let mut inference = inference(true);
    inference["models"][INDUSTRIAL]["comparisons"]
        .as_array_mut()
        .context("the model's comparisons")?
        .push(json!({"output_column_name": "floor", "comparison_levels": [
            {"sql_condition": "floor_area_l IS NULL", "is_null_level": true},
            {"sql_condition": alike, "m_probability": 0.9, "u_probability": 0.001},
            {"sql_condition": "ELSE", "m_probability": 0.1, "u_probability": 0.999}]}));
    Ok(inference)
}

#[test]
fn an_area_at_a_level_s_edge_is_judged_alike_in_any_order_of_the_rows() -> anyhow::Result<()> {
    // The three buildings on 300 are 209.10 m², 2% over the deal's 205 to the digit: within it. The sites of 500 and 600
    // are 300.05 m², 0.05 from the deals' 300: another land's. As doubles each of these sums ends on either side.
    let floors = [70.01, 90.13, 48.96];
    let sites = [(500, [70.01, 90.13, 139.91]), (600, [139.91, 90.13, 70.01])];
    let (first, second) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let mut built = Deal::new("m-1", OTHER_NAME, "3**", "2098-04-02").land(800.0);
    built.building = Some(205.0);
    let deals = [
        built.row(),
        deal("m-2", OTHER_NAME, "5**", "2098-04-02", 300.0),
        deal("m-3", OTHER_NAME, "6**", "2098-04-02", 300.0),
    ];
    let answers = |turned: bool| -> anyhow::Result<Vec<Scored>> {
        let mut land = vec![
            (first.clone(), "공장용지", 800.0),
            (second.clone(), "공장용지", 800.0),
        ];
        let mut titles = floors
            .map(|area| format!("('{first}', 2001, {area})"))
            .to_vec();
        let mut members = Vec::new();
        for (main, areas) in sites {
            for (sub, area) in (0..).zip(areas) {
                land.push((pnu(OTHER, main, sub), "공장용지", area));
                members.push(format!(
                    "('{main}', '{}', '{}')",
                    pnu(OTHER, main, 0),
                    pnu(OTHER, main, sub)
                ));
            }
        }
        if turned {
            land.reverse();
            titles.reverse();
            members.reverse();
        }
        let parcels: Vec<String> = land.iter().map(|(pnu, ..)| pnu.clone()).collect();
        let connection = inputs(&deals, &[], &parcels, &land, &[])?;
        connection.execute_batch(&format!(
            "INSERT INTO titles VALUES {}; INSERT INTO sub_parcels VALUES {};",
            titles.join(", "),
            members.join(", ")
        ))?;
        place(
            &connection,
            &comparing_floors("abs(floor_sum_r - floor_area_l) <= 0.02 * floor_area_l")?,
        )?;
        scored(&connection)
    };
    let linked = [(
        "m-1".to_owned(),
        first.clone(),
        LINKED.to_owned(),
        0.995,
        None,
    )];
    assert_eq!(answers(false)?, linked);
    assert_eq!(answers(true)?, linked);
    Ok(())
}

#[test]
fn deals_scored_a_few_at_a_time_are_placed_as_all_at_once_are() -> anyhow::Result<()> {
    // Two lots of one area leave a deal of it two candidates; each of the others links its one lot.
    let areas = [500.0, 500.0, 600.0, 700.0, 800.0, 900.0];
    let parcels: Vec<String> = (300..306).map(|main| pnu(OTHER, main, 0)).collect();
    let land: Vec<(String, &str, f64)> = parcels
        .iter()
        .zip(areas)
        .map(|(pnu, area)| (pnu.clone(), "공장용지", area))
        .collect();
    let deals: Vec<String> = areas
        .iter()
        .enumerate()
        .map(|(at, area)| deal(&format!("m-{at}"), OTHER_NAME, "3**", "2098-04-02", *area))
        .collect();
    let connection = inputs(&deals, &[], &parcels, &land, &[])?;
    let scoring = candidates_from(
        &connection,
        &inference(true),
        "code_names",
        "code_current_read",
    )?;
    let rows = |most_pairs: u64| -> anyhow::Result<Vec<String>> {
        connection.execute_batch(INFERRED_SQL)?;
        score(&connection, &scoring, most_pairs)?;
        Ok(connection
            .prepare("SELECT CAST(i AS VARCHAR) FROM inferred i ORDER BY 1")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    };
    let whole = rows(u64::MAX)?;
    assert_eq!(whole.len(), 8, "{whole:?}");
    assert_eq!(rows(1)?, whole);
    Ok(())
}

#[test]
fn the_training_s_narrower_read_holds_every_masked_deal() -> anyhow::Result<()> {
    let lots = [
        "3**", "산3**", " 30* ", "산 3*", "300", "산300", "300-1", "",
    ];
    let deals: Vec<String> = lots
        .iter()
        .enumerate()
        .map(|(at, lot)| deal(&format!("m-{at}"), OTHER_NAME, lot, "2098-04-02", 800.0))
        .collect();
    let parcel = pnu(OTHER, 300, 0);
    let land = [(parcel.clone(), "공장용지", 800.0)];
    let masked = |rows: &str| -> anyhow::Result<Vec<String>> {
        let connection = inputs(&deals, &[], std::slice::from_ref(&parcel), &land, &[])?;
        connection.execute_batch(&format!("DELETE FROM deals_raw WHERE NOT ({rows});"))?;
        candidates_from(
            &connection,
            &inference(true),
            "code_names",
            "code_current_read",
        )?;
        Ok(connection
            .prepare("SELECT row_id FROM masked_all ORDER BY 1")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    };
    let every = masked("TRUE")?;
    assert_eq!(every.len(), 4);
    assert_eq!(masked(super::MASKED_LOT_ROWS)?, every);
    Ok(())
}

#[test]
fn the_training_s_pairs_are_the_pairs_the_scoring_compares() -> anyhow::Result<()> {
    // The export a model is trained on is the scoring's own pairs, one row per
    // (deal, candidate) with both sides' columns, so training and scoring never disagree on them.
    let (first, second) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (first.clone(), "공장용지", 800.0),
        (second.clone(), "공장용지", 500.0),
    ];
    let connection = inputs(&deals, &[], &[first.clone(), second.clone()], &land, &[])?;
    candidates_from(
        &connection,
        &inference(true),
        "code_names",
        "code_current_read",
    )?;
    connection.execute_batch("CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all;")?;
    let pairs: Vec<(String, String, f64, f64)> = connection
        .prepare(&format!(
            "SELECT dataset_slug, substr(lots[1], 3), area_l, area_r FROM ({}) ORDER BY 2",
            pairs_sql()
        ))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        pairs,
        [
            (INDUSTRIAL.to_owned(), first, 800.0, 800.0),
            (INDUSTRIAL.to_owned(), second, 800.0, 500.0)
        ]
    );
    Ok(())
}

#[test]
fn registers_of_two_codes_are_read_on_one_parcel() -> anyhow::Result<()> {
    // 가동 (OLD) became 신구 가동 (NEW). The land register is of the new code, the ownership register still of the old
    // one, and the 토지이동이력 says each day under both: the masked deal finds one candidate a parcel, with its sale.
    let (pick, neighbour, other) = (pnu(NEW, 300, 0), pnu(NEW, 300, 1), pnu(NEW, 301, 0));
    let before = |shown: &str| format!("{OLD}{}", &shown[10..]);
    let deals = [deal("m-1", OLD_NAME, "3**", "2098-04-02", 800.0)];
    let land = [
        (pick.clone(), "공장용지", 800.0),
        (neighbour.clone(), "공장용지", 500.0),
        (other.clone(), "공장용지", 900.0),
    ];
    let ownership = [(before(&pick), "2098-05-01", "소유권이전")];
    let parcels = [pick.clone(), neighbour, other];
    let connection = inputs(&deals, &[(OLD, NEW)], &parcels, &land, &ownership)?;
    for number in [&pick, &before(&pick)] {
        connection.execute_batch(&format!(
            "INSERT INTO land_history VALUES ('{number}', '공장용지', 800.0, '2090-01-01', NULL);"
        ))?;
    }
    for parcel in &parcels {
        had(&connection, parcel, &before(parcel))?;
    }
    place(&connection, &inference(true))?;
    assert_eq!(
        scored(&connection)?,
        [("m-1".to_owned(), pick, LINKED.to_owned(), 0.995, None)]
    );
    Ok(())
}

/// A parcel merged into another since was there on the deal's day: the one still standing is not the only parcel the
/// deal can be on.
#[test]
fn a_parcel_gone_since_is_a_candidate_and_no_place() -> anyhow::Result<()> {
    let (standing, gone) = (pnu(OTHER, 300, 0), pnu(OTHER, 310, 0));
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [(standing.clone(), "공장용지", 800.0)];
    let of = |sold: &str| -> anyhow::Result<(Vec<Scored>, Vec<Placed>)> {
        let ownership = [(sold.to_owned(), "2098-05-01", "소유권이전")];
        let connection = inputs(
            &deals,
            &[],
            std::slice::from_ref(&standing),
            &land,
            &ownership,
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO land_history VALUES ('{gone}', '공장용지', 800.0, '2090-01-01', '2098-12-01');"
        ))?;
        place(&connection, &inference(true))?;
        Ok((scored(&connection)?, placed(&connection)?))
    };
    // Neither is told apart: the standing one is one of two.
    let (listed, _) = of(&pnu(OTHER, 999, 0))?;
    assert_eq!(
        listed,
        [(
            "m-1".to_owned(),
            standing.clone(),
            CANDIDATE.to_owned(),
            0.4,
            None
        )]
    );
    // The gone one was sold in time: the deal was on it, and is on no parcel today.
    let (listed, rows) = of(&gone)?;
    assert!(listed.is_empty(), "{listed:?}");
    assert_eq!(
        rows,
        [("m-1".to_owned(), None, Some("unresolved".to_owned()))]
    );
    Ok(())
}

/// Two entries of one day are one state, and the parcel stands on after them.
#[test]
fn a_parcel_whose_history_says_one_day_twice_is_a_candidate_after_it() -> anyhow::Result<()> {
    let pick = pnu(OTHER, 300, 0);
    let deals = [deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0)];
    let land = [(pick.clone(), "공장용지", 800.0)];
    let ownership = [(pick.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(&deals, &[], std::slice::from_ref(&pick), &land, &ownership)?;
    connection.execute_batch(&format!(
        "INSERT INTO land_history VALUES ('{pick}', '대', 800.0, '2095-01-01', '2095-01-01'), \
           ('{pick}', '공장용지', 800.0, '2095-01-01', NULL), ('{pick}', '공장용지', 800.0, '2095-01-01', NULL);"
    ))?;
    place(&connection, &inference(true))?;
    assert_eq!(
        scored(&connection)?,
        [("m-1".to_owned(), pick, LINKED.to_owned(), 0.995, None)]
    );
    Ok(())
}

/// The register leaves a former number's row open beside the next one's, each saying another area: a deal is on the
/// parcel by the number it was written under, and two numbers under one mask are one candidate, not two that split it.
#[test]
fn a_parcel_is_looked_for_at_each_number_it_had() -> anyhow::Result<()> {
    let [shown, former, near, untold] = [700, 300, 310, 900].map(|bon| pnu(OTHER, bon, 0));
    let deals = [
        deal("m-1", OTHER_NAME, "3**", "2098-04-02", 800.0),
        deal("m-2", OTHER_NAME, "7**", "2098-04-02", 500.0),
        // No row of its history is written under this number: the parcel's state of the day is what it had.
        deal("m-3", OTHER_NAME, "9**", "2098-04-02", 500.0),
    ];
    let land = [(shown.clone(), "공장용지", 500.0)];
    let ownership = [(shown.clone(), "2098-05-01", "소유권이전")];
    let connection = inputs(&deals, &[], std::slice::from_ref(&shown), &land, &ownership)?;
    connection.execute_batch(&format!(
        "INSERT INTO land_history VALUES ('{former}', '공장용지', 800.0, '2090-01-01', NULL), \
           ('{near}', '공장용지', 800.0, '2092-01-01', NULL), ('{shown}', '공장용지', 500.0, '2095-01-01', NULL);"
    ))?;
    for number in [&former, &near, &untold] {
        connection.execute_batch(&format!(
            "INSERT INTO place_numbers VALUES ('{number}', 'P-{shown}', '{shown}');"
        ))?;
    }
    place(&connection, &inference(true))?;
    assert_eq!(
        scored(&connection)?,
        ["m-1", "m-2", "m-3"].map(|key| (
            key.to_owned(),
            shown.clone(),
            LINKED.to_owned(),
            0.995,
            None
        ))
    );
    Ok(())
}

/// `(row_key, the number its parcel shows, place_complex_key, place_complex_via)` of one placed row.
type Linked = (String, Option<String>, Option<String>, Option<String>);

/// An apartment deal no parcel takes is linked to its 주택인허가 project by the first exact key that
/// names any, only when it names one: evidence, never a place.
#[test]
fn an_apartment_deal_no_parcel_takes_is_linked_to_the_one_project_an_exact_key_names(
) -> anyhow::Result<()> {
    let apartment = |key: &str, address: &str, jibun: &str, name: &str| {
        let mut deal = Deal::new(key, address, jibun, "2098-03-10");
        deal.dataset = "real_transaction_apartment_trade".to_owned();
        deal.name = Some(name.to_owned());
        deal.row()
    };
    let served = pnu(OLD, 1, 0);
    let deals = [
        // The lot is the project's 대표지번.
        apartment("k-1", OLD_NAME, "500", "아무 이름"),
        // The same lot and name under the other 법정동 of the 시군구 (a block lot).
        apartment("k-2", OTHER_NAME, "600", "합성 힐스 아파트"),
        // No lot: the 법정동 and the name.
        apartment("k-3", OLD_NAME, "", "합성파크"),
        // No lot, a name of one 법정동 of the 시군구, another than the deal's.
        apartment("k-4", OTHER_NAME, "", "합성타워"),
        // The 법정동 and name name two projects: none.
        apartment("k-5", OLD_NAME, "", "합성자이"),
        // A name of two 법정동s of the 시군구, neither the deal's: none.
        apartment("k-6", OTHER_NAME, "", "합성푸르지오"),
        // On a served parcel: placed, not asked.
        apartment("k-7", OLD_NAME, "1", "합성마을"),
        // Not an apartment: not asked.
        deal("k-8", OLD_NAME, "500", "2098-03-10", 1000.0),
    ];
    // `inputs` builds `land` from VALUES, so it takes one row.
    let land = [(served.clone(), "대", 1000.0)];
    let connection = inputs(&deals, &[], std::slice::from_ref(&served), &land, &[])?;
    connection.execute_batch(&format!(
        "INSERT INTO permits VALUES ('p-1', '{p1}', '합성마을(1단지)'), ('p-2', '{p2}', '합성힐스'), \
           ('p-3', '{p3}', '합성파크'), ('p-4', '{p4}', '합성타워'), ('p-5a', '{p5a}', '합성자이'), \
           ('p-5b', '{p5b}', '합성 자이'), ('p-6a', '{p6a}', '합성푸르지오'), ('p-6b', '{p6b}', '합성푸르지오'), \
           ('p-7', '{served}', '합성마을');",
        p1 = pnu(OLD, 500, 0),
        p2 = pnu(OLD, 600, 0),
        p3 = pnu(OLD, 700, 0),
        p4 = pnu(OLD, 800, 0),
        p5a = pnu(OLD, 900, 0),
        p5b = pnu(OLD, 901, 0),
        p6a = pnu(OLD, 950, 0),
        p6b = pnu(NEW, 950, 0),
    ))?;
    let counts = place(&connection, &inference(false))?;
    assert_eq!(counts.complex_linked, 4);
    let rows: Vec<Linked> = connection
        .prepare(
            "SELECT row_key, substr(place_id, 3), place_complex_key, place_complex_via FROM placed ORDER BY row_key",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?
        .collect::<Result<_, _>>()?;
    let linked = |key: &str, project: Option<&str>, via: Option<&str>, on: Option<&str>| {
        (
            key.to_owned(),
            on.map(str::to_owned),
            project.map(str::to_owned),
            via.map(str::to_owned),
        )
    };
    assert_eq!(
        rows,
        [
            linked("k-1", Some("p-1"), Some("lot"), None),
            linked("k-2", Some("p-2"), Some("district_lot_name"), None),
            linked("k-3", Some("p-3"), Some("dong_name"), None),
            linked("k-4", Some("p-4"), Some("district_name"), None),
            linked("k-5", None, None, None),
            linked("k-6", None, None, None),
            linked("k-7", None, None, Some(served.as_str())),
            linked("k-8", None, None, None),
        ]
    );
    Ok(())
}

/// Every register is read by columns its contract has: the other tests load what the readers leave, so
/// a column a table gave up would first be missed by a run.
#[test]
fn each_register_is_read_from_a_table_of_its_contract() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    let stand_in = |table: &str| {
        crate::duckdb_parquet_stage::create_contract_table(
            &connection,
            contract_of(table)?,
            &table.replace('.', "_"),
        )
    };
    for (input, table) in PNU_INPUTS {
        stand_in(input)?;
        pnu_rows_into(&connection, &Source::Local, input, table, "TRUE")
            .with_context(|| input.to_owned())?;
    }
    stand_in(permit_source())?;
    permit_rows_into(&connection, &Source::Local, "permits", "TRUE")?;
    stand_in(RT_SOURCE.as_str())?;
    deal_rows_into(&connection, &Source::Local, "deals_raw")?;
    Ok(())
}
