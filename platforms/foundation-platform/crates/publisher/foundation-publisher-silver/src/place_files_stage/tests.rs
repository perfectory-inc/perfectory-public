//! A release of a few lands, and the rows of the files the data API finds them by.

use duckdb::params;
use serde_json::{json, Value};
use tempfile::TempDir;

use super::*;
use crate::duckdb_parquet_stage::create_contract_table;
use crate::kind_versions_stage::contract;

/// The region of the registry a land is of, and its place id.
type Land = (&'static str, &'static str);

const A: Land = ("99", "0a000000-0000-5000-8000-000000000001");
const B: Land = ("99", "b0000000-0000-5000-8000-000000000002");
const C: Land = ("99", "0c000000-0000-5000-8000-000000000003");
const D: Land = ("98", "d0000000-0000-5000-8000-000000000004");
const E: Land = ("99", "e0000000-0000-5000-8000-000000000005");

/// The one 동 of a 시도 here.
fn town(sido: &str) -> String {
    format!("{sido}99910100")
}

/// The number of a lot of that 동.
fn pnu(sido: &str, lot: u32) -> String {
    format!("{}1{lot:04}0000", town(sido))
}

fn key(sido: &str, land: Land) -> String {
    format!("{}{}", town(sido), land.1)
}

/// The tables of a release, and where the files of a run go.
struct Release {
    connection: Connection,
    dir: TempDir,
}

impl Release {
    fn new() -> anyhow::Result<Self> {
        let connection = Connection::open_in_memory()?;
        for table in SOURCES.into_iter().chain([NAMES_SOURCE]) {
            let name = table.as_str().replace('.', "_");
            create_contract_table(&connection, contract(table.as_str())?, &name)?;
        }
        let dir = tempfile::tempdir()?;
        Ok(Self { connection, dir })
    }

    /// What the registry says of `land` from `version` on: its number today, the land it was merged into or, of one that
    /// ended, the land that stands there now.
    fn registry(
        &self,
        version: i64,
        (scope, id): Land,
        status: &str,
        [code, redirect_to, now_at]: [Option<&str>; 3],
    ) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_place_id_registry BY NAME SELECT ? AS version_seq, 'parcel' AS unit, ? AS scope, \
             ? AS place_id, ? AS status, ? AS current_code, ? AS redirect_to, ? AS now_at",
            params![version, scope, id, status, code, redirect_to, now_at],
        )?;
        Ok(())
    }

    /// A number `land` has had since a day, or up to one.
    fn line(
        &self,
        version: i64,
        (scope, id): Land,
        code: &str,
        [from, until]: [Option<&str>; 2],
    ) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_place_id_bridge BY NAME SELECT ? AS version_seq, 'parcel' AS unit, ? AS scope, \
             ? AS place_id, ? AS code, coalesce(?, '') AS valid_from, ? AS valid_to",
            params![version, scope, id, code, from, until],
        )?;
        Ok(())
    }

    /// The marker of the lot `code`, which is `land`, born in the 동 of `sido`.
    fn point(
        &self,
        version: i64,
        land: Land,
        code: &str,
        sido: &str,
        lon: f64,
    ) -> anyhow::Result<()> {
        self.connection.execute(
            "INSERT INTO gold_parcel_marker BY NAME SELECT ? AS version_seq, ? AS pnu, ? AS place_id, ? AS place_unit, \
             ? AS marker_lon, 36.1234564::DOUBLE AS marker_lat",
            params![version, code, land.1, town(sido), lon],
        )?;
        Ok(())
    }

    /// A land that has stood on one lot since the first day.
    fn stands(&self, version: i64, land: Land, lot: u32) -> anyhow::Result<()> {
        let code = pnu(land.0, lot);
        self.registry(version, land, "current", [Some(&code), None, None])?;
        self.line(version, land, &code, [Some("2090-01-01"), None])?;
        self.point(version, land, &code, land.0, 127.123)
    }

    fn write(&self, regions: &[&str], said: &Said) -> anyhow::Result<PlaceFiles> {
        let regions: Vec<String> = regions.iter().map(|region| (*region).to_owned()).collect();
        let dir = tempfile::tempdir_in(self.dir.path())?.keep();
        write(&self.connection, &Source::Local, &regions, said, &dir)
    }

    /// The rows of a file in their order.
    fn rows(&self, path: &Path) -> anyhow::Result<Vec<Value>> {
        let rows = format!(
            "SELECT to_json(t)::VARCHAR FROM read_parquet('{}') t",
            sql_dir(path)?
        );
        self.connection
            .prepare(&rows)?
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|row| Ok(serde_json::from_str(&row?)?))
            .collect()
    }

    /// The key of each row of the places of `sido`, and what it says.
    fn places(&self, files: &PlaceFiles, sido: &str) -> anyhow::Result<Vec<(String, Value)>> {
        let said = |row: &Value| -> anyhow::Result<_> {
            assert_eq!(row["other_source"], false);
            let value = row["value"]
                .as_str()
                .map_or(Ok(Value::Null), serde_json::from_str::<Value>)?;
            Ok((row["key"].as_str().unwrap_or_default().to_owned(), value))
        };
        self.rows(&files.places[sido].path)?
            .iter()
            .map(said)
            .collect()
    }
}

