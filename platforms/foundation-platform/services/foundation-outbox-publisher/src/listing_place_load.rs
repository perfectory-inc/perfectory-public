//! Keeps the listing store's row of each parcel a listing names (`listing.listing_place`): where it is and what the
//! list's filters ask of it, from the lakehouse.
//!
//! A PNU is the one a listing wrote. Its place is the one the place-id bridge gives that code, and its current PNU the
//! code that place stands under now (`place_id_join`, the bridge's one reader), so a listing that wrote a code changed
//! since stands on its parcel all the same. The current PNU's rows of `gold.parcel_marker` and
//! `gold.place_filter_attribute` give the point and the attributes, each read through its current table.
//!
//! The run first makes the rows' PNUs the ones the listings name: a listing's newest version and its shown one. The PNU
//! no listing names any more leaves. Then it reads the new PNUs alone, or every one when a table moved since the last
//! run (`listing.listing_place_read`) or the code did, and writes the rows whose values differ, all in one
//! transaction: a failed run leaves the rows as they were. A PNU with no point keeps the reason, which the reviewer
//! reads before the listing is shown.

use std::path::Path;

use anyhow::{Context, Result};
use foundation_publisher_core::{code_change, pipes};
use foundation_publisher_silver::duckdb_parquet_stage::DuckDbParquetStage;
use foundation_publisher_silver::parcel_nearby_stage::Source;
use foundation_publisher_silver::place_id_join::{official_pnus_sql, place_ids_sql, BRIDGE_SOURCE};
use foundation_publisher_silver::place_identity_stage;
use foundation_shared_kernel::{pnu::is_pnu, settings};
use lakehouse_domain::{LakehouseTableContract, GOLD_PARCEL_MARKER, GOLD_PLACE_FILTER_ATTRIBUTE};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{Connection, PgConnection};

use crate::lakehouse_reader::{self, LakehouseReader};

/// Where the `DuckDB` the load reads with keeps its database and spill (the job's state root).
const WORK_ENV: &str = "FOUNDATION_PLATFORM_LISTING_PLACE_WORK";

/// The PNUs the listings name: each one's newest version's and its shown version's.
const NAMED: &str =
    "SELECT primary_pnu FROM listing.listing_current WHERE primary_pnu IS NOT NULL \
     UNION SELECT primary_pnu FROM listing.shown_listing WHERE primary_pnu IS NOT NULL";

/// The shown listings whose parcel was looked for and has no point.
const SHOWN_WITHOUT_A_POINT: &str = "SELECT count(*) FROM listing.shown_listing \
     JOIN listing.listing_place USING (primary_pnu) WHERE missing_reason IS NOT NULL";

/// Writes the rows of `$1` (one object per PNU) whose values differ from the store's.
const WRITE: &str = "UPDATE listing.listing_place AS held \
     SET current_pnu = found.current_pnu, place_id = found.place_id, point = found.point, \
         attributes = found.attributes, missing_reason = found.missing_reason, updated_at = now() \
     FROM (SELECT pnu, current_pnu, place_id, attributes, missing_reason, \
               public.ST_SetSRID(public.ST_MakePoint(lon, lat), 4326) AS point \
           FROM jsonb_to_recordset($1) AS r(pnu text, current_pnu text, place_id text, lon float8, lat float8, \
               attributes jsonb, missing_reason text)) AS found \
     WHERE held.primary_pnu = found.pnu AND (held.updated_at IS NULL OR \
         (held.current_pnu, held.place_id, held.attributes, held.missing_reason, \
             public.ST_X(held.point), public.ST_Y(held.point)) \
         IS DISTINCT FROM (found.current_pnu, found.place_id, found.attributes, found.missing_reason, \
             public.ST_X(found.point), public.ST_Y(found.point)))";

/// What the lakehouse says of one PNU.
#[derive(Debug, Deserialize)]
struct Found {
    pnu: String,
    current_pnu: String,
    place_id: Option<String>,
    /// Whether the marker table holds the parcel, with or without a point.
    served: bool,
    marker_lon: Option<f64>,
    marker_lat: Option<f64>,
    /// The parcel's row of the attributes, the queryables' columns alone.
    attributes: Option<Map<String, Value>>,
}

