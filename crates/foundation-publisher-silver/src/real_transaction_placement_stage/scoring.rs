//! A masked lot scored by Fellegi-Sunter weights Splink trained, held in the 실거래 contract
//! (`place_inference`).
//!
//! The candidates are every parcel of the deal's 법정동·산·본번 range as it was on the contract day
//! (the 토지이동이력 row whose `[moved_at, erased_at)` holds the day, a closed parcel too; a parcel no
//! row names, by its land register row) and every bundle (parcels of one 법정동·산 sold by
//! 소유권이전 on one day, their areas summed), each with its main buildings' titles (사용승인 years,
//! floor areas and their sum; a bundle's or site's every member's). A parcel is told by its `lot`
//! (`registers.sql`): its place, whatever number a register wrote it under, and it is looked for at
//! each number it had. A pair's weight is the sum of its comparisons' log2(m/u), each comparison the
//! first of its levels whose SQL holds (Splink's own `CASE`); a deal's probabilities are normalised
//! over its candidates. The best candidate is linked when the band of its probability measured a
//! precision whose Wilson low end reaches `precision_bar`
//! (coordinator 2026-12-18: the band's measurement decides, not a probability per dataset);
//! otherwise the candidates at or over `candidate_floor` nothing on record contradicts are listed, and
//! one that is alone and likely is the deal's `sole` one. Every row carries the precision
//! its band measured, or that the band is unmeasured (its two truths disagree, the training's
//! `band_of`), which the API serves.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use anyhow::{ensure, Context as _};
use serde_json::Value;

use super::LOT_BIN;
use crate::kind_versions_stage::fill;

/// The grade of a scored row.
pub const SCORED_GRADE: &str = "inferred_score";
/// A linked deal's tier: its best candidate's band measured `precision_bar` at its Wilson low end.
pub const LINKED: &str = "linked";
/// The one candidate of a deal its band does not link: no other is listed, its area is the deal's and
/// it is as likely as not. An estimate, counted as the parcel's deal.
pub const SOLE: &str = "sole";
/// A listed candidate's tier otherwise: the deal may be on it, and is counted on none.
pub const CANDIDATE: &str = "candidate";
/// A scored row's `place_accuracy_state`: its band measured the `place_accuracy` it carries.
pub const MEASURED: &str = "measured";
/// A scored row's `place_accuracy_state`: its band is unmeasured, so it carries no accuracy and is
/// never linked.
pub const UNMEASURED: &str = "unmeasured";
/// The columns a level's SQL may read of the deal (`_l`) and of the candidate (`_r`): the names the
/// models were trained on (Splink appends the side).
const LEFT_COLUMNS: [&str; 6] = [
    "area",
    "zone",
    "jimok",
    "deal_date",
    "building_year",
    "floor_area",
];
const RIGHT_COLUMNS: [&str; 8] = [
    "area",
    "zone",
    "jimok",
    "sold_on",
    "owner_file_end",
    "years",
    "floors",
    "floor_sum",
];

/// What an area is added and compared as. A sum of doubles ends in another digit when the rows come in another
/// order, and at a level's edge (0.05 m², 2%) that digit decides whether the deal has a parcel.
const AREA: &str = "DECIMAL(38, 6)";
/// The m² a listed candidate's area may differ from the deal's by: the models' own exact match. The
/// training found nearly no true parcel between it and 5%, so a near area is another parcel's.
pub(super) const AREA_APART: &str = "0.05";
/// As [`AREA_APART`], of an area within 5%: only to count the deals the exact area leaves out.
pub(super) const AREA_NEAR: &str = "greatest(0.05, 0.05 * area_r)";
/// The days after a deal by which its sale is registered: the longest the models count as its sale
/// (over nine in ten come within 120).
const REGISTERED_WITHIN_DAYS: u32 = 400;

/// One level of a comparison: its SQL and its weight, log2(m/u) (0 for a null level).
#[derive(Debug, Clone, PartialEq)]
pub struct Level {
    /// Splink's `sql_condition`, `ELSE` for the last.
    pub condition: String,
    /// log2(m/u).
    pub weight: f64,
}

/// One dataset's model and the accuracy each probability band measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// Each comparison's levels, in Splink's order.
    pub comparisons: Vec<Vec<Level>>,
    /// The bands of probability, each holding `low <= p < high` (1.0 inclusive).
    pub bands: Vec<Band>,
}

/// One band of probability and what it measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Band {
    /// `p_min`.
    pub low: f64,
    /// `p_max`.
    pub high: f64,
    /// The measured precision, which the API serves; `None` for an unmeasured band.
    pub precision: Option<f64>,
    /// The low end of its 95% Wilson interval, which decides a link; `None` for an unmeasured band.
    pub wilson_low: Option<f64>,
}