#[test]
fn a_land_is_found_by_its_number_and_by_its_id() -> anyhow::Result<()> {
    let release = Release::new()?;
    let code = pnu("99", 1);
    release.registry(1, A, "current", [Some(&code), None, None])?;
    release.line(1, A, &code, [Some("2090-01-01"), None])?;
    release.point(1, A, &code, "99", 127.123_456_7)?;
    // One of another kind is no land.
    release.connection.execute_batch(
        "INSERT INTO gold_place_id_registry BY NAME SELECT * REPLACE ('admin' AS unit, 'x' AS place_id) FROM gold_place_id_registry",
    )?;
    let files = release.write(&["99"], &Said::default())?;

    let place = json!({
        "place_id": A.1, "status": "standing", "pnu": code,
        "numbers": [{ "pnu": code, "from": "2090-01-01", "until": null }],
        "lon": 127.123_457, "lat": 36.123_456, "now_at": null,
    });
    assert_eq!(release.places(&files, "99")?, [(key("99", A), place)]);
    let number = json!({
        "key": code, "born_in": town("99"), "place_id": A.1, "pnu": "", "status": "standing", "now_at": "",
    });
    assert_eq!(release.rows(&files.numbers["99"].path)?, [number]);
    let id = json!({ "key": A.1, "born_in": town("99"), "place_id": "" });
    assert_eq!(release.rows(&files.ids["0"].path)?, [id]);
    assert_eq!((files.numbers["99"].count, files.ids["0"].count), (1, 1));
    assert_eq!((files.numbers.len(), files.ids.len()), (1, 16));
    assert_eq!(files.unborn, 0);
    Ok(())
}

/// The registry keeps a land under the 시도 of its first record. One first seen after its 동 took another code, on a map
/// that still had the former one, has had both from the same day, and was born in the lower.
#[test]
fn a_land_lies_where_it_was_born_and_answers_to_every_number_it_had() -> anyhow::Result<()> {
    let release = Release::new()?;
    let (former, now, unknown) = (pnu("98", 1), pnu("99", 1), pnu("97", 1));
    release.registry(1, A, "current", [Some(&now), None, None])?;
    release.line(1, A, &unknown, [None, Some("2080-01-01")])?;
    release.line(1, A, &former, [Some("2090-01-01"), Some("2095-01-01")])?;
    release.line(1, A, &now, [Some("2090-01-01"), None])?;
    release.stands(1, B, 2)?;
    // Numbered again under a lower code, it is where it was first.
    let (first, again) = (pnu("99", 3), pnu("96", 3));
    release.registry(1, C, "current", [Some(&again), None, None])?;
    release.line(1, C, &first, [Some("2090-01-01"), Some("2095-01-01")])?;
    release.line(1, C, &again, [Some("2095-01-01"), None])?;
    let files = release.write(&["99"], &Said::default())?;

    let [(at, place)] = &release.places(&files, "98")?[..] else {
        anyhow::bail!("one land was born there");
    };
    assert_eq!(*at, key("98", A));
    assert_eq!(
        place["numbers"],
        json!([
            { "pnu": now, "from": "2090-01-01", "until": null },
            { "pnu": former, "from": "2090-01-01", "until": "2095-01-01" },
            { "pnu": unknown, "from": null, "until": "2080-01-01" },
        ])
    );
    let places = release.places(&files, "99")?;
    let here: Vec<&str> = places.iter().map(|(at, _)| at.as_str()).collect();
    assert_eq!(here, [key("99", C), key("99", B)]);
    for (sido, number, shown) in [("97", &unknown, &now), ("98", &former, &now)] {
        let row = json!({
            "key": number, "born_in": town("98"), "place_id": A.1, "pnu": shown, "status": "standing", "now_at": "",
        });
        assert_eq!(release.rows(&files.numbers[sido].path)?, [row]);
    }
    assert_eq!(files.numbers["99"].count, 3);
    assert_eq!(
        release.rows(&files.ids["0"].path)?[0]["born_in"],
        town("98")
    );
    Ok(())
}