impl Found {
    /// A PNU no table holds.
    fn nowhere(pnu: String) -> Self {
        Self {
            current_pnu: pnu.clone(),
            pnu,
            place_id: None,
            served: false,
            marker_lon: None,
            marker_lat: None,
            attributes: None,
        }
    }

    /// The store's row: the attributes it has, with the current PNU among them whether or not the attributes table
    /// holds the parcel (the region filter asks it), and the reason when there is no point.
    fn row(self) -> Value {
        let mut attributes: Map<String, Value> = self
            .attributes
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .collect();
        attributes.insert("pnu".to_owned(), json!(self.current_pnu));
        let missing = match (self.marker_lon.is_some(), self.served) {
            (true, _) => None,
            (false, true) => Some("no_marker"),
            (false, false) => Some("no_parcel"),
        };
        json!({
            "pnu": self.pnu,
            "current_pnu": self.current_pnu,
            "place_id": self.place_id,
            "lon": self.marker_lon,
            "lat": self.marker_lat,
            "attributes": attributes,
            "missing_reason": missing,
        })
    }
}

/// The tables the rows are read from, each at the snapshot this run pinned.
struct Pins {
    bridge: i64,
    markers: i64,
    attributes: i64,
}

impl Pins {
    /// Each table's snapshot now; `None` while a table's current rows are not at its head (its own run is committing,
    /// and starts this lane when it ends).
    async fn now(reader: &LakehouseReader) -> Result<Option<Self>> {
        let current = |contract: &'static LakehouseTableContract| async move {
            let head = place_identity_stage::pinned(reader.catalog(), contract.table_name).await?;
            reader.current_pin(contract, head).await
        };
        let bridge = place_identity_stage::pinned(reader.catalog(), BRIDGE_SOURCE).await?;
        let (Some(markers), Some(attributes)) = (
            current(&GOLD_PARCEL_MARKER).await?,
            current(&GOLD_PLACE_FILTER_ATTRIBUTE).await?,
        ) else {
            return Ok(None);
        };
        Ok(Some(Self {
            bridge,
            markers,
            attributes,
        }))
    }

    /// What `listing.listing_place_read` holds of a run that read these.
    fn text(&self) -> String {
        format!(
            "bridge={};markers={};attributes={}",
            self.bridge, self.markers, self.attributes
        )
    }
}

/// `contract`'s current table at `snapshot`.
fn current_rows(contract: &LakehouseTableContract, snapshot: i64) -> Result<String> {
    let table = contract
        .current_table()
        .with_context(|| format!("{} keeps no current table", contract.table_name))?
        .table_name;
    lakehouse_reader::source(table.as_str(), Some(snapshot))
}

/// The PNUs as SQL constants, so a scan reads only the row groups that hold them.
///
/// # Errors
/// One is not a PNU: only digits go into a statement.
fn constants<'a>(pnus: impl IntoIterator<Item = &'a str>) -> Result<String> {
    pnus.into_iter()
        .map(|pnu| {
            anyhow::ensure!(is_pnu(pnu), "{pnu:?} is not a PNU");
            Ok(format!("'{pnu}'"))
        })
        .collect::<Result<Vec<_>>>()
        .map(|quoted| quoted.join(", "))
}

/// Resolves the temp table `wanted` (`pnu`) into `resolved` (`pnu, current_pnu, place_id`) by the bridge's own two
/// questions, asked of the slice of the bridge that holds the wanted codes' places (`gold_place_id_bridge`).
fn resolve(stage: &DuckDbParquetStage) -> Result<()> {
    const WANTED: &str = "code IN (SELECT pnu FROM wanted)";
    let places = place_ids_sql(&Source::Local, WANTED)?;
    let official = official_pnus_sql(stage.connection(), &Source::Local, WANTED)?;
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE resolved AS \
             SELECT w.pnu, coalesce(o.official_pnu, w.pnu) AS current_pnu, \
                 CAST(p.place_id AS VARCHAR) AS place_id \
             FROM wanted w LEFT JOIN ({places}) p USING (pnu) LEFT JOIN ({official}) o USING (pnu)"
        ))
        .context("the listings' PNUs were not resolved")
}