/// `place_inference` as the scoring reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scoring {
    /// The prior that the deal's parcel is among its candidates.
    pub prior_in_block: f64,
    /// A pair under this weight is left out of its deal's normalising sum (it still counts in N), as
    /// the training's prediction left it out.
    pub min_pair_weight: f64,
    /// The Wilson low end a band's measured precision reaches for its best candidates to be linked.
    pub precision_bar: f64,
    /// The probability a listed candidate reaches.
    pub candidate_floor: f64,
    /// The candidates a deal lists at most.
    pub max_candidates: u32,
    /// The change reasons that are a sale.
    pub ownership_causes: Vec<String>,
    /// A bundle's parcels: at least, at most (2 or 3), and the sales of one day at most.
    pub bundle_parcels: (u32, u32),
    /// The parcels of one 법정동·산 sold on one day at most for the day to make bundles.
    pub bundle_day_sales: u32,
    /// The days before its sale a bundle stands for a deal.
    pub bundle_days_before_sale: u32,
    /// Each scored dataset's model.
    pub models: BTreeMap<String, Model>,
}

fn number(value: &Value, what: &str) -> anyhow::Result<f64> {
    value
        .as_f64()
        .with_context(|| format!("place_inference {what} is not a number: {value}"))
}

fn whole(value: &Value, what: &str) -> anyhow::Result<u32> {
    let n = value
        .as_u64()
        .with_context(|| format!("place_inference {what} is not a whole number: {value}"))?;
    Ok(u32::try_from(n)?)
}

/// Every `<name>_l` / `<name>_r` a level's SQL reads is a column the scoring gives, and the SQL is one
/// expression: the contract is trusted, this catches a model trained on a column the stage lacks.
fn columns_known(condition: &str) -> anyhow::Result<()> {
    ensure!(
        !condition.contains(';') && !condition.contains("--"),
        "a level's SQL {condition:?} is more than one expression"
    );
    let mut word = String::new();
    for c in condition.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_alphanumeric() || c == '_' {
            word.push(c);
            continue;
        }
        let side = word
            .strip_suffix("_l")
            .map(|name| (name, LEFT_COLUMNS.as_slice()))
            .or_else(|| {
                word.strip_suffix("_r")
                    .map(|name| (name, RIGHT_COLUMNS.as_slice()))
            });
        if let Some((name, known)) = side {
            ensure!(
                known.contains(&name),
                "a level's SQL {condition:?} reads {word}, which the scoring does not give"
            );
        }
        word.clear();
    }
    Ok(())
}

fn model_of(dataset: &str, model: &Value, bands: &Value) -> anyhow::Result<Model> {
    let mut comparisons = Vec::new();
    for comparison in model["comparisons"].as_array().into_iter().flatten() {
        let mut levels = Vec::new();
        let every = comparison["comparison_levels"]
            .as_array()
            .with_context(|| format!("{dataset}: a comparison has no levels"))?;
        for (at, level) in every.iter().enumerate() {
            let condition = level["sql_condition"]
                .as_str()
                .with_context(|| format!("{dataset}: a level has no sql_condition"))?
                .to_owned();
            ensure!(
                (condition == "ELSE") == (at + 1 == every.len()),
                "{dataset}: ELSE is the last level only"
            );
            columns_known(&condition)?;
            let weight = if level["is_null_level"].as_bool().unwrap_or(false) {
                0.0
            } else {
                let m = number(&level["m_probability"], "m_probability")?;
                let u = number(&level["u_probability"], "u_probability")?;
                ensure!(
                    m > 0.0 && m <= 1.0 && u > 0.0 && u <= 1.0,
                    "{dataset}: m {m} and u {u} are not probabilities"
                );
                (m / u).log2()
            };
            levels.push(Level { condition, weight });
        }
        comparisons.push(levels);
    }
    ensure!(
        !comparisons.is_empty(),
        "{dataset}: the model has no comparison"
    );
    let mut ranges = Vec::new();
    for band in bands.as_array().into_iter().flatten() {
        let (low, high) = (
            number(&band["p_min"], "p_min")?,
            number(&band["p_max"], "p_max")?,
        );
        let measured = |what: &str| -> anyhow::Result<Option<f64>> {
            match &band[what] {
                Value::Null => Ok(None),
                value => number(value, what).map(Some),
            }
        };
        let (precision, wilson_low) = (measured("precision")?, measured("precision_wilson_low")?);
        let whole = match (precision, wilson_low) {
            (None, None) => true,
            (Some(precision), Some(wilson_low)) => {
                (0.0..=precision).contains(&wilson_low) && precision <= 1.0
            }
            _ => false,
        };
        ensure!(
            low < high && whole,
            "{dataset}: the band {band} is not a band"
        );
        ranges.push(Band {
            low,
            high,
            precision,
            wilson_low,
        });
    }
    ranges.sort_by(|a, b| a.low.total_cmp(&b.low));
    ensure!(
        ranges.windows(2).all(|w| w[0].high <= w[1].low),
        "{dataset}: bands overlap"
    );
    Ok(Model {
        comparisons,
        bands: ranges,
    })
}