#[test]
fn a_land_that_ended_says_which_stands_there_now() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, B, 2)?;
    for (land, lot, now_at) in [(A, 1, Some(B.1)), (C, 3, None)] {
        let code = pnu("99", lot);
        release.registry(1, land, "historic", [None, None, now_at])?;
        release.line(1, land, &code, [Some("2090-01-01"), Some("2095-01-01")])?;
        // The markers may be older than the release.
        release.point(1, land, &code, "99", 127.123)?;
    }
    let files = release.write(&["99"], &Said::default())?;

    let ended = |land: Land, lot: u32, now_at: Option<&str>| {
        let code = pnu("99", lot);
        let place = json!({
            "place_id": land.1, "status": "ended", "pnu": code,
            "numbers": [{ "pnu": code, "from": "2090-01-01", "until": "2095-01-01" }],
            "lon": null, "lat": null, "now_at": now_at,
        });
        let number = json!({
            "key": code, "born_in": town("99"), "place_id": land.1, "pnu": "", "status": "ended",
            "now_at": now_at.unwrap_or_default(),
        });
        ((key("99", land), place), number)
    };
    let (places, numbers) = (
        release.places(&files, "99")?,
        release.rows(&files.numbers["99"].path)?,
    );
    let (a, c) = (ended(A, 1, Some(B.1)), ended(C, 3, None));
    assert_eq!([&places[0], &places[1]], [&a.0, &c.0]);
    assert_eq!([&numbers[0], &numbers[2]], [&a.1, &c.1]);
    assert_eq!(files.places["99"].standing, 1);
    Ok(())
}

#[test]
fn a_land_that_was_merged_answers_as_the_one_it_went_into() -> anyhow::Result<()> {
    let release = Release::new()?;
    let (former, now) = (pnu("99", 1), pnu("98", 4));
    release.stands(1, D, 4)?;
    release.registry(1, A, "redirected", [None, Some(D.1), None])?;
    release.line(1, A, &former, [Some("2090-01-01"), Some("2095-01-01")])?;
    let files = release.write(&["98", "99"], &Said::default())?;

    assert_eq!(
        release.places(&files, "99")?,
        [(key("99", A), Value::Null)],
        "it has no document of its own"
    );
    let number = json!({
        "key": former, "born_in": town("98"), "place_id": D.1, "pnu": now, "status": "standing", "now_at": "",
    });
    assert_eq!(release.rows(&files.numbers["99"].path)?, [number]);
    let id = json!({ "key": A.1, "born_in": town("98"), "place_id": D.1 });
    assert_eq!(release.rows(&files.ids["0"].path)?, [id]);

    let refused = release.write(&["99"], &Said::default());
    let refused = refused
        .err()
        .context("the land it went into was not read")?;
    assert!(
        format!("{refused:#}").contains("1 lands were merged"),
        "{refused:#}"
    );
    // One that went into a merged land would lead to no document.
    release.registry(1, C, "redirected", [None, Some(A.1), None])?;
    release.line(
        1,
        C,
        &pnu("99", 3),
        [Some("2090-01-01"), Some("2095-01-01")],
    )?;
    let refused = release.write(&["98", "99"], &Said::default());
    assert!(refused.is_err(), "it was merged twice");
    Ok(())
}

/// A split gives the number to one of its lots, and a lot may be numbered again.
#[test]
fn a_number_given_again_is_the_newer_lands() -> anyhow::Result<()> {
    let release = Release::new()?;
    let (again, now) = (pnu("99", 1), pnu("99", 9));
    release.registry(1, A, "current", [Some(&now), None, None])?;
    release.line(1, A, &again, [Some("2090-01-01"), Some("2095-01-01")])?;
    release.line(1, A, &now, [Some("2095-01-01"), None])?;
    release.registry(1, B, "current", [Some(&again), None, None])?;
    release.line(1, B, &again, [Some("2095-01-01"), None])?;
    let files = release.write(&["99"], &Said::default())?;

    let numbers = release.rows(&files.numbers["99"].path)?;
    let found: Vec<_> = numbers
        .iter()
        .map(|row| (&row["key"], &row["place_id"]))
        .collect();
    assert_eq!(
        found,
        [(&json!(again), &json!(B.1)), (&json!(now), &json!(A.1))]
    );
    Ok(())
}