/// What the lakehouse at `pins` says of each of `pnus`; the attributes are `columns` of their table.
fn found(
    reader: &LakehouseReader,
    pins: &Pins,
    pnus: &[String],
    columns: &str,
) -> Result<Vec<Found>> {
    if pnus.is_empty() {
        return Ok(Vec::new());
    }
    let wanted = constants(pnus.iter().map(String::as_str))?;
    let bridge = lakehouse_reader::source(BRIDGE_SOURCE.as_str(), Some(pins.bridge))?;
    reader.execute(&format!(
        "CREATE OR REPLACE TEMP TABLE wanted AS SELECT unnest([{wanted}]) AS pnu; \
         CREATE OR REPLACE TEMP TABLE gold_place_id_bridge AS SELECT * FROM {bridge} \
         WHERE unit = 'parcel' AND place_id IN \
             (SELECT place_id FROM {bridge} WHERE unit = 'parcel' AND code IN ({wanted}))"
    ))?;
    reader.with_stage(resolve)?;
    #[derive(Deserialize)]
    struct Current {
        current_pnu: String,
    }
    let current: Vec<Current> = reader.rows("SELECT DISTINCT current_pnu FROM resolved")?;
    let current = constants(current.iter().map(|row| row.current_pnu.as_str()))?;
    reader.rows(&format!(
        "WITH markers AS (SELECT pnu, marker_lon, marker_lat FROM {markers} WHERE pnu IN ({current})), \
         attributes AS (SELECT pnu, a AS attributes FROM (SELECT {columns} FROM {attributes} \
             WHERE pnu IN ({current})) a) \
         SELECT r.pnu, r.current_pnu, r.place_id, m.pnu IS NOT NULL AS served, m.marker_lon, m.marker_lat, \
             a.attributes \
         FROM resolved r LEFT JOIN markers m ON m.pnu = r.current_pnu \
         LEFT JOIN attributes a ON a.pnu = r.current_pnu",
        markers = current_rows(&GOLD_PARCEL_MARKER, pins.markers)?,
        attributes = current_rows(&GOLD_PLACE_FILTER_ATTRIBUTE, pins.attributes)?,
    ))
}

/// Makes the store's PNUs the ones the listings name: how many left, how many it lacked.
async fn follow_the_listings(conn: &mut PgConnection) -> Result<(u64, u64)> {
    let left = sqlx::query(&format!(
        "DELETE FROM listing.listing_place WHERE primary_pnu NOT IN ({NAMED})"
    ))
    .execute(&mut *conn)
    .await?
    .rows_affected();
    // The trigger adds each; this is for one whose row another run removed while its listing was being written.
    let lacked = sqlx::query(&format!(
        "INSERT INTO listing.listing_place (primary_pnu) {NAMED} ON CONFLICT DO NOTHING"
    ))
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok((left, lacked))
}