/// Reads `place_inference`.
///
/// # Errors
/// A value missing or malformed, a model without its measured bands, a level's SQL reading a column
/// the scoring does not give, or a bundle of more than three parcels.
pub fn scoring(inference: &Value) -> anyhow::Result<Scoring> {
    let bundle = &inference["bundle"];
    let bundle_parcels = (
        whole(&bundle["min_parcels"], "bundle.min_parcels")?,
        whole(&bundle["max_parcels"], "bundle.max_parcels")?,
    );
    ensure!(
        bundle_parcels.0 >= 2 && bundle_parcels.0 <= bundle_parcels.1 && bundle_parcels.1 <= 3,
        "place_inference.bundle holds 2 to 3 parcels"
    );
    let mut models = BTreeMap::new();
    for (dataset, model) in inference["models"].as_object().into_iter().flatten() {
        let bands = &inference["accuracy"][dataset];
        ensure!(
            bands.is_array(),
            "place_inference.models.{dataset} has no measured accuracy"
        );
        models.insert(dataset.clone(), model_of(dataset, model, bands)?);
    }
    Ok(Scoring {
        prior_in_block: number(&inference["prior_in_block"], "prior_in_block")?,
        min_pair_weight: number(&inference["min_pair_weight"], "min_pair_weight")?,
        precision_bar: number(&inference["precision_bar"], "precision_bar")?,
        candidate_floor: number(&inference["candidate_floor"], "candidate_floor")?,
        max_candidates: whole(&inference["max_candidates"], "max_candidates")?,
        ownership_causes: inference["ownership_causes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_owned))
            .collect(),
        bundle_parcels,
        bundle_day_sales: whole(&bundle["max_sold_same_day"], "bundle.max_sold_same_day")?,
        bundle_days_before_sale: whole(&bundle["days_before_sale"], "bundle.days_before_sale")?,
        models,
    })
}

pub(super) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A building register's site: its main parcel and its 부속지번, of one 법정동·산.
const SITES_TABLE: &str = "CREATE OR REPLACE TEMP TABLE score_sites AS
WITH members AS (
  SELECT mgmt_key, pnu, lot FROM sub_parcels WHERE pnu IS NOT NULL
  UNION SELECT mgmt_key, sub_pnu, sub_lot FROM sub_parcels WHERE sub_pnu IS NOT NULL
)
SELECT DISTINCT list_sort(list(DISTINCT m.lot)) AS lots
FROM members m LEFT JOIN place_remap x ON x.old_code = substr(m.pnu, 1, 10) GROUP BY m.mgmt_key
HAVING count(DISTINCT m.lot) >= 2
   AND count(DISTINCT coalesce(x.current_code, substr(m.pnu, 1, 10)) || substr(m.pnu, 11, 1)) = 1;
";

/// The sites as candidates: each span every member holds one version through, areas summed, sold on
/// the days every member was (`score_candidates`' `sites`).
const SITE_CTES: &str = "site_members AS (SELECT lots, unnest(lots) AS lot FROM score_sites),
-- Each span every member holds one 토지이동이력 row through: the members' rows start the spans.
site_spans AS (
  SELECT lots, b, coalesce(lead(b) OVER (PARTITION BY lots ORDER BY b), DATE '9999-12-31') AS e
  FROM (SELECT DISTINCT m.lots, v.valid_from AS b FROM site_members m JOIN score_versions v USING (lot))
),
site_held AS (
  SELECT s.lots, s.b, s.e, v.pnu, v.dong, v.mtn, v.bon, v.area, v.zone, v.jimok, v.zone_as_of, v.from_history,
         v.valid_from AS _from, t.years, t.floors, t.floor_sum
  FROM site_spans s JOIN site_members m ON m.lots = s.lots
  JOIN score_versions v ON v.lot = m.lot AND v.valid_from <= s.b AND s.b < v.valid_to
  LEFT JOIN score_titles t ON t.lot = m.lot
),
-- The days every member was sold on.
site_sold AS (
  SELECT lots, list(day ORDER BY day) AS sold_on FROM (
    SELECT m.lots, d.day FROM site_members m
    JOIN (SELECT lot, unnest(sold_on) AS day FROM score_sold) d USING (lot)
    GROUP BY m.lots, d.day HAVING count(DISTINCT m.lot) = len(m.lots))
  GROUP BY lots
),
sites AS (
  SELECT string_agg(h.pnu, '+' ORDER BY h.pnu) || '@s' || CAST(h.b AS VARCHAR) AS candidate, h.lots,
         min(h.dong) AS dong, min(h.mtn) AS mtn, min(h.bon) AS bon, max(h.bon) AS bon_max, sum(h.area) AS area,
         CASE WHEN count(DISTINCT h.zone) = 1 THEN min(h.zone) END AS zone,
         CASE WHEN count(DISTINCT h.jimok) = 1 THEN min(h.jimok) END AS jimok,
         any_value(o.sold_on) AS sold_on, h.b AS valid_from, h.e AS valid_to,
         max(h._from) FILTER (WHERE h.from_history) AS area_as_of, min(h.zone_as_of) AS zone_as_of,
         flatten(list(coalesce(h.years, []))) AS years, flatten(list(coalesce(h.floors, []))) AS floors,
         sum(h.floor_sum) AS floor_sum
  FROM site_held h LEFT JOIN site_sold o ON o.lots = h.lots
  GROUP BY h.lots, h.b, h.e HAVING count(*) = len(h.lots) AND count(DISTINCT h.dong || h.mtn) = 1
)";

/// A parcel's states, one at a time of each `@of@`: its 토지이동이력 rows (a parcel no row names, by its
/// land register row), today's zone, and the 법정동·산·본번 of the number each row was written under, the
/// 법정동 carried to the current code.
const STATES_TABLE: &str = "CREATE OR REPLACE TABLE @table@ AS
WITH hist AS (
  SELECT lot, pnu, land_category, area_m2, TRY_CAST(moved_at AS DATE) AS valid_from,
         coalesce(TRY_CAST(nullif(erased_at, '9999-12-31') AS DATE), DATE '9999-12-31') AS valid_to,
         true AS from_history
  FROM land_history WHERE lot IS NOT NULL AND area_m2 IS NOT NULL AND TRY_CAST(moved_at AS DATE) IS NOT NULL
),
bare AS (
  SELECT lot, pnu, land_category, area_m2, DATE '0001-01-01' AS valid_from, DATE '9999-12-31' AS valid_to,
         false AS from_history
  FROM land WHERE lot IS NOT NULL AND area_m2 > 0 AND lot NOT IN (SELECT lot FROM hist)
),
said AS (
  SELECT r.*, coalesce(x.current_code, substr(r.pnu, 1, 10)) AS dong
  FROM (SELECT * FROM hist UNION ALL BY NAME SELECT * FROM bare) r
  LEFT JOIN place_remap x ON x.old_code = substr(r.pnu, 1, 10)
),
-- One row a day: a history issued again under a new code says each day twice.
states AS (
  SELECT * FROM said
  QUALIFY row_number() OVER (PARTITION BY @of@, valid_from ORDER BY valid_to DESC, area_m2, land_category, pnu) = 1
),
-- One state at a time: a later row's moved_at ends the one before. The register's erased_at
-- leaves rows open beside each other, and a parcel counted twice halves its probability.
turns AS (
  SELECT * REPLACE (least(valid_to, coalesce(lead(valid_from) OVER (PARTITION BY @of@ ORDER BY valid_from),
                                             DATE '9999-12-31')) AS valid_to)
  FROM states
)
SELECT v.lot, v.pnu, v.land_category AS jimok, TRY_CAST(v.area_m2 AS @area@) AS area, v.valid_from, v.valid_to,
       v.from_history, z.zone_name_1 AS zone, TRY_CAST(z.data_reference_date AS DATE) AS zone_as_of,
       v.dong, substr(v.pnu, 11, 1) AS mtn, TRY_CAST(substr(v.pnu, 12, 4) AS INTEGER) AS bon
FROM turns v
LEFT JOIN (SELECT lot, any_value(zone_name_1 ORDER BY data_reference_date DESC NULLS LAST, pnu) AS zone_name_1,
                  max(data_reference_date) AS data_reference_date
           FROM land GROUP BY lot) z ON z.lot = v.lot
WHERE v.valid_from < v.valid_to;
";

/// The numbers of a parcel no 토지이동이력 row of it is written under, which the door or another register alone knows: its
/// states under each of them too, as a deal is written under the number of its day whatever the register says since.
const KNOWN_NUMBERS: &str = "INSERT INTO score_numbers
SELECT v.* REPLACE (n.pnu AS pnu, n.dong AS dong, substr(n.pnu, 11, 1) AS mtn,
                    TRY_CAST(substr(n.pnu, 12, 4) AS INTEGER) AS bon)
FROM score_versions v JOIN (
  SELECT p.place_id AS lot, coalesce(x.current_code, substr(p.pnu, 1, 10)) AS dong, min(p.pnu) AS pnu
  FROM place_numbers p LEFT JOIN place_remap x ON x.old_code = substr(p.pnu, 1, 10)
  GROUP BY 1, 2, substr(p.pnu, 11)
) n USING (lot)
ANTI JOIN score_numbers s ON s.lot = n.lot AND s.dong = n.dong AND substr(s.pnu, 11) = substr(n.pnu, 11);
";

/// The candidates, once per placement: `score_versions` (a parcel's 지목, area and range of days,
/// today's zone), `score_numbers` (the same of each number the parcel had), `score_sold` (its sale
/// days), `score_titles` (its main buildings' 사용승인 years and floor areas) and `score_candidates`
/// (every version of a number, bundle and register's site, with the newest sale day the file holds).
///
/// Reads `land_history` (`pnu`, `land_category`, `area_m2`, `moved_at`, `erased_at`), `land` (`pnu`,
/// `land_category`, `area_m2`, `zone_name_1`, `data_reference_date`), `ownership` (`pnu`,
/// `ownership_changed_on`, `ownership_change_reason`, `data_reference_date`), `titles` (`pnu`, `approval_year`,
/// `floor_area_m2`: the main buildings'), `sub_parcels`, each with the `lot` its rows are of (`registers.sql`),
/// `place_numbers` and `place_remap`.
#[must_use]
pub fn candidates_sql(scoring: &Scoring) -> String {
    let causes = if scoring.ownership_causes.is_empty() {
        "NULL".to_owned()
    } else {
        scoring
            .ownership_causes
            .iter()
            .map(|c| quoted(c))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let (fewest, most) = scoring.bundle_parcels;
    let triples = if most >= 3 {
        "  UNION ALL\n  SELECT a.dong, a.mtn, a.day, [a.lot, b.lot, c.lot] FROM score_days a\n    \
         JOIN score_days b ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.lot < b.lot\n    \
         JOIN score_days c ON a.dong = c.dong AND a.mtn = c.mtn AND a.day = c.day AND b.lot < c.lot\n"
    } else {
        ""
    };
    let pairs = if fewest <= 2 {
        "  SELECT a.dong, a.mtn, a.day, [a.lot, b.lot] AS lots FROM score_days a JOIN score_days b\n    \
         ON a.dong = b.dong AND a.mtn = b.mtn AND a.day = b.day AND a.lot < b.lot\n"
    } else {
        "  SELECT NULL::VARCHAR AS dong, NULL::VARCHAR AS mtn, NULL::DATE AS day, []::VARCHAR[] AS lots WHERE false\n"
    };
    // A bundle and a site read a parcel's one state of the day. A parcel alone is looked for at each number it had: the
    // register leaves a former number's row open beside the next one's, and the deal is written under either.
    let states = |table: &str, of: &str| {
        fill(
            STATES_TABLE,
            &[("table", table), ("of", of), ("area", AREA)],
        )
    };
    let versions = states("score_versions", "lot");
    let numbers = states("score_numbers", "lot, dong, substr(pnu, 11)");
    format!(
        "{versions}{numbers}{KNOWN_NUMBERS}CREATE OR REPLACE TABLE score_sold AS
  SELECT lot, list(DISTINCT TRY_CAST(ownership_changed_on AS DATE)) AS sold_on FROM ownership
  WHERE ownership_change_reason IN ({causes}) AND TRY_CAST(ownership_changed_on AS DATE) IS NOT NULL
  GROUP BY lot;
-- The newest day its owner changed, for any reason (the register keeps no older sale under a later change),
-- and the day the register is of for this parcel: an edition holds some parcels only.
CREATE OR REPLACE TABLE score_owner_changed AS
  SELECT lot, max(TRY_CAST(ownership_changed_on AS DATE)) AS last_change,
         max(TRY_CAST(data_reference_date AS DATE)) AS known_until
  FROM ownership GROUP BY lot;
-- As the models were trained: every main title's year and floor area, nulls kept.
CREATE OR REPLACE TABLE score_titles AS
  SELECT lot, list(DISTINCT TRY_CAST(approval_year AS INTEGER)) AS years,
         list(TRY_CAST(floor_area_m2 AS {AREA})) AS floors, sum(TRY_CAST(floor_area_m2 AS {AREA})) AS floor_sum
  FROM titles WHERE lot IS NOT NULL GROUP BY lot;
CREATE OR REPLACE TEMP TABLE score_days AS
  SELECT * FROM (
    SELECT DISTINCT s.lot, v.dong, v.mtn, unnest(s.sold_on) AS day
    FROM score_sold s JOIN (SELECT DISTINCT lot, dong, mtn FROM score_versions) v USING (lot))
  QUALIFY count(*) OVER (PARTITION BY dong, mtn, day) BETWEEN {fewest} AND {day_sales};
{SITES_TABLE}CREATE OR REPLACE TABLE score_candidates AS
WITH singles AS (
  SELECT v.pnu || '#' || CAST(v.valid_from AS VARCHAR) AS candidate, [v.lot] AS lots, v.dong, v.mtn,
         v.bon, v.bon AS bon_max, v.area, v.zone, v.jimok, s.sold_on, v.valid_from, v.valid_to,
         CASE WHEN v.from_history THEN v.valid_from END AS area_as_of, v.zone_as_of,
         t.years, t.floors, t.floor_sum
  FROM score_numbers v LEFT JOIN score_sold s USING (lot) LEFT JOIN score_titles t USING (lot)
),
sets AS (
{pairs}{triples}),
members AS (SELECT s.*, unnest(s.lots) AS lot FROM sets s),
dated AS (
  SELECT m.*, v.pnu, v.area, v.zone, v.jimok, v.bon, v.zone_as_of, v.from_history, v.valid_from AS _from,
         t.years, t.floors, t.floor_sum
  FROM members m JOIN score_versions v ON v.lot = m.lot AND v.valid_from <= m.day AND m.day < v.valid_to
                                      AND v.dong = m.dong AND v.mtn = m.mtn
  LEFT JOIN score_titles t ON t.lot = m.lot
),
bundles AS (
  SELECT string_agg(pnu, '+' ORDER BY pnu) || '@' || CAST(day AS VARCHAR) AS candidate, lots, dong, mtn,
         min(bon) AS bon, max(bon) AS bon_max, sum(area) AS area,
         CASE WHEN count(DISTINCT zone) = 1 THEN min(zone) END AS zone,
         CASE WHEN count(DISTINCT jimok) = 1 THEN min(jimok) END AS jimok, [day] AS sold_on,
         CAST(day - INTERVAL {days} DAY AS DATE) AS valid_from, CAST(day + INTERVAL 1 DAY AS DATE) AS valid_to,
         max(_from) FILTER (WHERE from_history) AS area_as_of, min(zone_as_of) AS zone_as_of,
         flatten(list(coalesce(years, []))) AS years, flatten(list(coalesce(floors, []))) AS floors,
         sum(floor_sum) AS floor_sum
  FROM dated GROUP BY dong, mtn, day, lots HAVING count(*) = len(lots)
),
{SITE_CTES}
SELECT *, (SELECT max(d) FROM (SELECT unnest(sold_on) AS d FROM score_sold)) AS owner_file_end,
       CAST(floor(bon / {LOT_BIN}) AS INTEGER) AS _bin
FROM (SELECT * FROM singles
      -- A day's bundle that is a site is the site (sold on that day too): one candidate, not two.
      UNION ALL BY NAME SELECT b.* FROM bundles b ANTI JOIN score_sites s ON s.lots = b.lots
      UNION ALL BY NAME SELECT * FROM sites)
WHERE bon IS NOT NULL;",
        day_sales = scoring.bundle_day_sales,
        days = scoring.bundle_days_before_sale,
    )
}

/// One comparison as Splink renders it: the first level whose SQL holds gives its weight.
fn comparison_sql(levels: &[Level]) -> String {
    let mut sql = String::from("CASE");
    for level in levels {
        if level.condition == "ELSE" {
            let _ = write!(sql, " ELSE {:?}", level.weight);
        } else {
            let _ = write!(sql, " WHEN {} THEN {:?}", level.condition, level.weight);
        }
    }
    if levels.last().is_none_or(|l| l.condition != "ELSE") {
        sql.push_str(" ELSE 0.0");
    }
    sql.push_str(" END");
    sql
}

/// A band's measurement (`what`) for the probability `s._p`, from its dataset's bands (NULL outside
/// them).
fn band_sql(bands: &[Band], what: fn(&Band) -> Option<f64>) -> String {
    let mut sql = String::from("CASE");
    for band in bands {
        let below = if band.high >= 1.0 { "<=" } else { "<" };
        let value = what(band).map_or_else(|| "NULL::DOUBLE".to_owned(), |v| format!("{v:?}"));
        let _ = write!(
            sql,
            " WHEN s._p >= {:?} AND s._p {below} {:?} THEN {value}",
            band.low, band.high
        );
    }
    sql.push_str(" END");
    sql
}

/// Every (masked deal, candidate) pair the models compare, as the CTEs `l`, `binned` and `pairs`
/// over `masked` and `score_candidates` (ending in a comma): one copy for the scoring
/// ([`scored_sql`]) and the training's export ([`pairs_sql`]), so the pairs a model is trained on are
/// the pairs it scores.
fn pairs_ctes() -> String {
    format!(
        "WITH l AS (
  SELECT row_id, legal_dong_code AS dong, CASE WHEN lot_mountain THEN '2' ELSE '1' END AS mtn, lot_low, lot_high,
         TRY_CAST(land_area_m2 AS {AREA}) AS area_l, zone AS zone_l, jimok AS jimok_l, deal_date AS deal_date_l,
         TRY_CAST(building_year AS INTEGER) AS building_year_l, TRY_CAST(floor_area_m2 AS {AREA}) AS floor_area_l
  FROM masked WHERE deal_date IS NOT NULL AND lot_low IS NOT NULL
),
binned AS (
  SELECT l.*, unnest(range(CAST(floor(lot_low / {LOT_BIN}) AS INTEGER), CAST(floor(lot_high / {LOT_BIN}) AS INTEGER) + 1)) AS _bin
  FROM l
),
pairs AS (
  SELECT b.row_id, c.candidate, c.lots, c.area_as_of, c.zone_as_of, b.area_l, b.zone_l, b.jimok_l, b.deal_date_l,
         b.building_year_l, b.floor_area_l, c.area AS area_r, c.zone AS zone_r, c.jimok AS jimok_r,
         c.sold_on AS sold_on_r, c.owner_file_end AS owner_file_end_r, c.years AS years_r, c.floors AS floors_r,
         c.floor_sum AS floor_sum_r
  FROM binned b JOIN score_candidates c
    ON c.dong = b.dong AND c.mtn = b.mtn AND c._bin = b._bin AND c.bon >= b.lot_low AND c.bon_max <= b.lot_high
   AND c.valid_from <= b.deal_date_l AND b.deal_date_l < c.valid_to
),"
    )
}

/// `select` over the pairs [`pairs_ctes`] gives.
fn over_pairs(select: &str) -> String {
    format!(
        "{}\n{select}",
        pairs_ctes().trim_end().trim_end_matches(',')
    )
}

/// The pairs [`pairs_ctes`] gives, as one `SELECT` with the deal's dataset (the
/// training reads them, never a candidate SQL of its own).
#[must_use]
pub fn pairs_sql() -> String {
    over_pairs("SELECT m.dataset_slug, p.* FROM pairs p JOIN masked m USING (row_id)")
}

/// How many pairs [`scored_sql`] weighs over `masked`: counted as they are met, held nowhere.
#[must_use]
pub fn pairs_count_sql() -> String {
    over_pairs("SELECT count(*) FROM pairs")
}

/// One dataset's scored rows, as one `SELECT` over `masked` (that dataset's deals) and
/// `score_candidates`: a row per (deal, parcel), the candidate of the higher probability where two
/// name one parcel: `row_id`, `lot`, `lots` (a bundle's parcels, else NULL),
/// `place_identity_grade`, `place_tier`, `place_accuracy`, `place_accuracy_state`, `place_area_as_of`,
/// `place_zone_as_of`, `place_candidate_count` (the deal's candidates nothing contradicts, those over
/// `max_candidates` too; a bundle is one), `place_probability` (its share of the deal, which no measurement backs:
/// evidence for a count, never an accuracy).
///
/// A candidate that is not linked is listed only where nothing on record contradicts it: its area
/// is the deal's within `area_apart` ([`AREA_APART`]) or one of the two is not known, and its owner changed since the
/// deal or the register is of a day too soon after it to say. The probability
/// alone lists a parcel of another area whose building year or sale day happens to agree, and where
/// the two disagree on the parcel the deal is on neither.
#[must_use]
pub fn scored_sql(scoring: &Scoring, model: &Model, area_apart: &str) -> String {
    let weight = model
        .comparisons
        .iter()
        .map(|levels| comparison_sql(levels))
        .collect::<Vec<_>>()
        .join("\n       + ");
    let q = scoring.prior_in_block;
    format!(
        "{pairs}
weighed AS (
  SELECT row_id, candidate, lots, area_as_of, zone_as_of,
       abs(area_l - area_r) < {area_apart} AS _area_fits, deal_date_l AS _deal,
       {weight} AS _w
  FROM pairs
),
-- A parcel whose two numbers fall under one mask is one candidate, by the one that fits best.
once AS (
  SELECT * FROM weighed QUALIFY row_number() OVER (PARTITION BY row_id, lots ORDER BY _w DESC, candidate) = 1
),
summed AS (
  SELECT *, count(*) OVER (PARTITION BY row_id) AS _n,
         coalesce(sum(pow(2, _w)) FILTER (WHERE _w >= {floor:?}) OVER (PARTITION BY row_id), 0) AS _sum,
         row_number() OVER (PARTITION BY row_id ORDER BY _w DESC, candidate) AS _rank
  FROM once
),
probable AS (
  SELECT *, ({q:?} / _n) * pow(2, _w) / (({q:?} / _n) * _sum + (1 - {q:?})) AS _p
  FROM summed
),
scored AS (SELECT s.*, {accuracy} AS _accuracy, {wilson} AS _wilson_low FROM probable s),
best AS (
  SELECT row_id, coalesce(max(_wilson_low) FILTER (WHERE _rank = 1), 0) >= {bar:?} AS _linked
  FROM scored GROUP BY row_id
),
kept AS (
  SELECT s.*, b._linked FROM scored s JOIN best b USING (row_id)
  WHERE (b._linked AND s._rank = 1)
     OR (NOT b._linked AND s._p >= {listed:?} AND coalesce(s._area_fits, true))
),
-- A candidate every parcel of which kept its owner from before the deal is not where it was.
changed AS (
  SELECT k.* FROM (SELECT *, unnest(lots) AS lot FROM kept) k LEFT JOIN score_owner_changed o USING (lot)
  QUALIFY _linked OR NOT bool_and(coalesce(
    o.last_change < _deal - 60 AND _deal + {REGISTERED_WITHIN_DAYS} <= o.known_until, false))
    OVER (PARTITION BY row_id, candidate)
),
counted AS (
  SELECT *, count(DISTINCT candidate) OVER (PARTITION BY row_id) AS _candidates,
         dense_rank() OVER (PARTITION BY row_id ORDER BY _rank) AS _place
  FROM changed
)
SELECT row_id, lot, CASE WHEN len(lots) > 1 THEN lots END AS lots,
       '{SCORED_GRADE}' AS place_identity_grade,
       CASE WHEN _linked THEN '{LINKED}'
            WHEN _candidates = 1 AND _area_fits AND _p >= 0.5 THEN '{SOLE}' ELSE '{CANDIDATE}' END AS place_tier,
       _accuracy AS place_accuracy,
       CASE WHEN _accuracy IS NULL THEN '{UNMEASURED}' ELSE '{MEASURED}' END AS place_accuracy_state,
       area_as_of AS place_area_as_of, zone_as_of AS place_zone_as_of,
       _candidates AS place_candidate_count, round(_p, 4) AS place_probability
FROM counted WHERE _place <= {most}
QUALIFY row_number() OVER (PARTITION BY row_id, lot ORDER BY _p DESC, candidate) = 1",
        floor = scoring.min_pair_weight,
        bar = scoring.precision_bar,
        listed = scoring.candidate_floor,
        most = scoring.max_candidates,
        pairs = pairs_ctes(),
        accuracy = band_sql(&model.bands, |b| b.precision),
        wilson = band_sql(&model.bands, |b| b.wilson_low),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::real_transaction_placement_stage::tests::{inference, INDUSTRIAL};
    use serde_json::json;

    #[test]
    fn a_level_weighs_log2_of_m_over_u_and_a_null_level_nothing() -> anyhow::Result<()> {
        let scoring = scoring(&inference(true))?;
        let model = &scoring.models[INDUSTRIAL];
        assert!(model.comparisons[0][0].weight.abs() < f64::EPSILON);
        assert!((model.comparisons[0][1].weight - 80.0_f64.log2()).abs() < 1e-12);
        assert_eq!(
            model
                .bands
                .iter()
                .map(|b| (b.low, b.high, b.precision))
                .collect::<Vec<_>>(),
            vec![(0.05, 0.9, Some(0.4)), (0.9, 1.0, Some(0.995))]
        );
        Ok(())
    }

    #[test]
    fn a_level_reading_a_column_the_scoring_lacks_is_refused() {
        let mut contract = inference(true);
        contract["models"][INDUSTRIAL]["comparisons"][0]["comparison_levels"][1]["sql_condition"] =
            json!("abs(floor_l - floor_r) < 0.05");
        let refused = scoring(&contract)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(refused.contains("floor_l"), "{refused}");
    }

    #[test]
    fn a_model_without_its_measured_bands_is_refused() {
        let mut contract = inference(true);
        contract["accuracy"] = json!({});
        assert!(scoring(&contract).is_err());
    }

    #[test]
    fn an_unmeasured_band_carries_no_accuracy_and_half_a_measurement_is_refused(
    ) -> anyhow::Result<()> {
        let mut contract = inference(true);
        contract["accuracy"][INDUSTRIAL][0]["precision"] = Value::Null;
        assert!(scoring(&contract).is_err());
        contract["accuracy"][INDUSTRIAL][0]["precision_wilson_low"] = Value::Null;
        let top = scoring(&contract)?.models[INDUSTRIAL].bands[1];
        assert_eq!((top.precision, top.wilson_low), (None, None));
        Ok(())
    }
}