#[test]
fn a_land_no_day_is_known_of_is_counted_and_left_out() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, B, 2)?;
    release.registry(1, A, "current", [Some(&pnu("99", 1)), None, None])?;
    release.line(1, A, &pnu("99", 1), [None, None])?;
    release.registry(1, C, "historic", [None, None, None])?;
    let files = release.write(&["99"], &Said::default())?;

    assert_eq!(files.unborn, 2);
    assert_eq!(files.numbers["99"].count, 1);
    assert_eq!(files.places["99"].given, 1);
    assert_eq!(files.ids["0"].count, 0);
    Ok(())
}

/// What was looked for and is not there is said too: a run after this one need not look again.
#[test]
fn a_region_without_a_birth_and_a_start_of_numbers_no_land_has_any_more_are_said(
) -> anyhow::Result<()> {
    let release = Release::new()?;
    // The first lands read are there, so no file without a row is left beside them.
    release.stands(1, ("98", C.1), 4)?;
    release.registry(1, A, "current", [Some(&pnu("98", 1)), None, None])?;
    release.line(1, A, &pnu("98", 1), [Some("2090-01-01"), None])?;
    let said = Said {
        numbers: ["97", "99"].map(str::to_owned).into(),
        ..Said::default()
    };
    let files = release.write(&["98", "99"], &said)?;

    assert_eq!((files.places["98"].given, files.places["99"].given), (2, 0));
    assert!(release.places(&files, "99")?.is_empty());
    let counts: Vec<_> = files
        .numbers
        .iter()
        .map(|(start, rows)| (start.as_str(), rows.count))
        .collect();
    assert_eq!(counts, [("97", 0), ("98", 2), ("99", 0)]);
    assert_eq!(
        release.rows(&files.numbers["99"].path)?,
        Vec::<Value>::new()
    );
    Ok(())
}

/// Read alone, the lands of some regions are all that were born there only when no number is given across: the day a
/// number is from may be where a land was born, one of no known day never is.
#[test]
fn numbers_across_regions_tie_their_lands_together() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, A, 1)?;
    release.stands(1, D, 4)?;
    release.line(1, A, &pnu("97", 1), [None, Some("2080-01-01")])?;
    let tied = |regions: &[&str]| {
        let regions: Vec<String> = regions.iter().map(|region| (*region).to_owned()).collect();
        tied(&release.connection, &Source::Local, &regions)
    };
    assert_eq!((tied(&["99"])?, tied(&["98"])?), (0, 0));
    release.line(1, D, &pnu("99", 5), [Some("2090-01-01"), None])?;
    assert_eq!((tied(&["99"])?, tied(&["98"])?), (1, 1));
    assert_eq!(tied(&["98", "99"])?, 0);
    Ok(())
}

#[test]
fn a_standing_land_without_a_point_is_counted() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, A, 1)?;
    for (land, lot) in [(B, 2), (C, 3)] {
        let code = pnu("99", lot);
        release.registry(1, land, "current", [Some(&code), None, None])?;
        release.line(1, land, &code, [Some("2090-01-01"), None])?;
    }
    // Its marker is there, and its point is not worked out.
    release.connection.execute_batch(&format!(
        "INSERT INTO gold_parcel_marker BY NAME SELECT 1 AS version_seq, '{}' AS pnu, '{}' AS place_id, '{}' AS place_unit",
        pnu("99", 2), B.1, town("99")
    ))?;
    let files = release.write(&["99"], &Said::default())?;
    let places = &files.places["99"];
    assert_eq!((places.given, places.standing, places.unplaced), (3, 3, 2));
    Ok(())
}