/// Writes the store's rows of the PNUs the listings name, the module's head.
///
/// # Errors
/// A missing setting, a lakehouse table that cannot be read, or a store that refuses the write: nothing is written
/// then, and the next run does it.
pub async fn run() -> Result<()> {
    let mut conn =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await?
            .acquire()
            .await?
            .detach();
    let (left, lacked) = follow_the_listings(&mut conn).await?;
    let reader = LakehouseReader::open(Path::new(&settings::required(WORK_ENV)?)).await?;
    let Some(pins) = Pins::now(&reader).await? else {
        pipes::outcome(
            "waiting",
            Some(&json!({"reason": "a place table's current rows are behind its head"})),
        );
        return Ok(());
    };
    let read_at: Option<String> = sqlx::query_scalar("SELECT pins FROM listing.listing_place_read")
        .fetch_optional(&mut conn)
        .await?;
    let moved = read_at.as_deref() != Some(pins.text().as_str())
        || code_change::whole(code_change::rebuild()?.as_deref());
    let pnus: Vec<String> = sqlx::query_scalar(
        "SELECT primary_pnu FROM listing.listing_place WHERE $1 OR updated_at IS NULL ORDER BY 1",
    )
    .bind(moved)
    .fetch_all(&mut conn)
    .await?;
    let columns = foundation_listing_api::filter::Queryables::from_contract(
        &foundation_listing_api::schema()?,
    )?
    .place_columns()
    .join(", ");
    // A listing may hold nineteen digits no parcel number has: it is a parcel that is not there, not a failed run.
    let (asked, never): (Vec<String>, Vec<String>) =
        pnus.iter().cloned().partition(|pnu| is_pnu(pnu));
    let rows: Vec<Value> = found(&reader, &pins, &asked, &columns)?
        .into_iter()
        .chain(never.into_iter().map(Found::nowhere))
        .map(Found::row)
        .collect();
    anyhow::ensure!(
        rows.len() == pnus.len(),
        "{} PNUs were asked and {} rows came back",
        pnus.len(),
        rows.len()
    );
    let before: i64 = sqlx::query_scalar(SHOWN_WITHOUT_A_POINT)
        .fetch_one(&mut conn)
        .await?;
    let written = write(&mut conn, &pins, rows).await?;
    let without_a_point: i64 = sqlx::query_scalar(SHOWN_WITHOUT_A_POINT)
        .fetch_one(&mut conn)
        .await?;
    let missing: Vec<(String, i64)> = sqlx::query_as(
        "SELECT missing_reason, count(*) FROM listing.listing_place WHERE missing_reason IS NOT NULL GROUP BY 1",
    )
    .fetch_all(&mut conn)
    .await?;
    let summary = json!({
        "whole": moved,
        "asked": pnus.len(),
        "written": written,
        "left": left,
        "lacked": lacked,
        "missing": missing.into_iter().map(|(reason, count)| (reason, json!(count))).collect::<Map<_, _>>(),
        "shown_without_a_point": without_a_point,
        "pins": pins.text(),
    });
    let warning = (without_a_point > before).then(|| {
        format!(
            "{without_a_point} shown listings have no point on the map, {before} before this run"
        )
    });
    pipes::outcome_warned(
        if written > 0 || left > 0 {
            "changed"
        } else {
            "unchanged"
        },
        Some(&summary),
        warning.as_deref(),
    );
    Ok(())
}

/// Writes the rows that differ and what they were read at, in one transaction: how many differed.
async fn write(conn: &mut PgConnection, pins: &Pins, rows: Vec<Value>) -> Result<u64> {
    let mut transaction = conn.begin().await?;
    let written = sqlx::query(WRITE)
        .bind(Value::Array(rows))
        .execute(&mut *transaction)
        .await?
        .rows_affected();
    sqlx::query(
        "INSERT INTO listing.listing_place_read (pins) VALUES ($1) \
         ON CONFLICT (only_row) DO UPDATE SET pins = EXCLUDED.pins, read_at = now()",
    )
    .bind(pins.text())
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(written)
}

#[cfg(test)]
mod tests {
    use foundation_disposable_database::{run_in_disposable_database, TestResult};
    use foundation_publisher_silver::duckdb_parquet_stage::DuckDbParquetStage;
    use serde_json::json;

    use super::{constants, follow_the_listings, resolve, write, Found, Pins};

    fn found(served: bool, point: Option<(f64, f64)>) -> Found {
        Found {
            pnu: "9999911111100010001".to_owned(),
            current_pnu: "9999922222100010001".to_owned(),
            place_id: None,
            served,
            marker_lon: point.map(|(lon, _)| lon),
            marker_lat: point.map(|(_, lat)| lat),
            attributes: json!({"jimok": "08", "zone": null}).as_object().cloned(),
        }
    }

    #[test]
    fn a_row_without_a_point_says_why_and_its_attributes_name_the_current_pnu() {
        let row = found(true, Some((127.123, 36.123))).row();
        assert_eq!(row["missing_reason"], json!(null));
        assert_eq!(row["lon"], json!(127.123));
        // The code it stands under now, no null attribute.
        assert_eq!(
            row["attributes"],
            json!({"pnu": "9999922222100010001", "jimok": "08"})
        );
        assert_eq!(
            found(true, None).row()["missing_reason"],
            json!("no_marker")
        );
        assert_eq!(
            found(false, None).row()["missing_reason"],
            json!("no_parcel")
        );
    }

    #[test]
    fn only_a_pnu_goes_into_a_statement() {
        assert_eq!(
            constants(["9999911111100010001"]).ok().as_deref(),
            Some("'9999911111100010001'")
        );
        assert!(constants(["1'; DROP TABLE x; --"]).is_err());
    }