/// Of a 시도 whose documents say where its lands are, those are given of which something was written since, with the file
/// of every number and of every id: these are rewritten where they differ.
#[test]
fn of_what_is_said_already_only_what_changed_is_given() -> anyhow::Result<()> {
    let release = Release::new()?;
    for (land, lot) in [(A, 1), (B, 2), (C, 3), (D, 4), (E, 5)] {
        release.stands(1, land, lot)?;
    }
    let said = Said {
        sidos: ["98", "99"].map(str::to_owned).into(),
        versions: SOURCES.map(|table| (table.as_str().to_owned(), 1)).into(),
        ..Said::default()
    };
    let files = release.write(&["98", "99"], &said)?;
    for (sido, standing) in [("98", 1), ("99", 4)] {
        let places = &files.places[sido];
        assert_eq!(
            (places.given, places.gone, places.standing),
            (0, 0, standing)
        );
        assert_eq!(release.rows(&places.path)?, Vec::<Value>::new());
    }
    assert_eq!(
        (files.numbers["98"].count, files.numbers["99"].count),
        (1, 4)
    );

    // A's point moves; B is found to have had an older number on its first day; the edition C is of is taken back; E is
    // said again as it was.
    release.point(2, A, &pnu("99", 1), "99", 127.1239)?;
    release.line(
        2,
        B,
        &pnu("98", 2),
        [Some("2090-01-01"), Some("2090-01-02")],
    )?;
    release.registry(2, E, "current", [Some(&pnu("99", 5)), None, None])?;
    let removed = |table: lakehouse_domain::TableName| -> anyhow::Result<String> {
        let contract = contract(table.as_str())?;
        let column =
            crate::silver_changes::removal_column(contract).context("it keeps no removal")?;
        let name = table.as_str().replace('.', "_");
        Ok(format!(
            "INSERT INTO {name} BY NAME SELECT * REPLACE (2 AS version_seq, '{}' AS {column}) FROM {name} WHERE place_id = '{}';",
            crate::silver_changes::REMOVED, C.1
        ))
    };
    release.connection.execute_batch(&removed(PLACES_SOURCE)?)?;
    release.connection.execute_batch(&removed(BRIDGE_SOURCE)?)?;
    let files = release.write(&["98", "99"], &said)?;

    let places = release.places(&files, "99")?;
    let given: Vec<_> = places
        .iter()
        .map(|(key, value)| (key.as_str(), value["lon"].as_f64()))
        .collect();
    assert_eq!(
        given,
        [
            (key("99", A).as_str(), Some(127.1239)),
            (key("99", C).as_str(), None),
            (key("99", B).as_str(), None),
            (key("99", E).as_str(), Some(127.123)),
        ],
        "each once, one that changed where it lies too"
    );
    assert_eq!(places[1].1, Value::Null, "it is no land any more");
    assert_eq!(places[2].1, Value::Null, "it lies elsewhere now");
    assert_eq!((files.places["99"].given, files.places["99"].gone), (2, 2));
    assert_eq!(release.places(&files, "98")?[0].0, key("98", B));
    assert_eq!((files.places["98"].given, files.places["98"].gone), (1, 0));
    // A 시도 whose documents do not say it yet is given whole beside them.
    let one = Said {
        sidos: ["98".to_owned()].into(),
        ..said
    };
    let files = release.write(&["98", "99"], &one)?;
    assert_eq!((files.places["98"].given, files.places["99"].given), (1, 2));
    assert_eq!(
        files.places["99"].gone, 0,
        "nothing lies there yet to take away"
    );
    Ok(())
}

/// The number of a land follows its 동 to another code when the registry is released; until then the land is shown under
/// one that is no more, which had a name too.
#[test]
fn a_standing_land_of_a_town_without_a_name_is_counted() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, A, 1)?;
    release.stands(1, D, 4)?;
    release.registry(1, B, "historic", [Some(&pnu("97", 2)), None, None])?;
    let named = |edition: &str, code: &str, name: &str, status: &str| -> anyhow::Result<()> {
        release.connection.execute(
            "INSERT INTO silver_legal_dong_code BY NAME SELECT CAST(? AS DATE) AS snapshot_date, ? AS region_cd, \
             ? AS full_name, ? AS status",
            params![edition, code, name, status],
        )?;
        Ok(())
    };
    named("2090-01-01", &town("98"), "가상시 나동", "존재")?;
    named("2090-02-01", &town("99"), "가상시 가동", "폐지")?;
    named("2090-02-01", &town("98"), " ", "존재")?;
    let found = nameless(&release.connection, &Source::Local)?;
    assert_eq!(found, BTreeMap::from([(town("98"), 1)]));
    Ok(())
}

/// A land goes by the number it has today, which may begin with another 시도 than the one that keeps it.
#[test]
fn standing_lands_are_counted_by_the_numbers_they_go_by_today() -> anyhow::Result<()> {
    let release = Release::new()?;
    release.stands(1, A, 1)?;
    release.stands(1, D, 4)?;
    release.registry(1, C, "current", [Some(&pnu("97", 3)), None, None])?;
    release.registry(1, B, "historic", [Some(&pnu("98", 2)), None, None])?;
    let found = standing(&release.connection, &Source::Local)?;
    let one = ["97", "98", "99"].map(|sido| (sido.to_owned(), 1));
    assert_eq!(found, BTreeMap::from(one));
    Ok(())
}