    #[test]
    fn a_code_changed_since_stands_on_the_parcel_its_place_holds_now() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(directory.path())?;
        stage.connection().execute_batch(
            "CREATE TEMP TABLE gold_place_id_bridge (unit VARCHAR, scope VARCHAR, place_id VARCHAR, code VARCHAR, \
               valid_from VARCHAR, valid_to VARCHAR, method VARCHAR, release_id VARCHAR, published_at_utc TIMESTAMPTZ, version_seq BIGINT); \
             INSERT INTO gold_place_id_bridge VALUES \
               ('parcel', '99', 'p1', '9999911111100010001', '2090-01-01', '2095-01-01', NULL, 'r1', '2099-01-01', 1), \
               ('parcel', '99', 'p1', '9999922222100010001', '2095-01-01', NULL, NULL, 'r1', '2099-01-01', 1), \
               ('parcel', '99', 'p2', '9999933333100020000', '2091-01-01', NULL, NULL, 'r1', '2099-01-01', 1); \
             CREATE TEMP TABLE wanted AS SELECT unnest(['9999911111100010001', '9999933333100020000', \
               '9999944444100030000']) AS pnu;",
        )?;
        resolve(&stage)?;
        let rows = stage
            .connection()
            .prepare("SELECT pnu, current_pnu, place_id FROM resolved ORDER BY pnu")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<(String, String, Option<String>)>, _>>()?;
        let row = |pnu: &str, current: &str, place: Option<&str>| {
            (pnu.to_owned(), current.to_owned(), place.map(str::to_owned))
        };
        assert_eq!(
            rows,
            [
                row("9999911111100010001", "9999922222100010001", Some("p1")),
                row("9999933333100020000", "9999933333100020000", Some("p2")),
                // No place yet (its region not released): the parcel it names is asked as it is.
                row("9999944444100030000", "9999944444100030000", None),
            ]
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_run_keeps_the_named_parcels_and_writes_only_what_differs() -> TestResult {
        run_in_disposable_database("listing_places", |pool| async move {
            sqlx::migrate!("../../migrations").run(&pool).await?;
            // One listing moved from its first parcel to another while the first is still shown; one names a third.
            sqlx::raw_sql(
                "INSERT INTO listing.listing_version \
                     (listing_id, version, status, updated_at, primary_pnu, contract, attributes) VALUES \
                 ('00000000-0000-7000-8000-000000000001', 1, 'published', now(), '9999911111100010001', 'c', \
                     '{\"visibility\": \"public\"}'), \
                 ('00000000-0000-7000-8000-000000000001', 2, 'draft', now(), '9999911111100010002', 'c', '{}'), \
                 ('00000000-0000-7000-8000-000000000002', 1, 'draft', now(), '9999911111100010003', 'c', '{}'), \
                 ('00000000-0000-7000-8000-000000000002', 2, 'draft', now(), NULL, 'c', '{}')",
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            // The trigger added all three; the one no newest or shown version names leaves.
            assert_eq!(follow_the_listings(&mut conn).await?, (1, 0));
            let pins = Pins { bridge: 1, markers: 2, attributes: 3 };
            let row = |pnu: &str, lon: Option<f64>, reason: Option<&str>| {
                json!({"pnu": pnu, "current_pnu": pnu, "place_id": null, "lon": lon, "lat": lon.map(|_| 36.123),
                       "attributes": {"pnu": pnu}, "missing_reason": reason})
            };
            let rows = vec![
                row("9999911111100010001", Some(127.123), None),
                row("9999911111100010002", None, Some("no_parcel")),
            ];
            assert_eq!(write(&mut conn, &pins, rows.clone()).await?, 2);
            assert_eq!(write(&mut conn, &pins, rows).await?, 0);
            let moved = vec![row("9999911111100010001", Some(127.1235), None)];
            assert_eq!(write(&mut conn, &pins, moved).await?, 1);
            let (lon, pins): (f64, String) = sqlx::query_as(
                "SELECT public.ST_X(point), pins FROM listing.listing_place, listing.listing_place_read \
                 WHERE primary_pnu = '9999911111100010001'",
            )
            .fetch_one(&mut *conn)
            .await?;
            assert!((lon - 127.1235).abs() < 1e-9);
            assert_eq!(pins, "bridge=1;markers=2;attributes=3");
            Ok(())
        })
        .await
    }
}
