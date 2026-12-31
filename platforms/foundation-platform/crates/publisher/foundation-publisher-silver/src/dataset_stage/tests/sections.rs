//! The sections of a document, each by the cases in its folder.
//!
//! A case is `tests/<case>/in/places.csv`, the standing places with the numbers each has had (the first is the one it
//! shows, the last the one it was born under); `tests/<case>/in/<input>.csv`, the rows of an input by the name the
//! folder's SQL reads it under, as its table holds them; `tests/<case>/expect.jsonl`, the rows the section gives, each
//! with its `member` when a place has several; and
//! `tests/<case>/empty.json`, how many places leave each field empty and why, when any does.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use serde_json::{json, Value};

use super::{contract, json_paths, schema_paths, DatasetStage};
use crate::{
    closed_sales::{closes_sql, Closes, Sale, LOT_RULE, READS},
    dataset_folders::sections,
    dataset_stage::{section::wholly_ordered, Definition},
    duckdb_parquet_stage::{duckdb_type, each_json_row, open_engine},
    held_sales::{held_sql, COURT, ONBID},
    input_source::Source,
    kind_versions_stage::{load_region, partial_for_test, read_for_test, spool, sql_dir},
    place_door::{test_codes, test_places, NUMBERS_SOURCE},
    place_id_join::PLACES_SOURCE,
};

const EDITION: &str = "synthetic__parcel-209906";
const SIDO: &str = "99";

/// The rows of a section by their key without the 동: the place, then its member.
type Rows = BTreeMap<String, Value>;

/// What a section's folder gives its tests.
struct Folder {
    /// The table of each input.
    inputs: BTreeMap<String, String>,
    /// The schema of its value.
    value: Value,
    cases: Vec<Case>,
}

/// One state of a section's sources.
#[derive(Default)]
struct Case {
    path: PathBuf,
    /// Each standing place with its numbers.
    places: Vec<(String, Vec<String>)>,
    /// The table and the file of each input that has rows.
    rows: Vec<(String, PathBuf)>,
    /// Whether the inputs hold their rows the other way round.
    turned: bool,
}

impl Folder {
    fn of(section: &str) -> anyhow::Result<Self> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../datasets/parcel")
            .join(section);
        let definition = Definition::read(&fs::read_to_string(path.join("dataset.yaml"))?)?;
        let of_steps = definition.steps.values().flat_map(|step| &step.reads);
        let mut inputs = BTreeMap::new();
        for (name, read) in definition.reads.iter().chain(of_steps) {
            let table = read.table.clone().context("an input is a table")?;
            let held = inputs.insert(name.clone(), table.clone());
            ensure!(
                held.is_none_or(|held| held == table),
                "{section}: {name} is the name of two tables"
            );
        }
        let mut cases = fs::read_dir(path.join("tests"))?
            .map(|entry| Case::of(entry?.path(), &inputs))
            .collect::<anyhow::Result<Vec<_>>>()?;
        cases.sort_by(|one, other| one.path.cmp(&other.path));
        ensure!(!cases.is_empty(), "{section} has no case");
        Ok(Self {
            inputs,
            value: definition.value.context("a section has a value")?,
            cases,
        })
    }
}

impl Case {
    fn of(path: PathBuf, inputs: &BTreeMap<String, String>) -> anyhow::Result<Self> {
        let mut case = Self::default();
        for entry in fs::read_dir(path.join("in"))? {
            let file = entry?.path();
            let name = file.file_stem().and_then(std::ffi::OsStr::to_str);
            let name = name.with_context(|| format!("{} has a name", file.display()))?;
            if name == "places" {
                for line in fs::read_to_string(&file)?.lines().skip(1) {
                    let (place, number) = line.split_once(',').context("a place and its number")?;
                    match case.places.last_mut().filter(|(held, _)| held == place) {
                        Some((_, numbers)) => numbers.push(number.to_owned()),
                        None => case
                            .places
                            .push((place.to_owned(), vec![number.to_owned()])),
                    }
                }
            } else {
                let table = inputs
                    .get(name)
                    .with_context(|| format!("no input is {name}"))?;
                case.rows.push((table.clone(), file));
            }
        }
        case.path = path;
        Ok(case)
    }

    /// The same places without a row of any source.
    fn bare(&self) -> Self {
        Self {
            places: self.places.clone(),
            ..Self::default()
        }
    }

    /// Makes the connection's tables, one of each of `inputs`, with the case's rows. The two of the places are theirs: a
    /// case's rows of them are of places that ended.
    fn put(
        &self,
        connection: &Connection,
        inputs: &BTreeMap<String, String>,
    ) -> anyhow::Result<()> {
        let numbers = self
            .places
            .iter()
            .map(|(_, numbers)| numbers.iter().map(String::as_str).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let places = self
            .places
            .iter()
            .zip(&numbers)
            .map(|((place, _), numbers)| {
                let born = &numbers[numbers.len() - 1][..10];
                (place.as_str(), born, numbers.as_slice())
            })
            .collect::<Vec<_>>();
        connection.execute_batch(&test_places(&places))?;
        let of_places = [PLACES_SOURCE.as_str(), NUMBERS_SOURCE.as_str()];
        for table in inputs
            .values()
            .filter(|table| !of_places.contains(&table.as_str()))
        {
            let columns = contract(table)?
                .columns
                .iter()
                .map(|column| {
                    let kind = match column.logical_type {
                        "array<string>" => Some("VARCHAR[]"),
                        scalar => duckdb_type(scalar),
                    };
                    kind.map(|kind| format!("{} {kind}", column.name))
                        .with_context(|| format!("{} is {}", column.name, column.logical_type))
                })
                .collect::<anyhow::Result<Vec<_>>>()?
                .join(", ");
            let local = table.replace('.', "_");
            connection.execute_batch(&format!("CREATE OR REPLACE TABLE {local} ({columns});"))?;
        }
        let order = if self.turned { "DESC" } else { "ASC" };
        for (table, file) in &self.rows {
            connection
                .execute_batch(&format!(
                    "INSERT INTO {} BY NAME SELECT * EXCLUDE (nth) FROM ( \
                       SELECT *, row_number() OVER () AS nth FROM read_csv('{}', header = true, delim = ',', \
                         quote = '\"', all_varchar = true, allow_quoted_nulls = false)) ORDER BY nth {order};",
                    table.replace('.', "_"),
                    sql_dir(file)?
                ))
                .with_context(|| file.display().to_string())?;
        }
        Ok(())
    }

    /// How many places leave each field empty, by why.
    fn empty(&self) -> anyhow::Result<Value> {
        let file = self.path.join("empty.json");
        let mut empty = json!({"disagrees": {}, "unread": {}});
        if file.exists() {
            let told: BTreeMap<String, Value> = serde_json::from_str(&fs::read_to_string(file)?)?;
            for (why, fields) in told {
                empty[why] = fields;
            }
        }
        Ok(empty)
    }

    fn expected(&self) -> anyhow::Result<Rows> {
        let lines = fs::read_to_string(self.path.join("expect.jsonl"))?;
        lines
            .lines()
            .map(|line| by_key(serde_json::from_str(line)?))
            .collect()
    }
}

fn by_key(mut row: Value) -> anyhow::Result<(String, Value)> {
    let fields = row.as_object_mut().context("a row has fields")?;
    let place = fields.remove("place_id").context("a row is a place's")?;
    let member = fields.remove("member").unwrap_or_else(|| json!(""));
    let key = [place, member].map(|part| part.as_str().unwrap_or_default().to_owned());
    Ok((key.concat(), row))
}

/// The rows `stage` writes of the loaded 시도, each value as its text, and how many places leave each field empty.
fn rows(
    stage: &DatasetStage,
    connection: &Connection,
    whole: bool,
) -> anyhow::Result<(Rows, Value)> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("rows.parquet");
    let written = stage.section_rows(connection, SIDO, whole, &file)?;
    let mut rows = Rows::new();
    each_json_row(
        connection,
        &format!(
            "SELECT substr(key, 11) AS place_id, value, other_source FROM read_parquet('{}')",
            sql_dir(&file)?
        ),
        |row| {
            rows.extend([by_key(serde_json::from_str(&row)?)?]);
            Ok(())
        },
    )?;
    ensure!(
        u64::try_from(rows.len())? == written.rows,
        "{} rows of {} places",
        written.rows,
        rows.len()
    );
    Ok((rows, serde_json::to_value(written.empty)?))
}

/// What a build of `case` from nothing gives.
fn at_once(stage: &DatasetStage, folder: &Folder, case: &Case) -> anyhow::Result<(Rows, Value)> {
    let connection = open_engine(None, None)?;
    case.put(&connection, &folder.inputs)?;
    read_for_test(stage, &connection, EDITION, "")?;
    rows(stage, &connection, true)
}

fn without_nulls(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, inner)| !inner.is_null())
            .map(|(name, inner)| (name.clone(), without_nulls(inner)))
            .collect(),
        Value::Array(items) => items.iter().map(without_nulls).collect(),
        _ => value.clone(),
    }
}

/// A field no case gives is declared for nothing, and one the folder does not declare would come out unnamed.
#[test]
fn a_section_gives_what_its_cases_say_and_the_fields_its_folder_declares() -> anyhow::Result<()> {
    for (name, stage) in sections("parcel")? {
        let folder = Folder::of(name)?;
        let (mut given, mut filled, mut declared) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for case in &folder.cases {
            let (mut rows, empty) = at_once(stage, &folder, case)?;
            assert_eq!(empty, case.empty()?, "{}", case.path.display());
            for row in rows.values_mut() {
                let value = row["value"].as_str().context("a value is text")?;
                row["value"] = serde_json::from_str(value)?;
                json_paths(&row["value"], "value", &mut given);
                json_paths(&without_nulls(&row["value"]), "value", &mut filled);
            }
            assert_eq!(rows, case.expected()?, "{}", case.path.display());
        }
        schema_paths(&folder.value, "value", &mut declared);
        assert_eq!(given, declared, "{name}");
        assert_eq!(
            filled, declared,
            "{name}: a field empty in every case is read from nowhere"
        );
    }
    Ok(())
}

/// What a change leaves wrong stays wrong in every edition after it: a section built once and changed from case to case
/// is, to the letter, the one built at once.
#[test]
fn a_section_changed_from_case_to_case_is_the_one_built_at_once() -> anyhow::Result<()> {
    for (name, stage) in sections("parcel")? {
        let folder = Folder::of(name)?;
        let (first, last) = (&folder.cases[0], &folder.cases[folder.cases.len() - 1]);
        let (nothing, gone) = (first.bare(), last.bare());
        let mut states = vec![&nothing];
        states.extend(&folder.cases);
        states.push(&gone);
        let (mut held, _) = at_once(stage, &folder, &nothing)?;
        for change in states.windows(2) {
            let (before, now) = (change[0], change[1]);
            let connection = open_engine(None, None)?;
            let mut moved = [before, now]
                .into_iter()
                .flat_map(|case| case.rows.iter().map(|(table, _)| table.as_str()))
                .collect::<Vec<_>>();
            if before.places != now.places {
                moved.extend([PLACES_SOURCE.as_str(), NUMBERS_SOURCE.as_str()]);
            }
            partial_for_test(
                stage,
                &connection,
                EDITION,
                &moved,
                &|| before.put(&connection, &folder.inputs),
                &|| now.put(&connection, &folder.inputs),
            )?;
            // As the files' writer does: a row takes away all the key had, its members' too.
            for (key, row) in rows(stage, &connection, false)?.0 {
                held.retain(|other, _| !other.starts_with(&key));
                if !row["value"].is_null() {
                    held.insert(key, row);
                }
            }
            let (built, _) = at_once(stage, &folder, now)?;
            assert_eq!(held, built, "{name}: {}", now.path.display());
        }
        assert!(held.is_empty(), "{name}: {held:?}");
    }
    Ok(())
}

/// The engine meets rows in no order of its own: a value says the same whichever way its rows lie.
#[test]
fn a_section_is_the_same_text_whichever_way_its_rows_lie() -> anyhow::Result<()> {
    assert_eq!(
        wholly_ordered(
            "WITH kept AS (SELECT a, list(b ORDER BY c DESC) AS b FROM t GROUP BY a) \
             SELECT any_value(b), max(b), row_number() OVER (ORDER BY a) FROM kept"
        )?,
        "WITH kept AS (SELECT a, list(b ORDER BY c DESC, b) AS b FROM t GROUP BY a) \
         SELECT any_value(b ORDER BY b), max(b), row_number() OVER (ORDER BY a) FROM kept"
    );
    for (name, stage) in sections("parcel")? {
        let mut folder = Folder::of(name)?;
        for case in std::mem::take(&mut folder.cases) {
            let straight = at_once(stage, &folder, &case)?;
            let turned = Case {
                turned: true,
                ..case
            };
            let given = at_once(stage, &folder, &turned)?;
            assert_eq!(straight, given, "{}", turned.path.display());
        }
    }
    Ok(())
}

/// A sale is closed by its rows and the numbers of its lots, without a document read. So whatever sale a document holds
/// must be one that is found at that place, however the folder places it. A number only another item's list names is of
/// no sale the tables have, and none can close it.
#[test]
fn a_sale_closes_at_every_place_whose_document_holds_it() -> anyhow::Result<()> {
    let sold = [
        ("court_auction", COURT, "court_auction_json"),
        ("public_auction", ONBID, "public_auction_json"),
    ];
    let mut tables = BTreeMap::new();
    for (name, ..) in sold {
        let inputs = Folder::of(name)?.inputs.into_values();
        tables.extend(inputs.map(|table| (table.clone(), table)));
    }
    let at = READS
        .iter()
        .map(|table| table.table_name.as_str())
        .map(|name| (name, name.replace('.', "_")))
        .collect::<HashMap<_, _>>();
    for (name, stage) in sections("parcel")? {
        let Some((_, lane, column)) = sold.iter().find(|(sold, ..)| *sold == name) else {
            continue;
        };
        for case in Folder::of(name)?.cases {
            let connection = open_engine(None, None)?;
            case.put(&connection, &tables)?;
            read_for_test(stage, &connection, EDITION, "")?;
            connection.execute_batch(&format!(
                "{LOT_RULE} CREATE TABLE documents (place_id VARCHAR, {column} VARCHAR);"
            ))?;
            for (place, row) in rows(stage, &connection, true)?.0 {
                let value = row["value"].as_str().context("a value is text")?;
                connection.execute("INSERT INTO documents VALUES (?, ?)", [&*place, value])?;
            }
            let (mut held, mut found, mut closed) =
                (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
            let said = held_sql(lane, "documents").context("a lane of sales")?;
            each_json_row(
                &connection,
                &format!("SELECT * FROM ({said}) WHERE sale IS NOT NULL"),
                |row| {
                    let row: Value = serde_json::from_str(&row)?;
                    let one = |name: &str| row[name].as_str().map(ToOwned::to_owned);
                    held.extend(one("place_id").zip(one("sale")));
                    Ok(())
                },
            )?;
            let sales = held
                .iter()
                .map(|(_, sale)| match sale.split_once('/') {
                    Some((court, case)) => Sale::Court {
                        court: court.to_owned(),
                        case: case.to_owned(),
                    },
                    None => Sale::Onbid {
                        number: sale.clone(),
                    },
                })
                .collect::<Vec<_>>();
            each_json_row(&connection, &closes_sql(&sales, &at)?, |row| {
                let row: Closes = serde_json::from_str(&row)?;
                let sale = row.court_office_code.zip(row.case_no);
                let sale = sale
                    .map(|(court, case)| format!("{court}/{case}"))
                    .or(row.cltr_mng_no);
                if row.shared_files.is_some() {
                    found.extend(sale);
                } else if row.lane.as_deref() == Some(*lane) {
                    closed.extend(row.place_id.zip(sale));
                }
                Ok(())
            })?;
            held.retain(|(_, sale)| found.contains(sale));
            assert!(!held.is_empty(), "{}", case.path.display());
            let missed = held.difference(&closed).collect::<Vec<_>>();
            assert!(missed.is_empty(), "{}: {missed:?}", case.path.display());
        }
    }
    Ok(())
}

/// A source writes a place's row under any number the place has had: one of another 시도, and one under a code its 동 had
/// that the registry does not know.
#[test]
fn the_places_of_one_sido_have_the_rows_a_read_of_the_nation_gives_them() -> anyhow::Result<()> {
    let folder = Folder::of("ownership")?;
    let (_, stage) = sections("parcel")?
        .into_iter()
        .find(|(name, _)| *name == "ownership")
        .context("the ownership section")?;
    let lot = |dong: &str| format!("{dong}100010000");
    let places = [
        ("shown_elsewhere", vec!["9999910100", "9899910100"]),
        ("recoded", vec!["9899910200"]),
        ("born_elsewhere", vec!["9699910300"]),
    ];
    let case = Case {
        places: places
            .map(|(place, dongs)| (place.to_owned(), dongs.into_iter().map(lot).collect()))
            .to_vec(),
        ..Case::default()
    };
    let connection = open_engine(None, None)?;
    case.put(&connection, &folder.inputs)?;
    connection.execute_batch(&test_codes(&[("9899910200", &["9799910200"])]))?;
    let written = ["9999910100", "9799910200", "9699910300"].map(lot);
    let written = format!("{written:?}").replace('"', "'");
    connection.execute_batch(&format!(
        "INSERT INTO silver_land_ownership (pnu, ownership_kind_name) SELECT unnest({written}), '개인';"
    ))?;
    let born = BTreeSet::from(["98".to_owned()]);
    for (of, parts) in [
        (None, ["96", "97", "99"].as_slice()),
        (Some(&born), ["97", "99"].as_slice()),
    ] {
        let dir = tempfile::tempdir()?;
        spool(
            stage,
            &connection,
            &Source::Local,
            EDITION,
            of,
            "",
            dir.path(),
        )?;
        let mut read = fs::read_dir(dir.path().join("owners"))?
            .map(|part| Ok(part?.file_name().to_string_lossy().replace("sido=", "")))
            .collect::<anyhow::Result<Vec<_>>>()?;
        read.sort();
        assert_eq!(read, parts);
        load_region(stage, &connection, dir.path(), "", "98")?;
        let owned: String = connection.query_row(
            "SELECT string_agg(place_id, ' ' ORDER BY place_id) FROM owners",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(owned, "recoded shown_elsewhere", "{of:?}");
    }
    Ok(())
}

const DEFINITION: &str = "\
title: 소유구분
file: daily
reads:
  owners:
    table: silver.land_ownership
    columns: [ownership_kind_name]
value: {type: array, items: {type: string}}
";

#[test]
fn a_folder_is_a_section_by_its_title_file_and_value_and_has_nothing_of_a_table() {
    let of = |definition: &str| {
        let sql =
            "SELECT place_id, list(ownership_kind_name) AS value FROM owners GROUP BY place_id";
        DatasetStage::of(definition, &[("document.sql", sql)])
    };
    assert!(of(DEFINITION).is_ok(), "{:?}", of(DEFINITION));
    for (from, to) in [
        ("title: 소유구분\n", ""),
        ("file: daily\n", ""),
        ("file: daily", "file: weekly"),
        ("title:", "table: gold.parcel_ownership\ntitle:"),
        ("title:", "key: [place_id]\ntitle:"),
        ("title:", "split: whole\ntitle:"),
        ("title:", "renumbering_reissues: [base_year_month]\ntitle:"),
        ("title:", "other_sources: [ledgers]\ntitle:"),
        ("type: array", "type: list"),
    ] {
        assert!(DEFINITION.contains(from), "{from}");
        assert!(of(&DEFINITION.replacen(from, to, 1)).is_err(), "{to}");
    }
    let table = format!("{}every_parcel: true\n", super::DEFINITION);
    assert!(of(&table).is_err(), "a table says nothing of every lot");
}

/// The section of one row a place owners are told of, whose SQL gives `columns`, with its rows loaded.
fn read_by(
    definition: &str,
    connection: &Connection,
    columns: &str,
) -> anyhow::Result<DatasetStage> {
    let sql = format!("SELECT place_id, {columns} FROM owners GROUP BY place_id");
    // A folder's SQL is the binary's: this one is kept for as long.
    let stage = DatasetStage::of(definition, &[("document.sql", &*sql.leak())])?;
    read_for_test(&stage, connection, EDITION, "")?;
    Ok(stage)
}

/// A lot whose owner two rows tell of.
fn owned_by_two() -> anyhow::Result<Connection> {
    let connection = open_engine(None, None)?;
    let case = Case {
        places: vec![("owned".to_owned(), vec!["9999910100100010000".to_owned()])],
        ..Case::default()
    };
    let inputs = BTreeMap::from([("owners".to_owned(), "silver.land_ownership".to_owned())]);
    case.put(&connection, &inputs)?;
    connection.execute_batch(
        "INSERT INTO silver_land_ownership (pnu, ownership_kind_name) VALUES \
           ('9999910100100010000', '개인'), ('9999910100100010000', '법인');",
    )?;
    Ok(connection)
}

/// A row no reader could take stops the section before any is written; one that says nothing is none.
#[test]
fn two_values_of_a_place_and_one_the_schema_does_not_say_are_refused() -> anyhow::Result<()> {
    let connection = owned_by_two()?;
    for (value, told) in [
        (
            "list(ownership_kind_name)",
            Ok(json!(["[\"개인\",\"법인\"]"])),
        ),
        ("[]::VARCHAR[]", Ok(json!([]))),
        ("NULL::VARCHAR[]", Ok(json!([]))),
        ("[count(*)]", Err("not what its folder says")),
        (
            "unnest([['개인'], ['법인']])",
            Err("1 values more than places"),
        ),
        (
            "unnest(['1', '1']) AS member, unnest([['개인'], ['법인']])",
            Err("1 values more than places"),
        ),
    ] {
        let stage = read_by(DEFINITION, &connection, &format!("{value} AS value"))?;
        match (rows(&stage, &connection, true), told) {
            (Ok((rows, _)), Ok(told)) => {
                let values: Vec<_> = rows.values().map(|row| &row["value"]).collect();
                assert_eq!(json!(values), told, "{value}");
            }
            (Err(error), Err(why)) => {
                let said = format!("{error:#}");
                assert!(said.contains(why), "{value}: {said}");
            }
            (given, _) => anyhow::bail!("{value}: {given:?}"),
        }
    }
    Ok(())
}

/// A document may be of less than a place. Of a changed place a row lies under its own key before its members', whoever
/// they are now: what a member that is gone had goes with it.
#[test]
fn a_place_has_a_value_for_each_of_its_members() -> anyhow::Result<()> {
    let connection = owned_by_two()?;
    connection.execute_batch(
        "CREATE TABLE targets AS SELECT 'owned' AS place_id, '9999910100' AS place_unit;",
    )?;
    let [one, other] = ["[\"개인\"]", "[\"법인\"]"];
    for (members, whole, changed) in [
        (
            "'1', '2'",
            json!({"owned1": one, "owned2": other}),
            json!({"owned": null, "owned1": one, "owned2": other}),
        ),
        (
            "NULL, '2'",
            json!({"owned": one, "owned2": other}),
            json!({"owned": one, "owned2": other}),
        ),
    ] {
        let columns =
            format!("unnest([{members}]) AS member, unnest([['개인'], ['법인']]) AS value");
        for (is_whole, told) in [(true, whole), (false, changed)] {
            let stage = read_by(DEFINITION, &connection, &columns)?;
            let given = rows(&stage, &connection, is_whole)?.0.into_iter();
            let given: BTreeMap<_, _> = given
                .map(|(key, row)| (key, row["value"].clone()))
                .collect();
            assert_eq!(json!(given), told, "{members}");
        }
    }
    Ok(())
}

/// A customer reads "not known" of a field left empty whatever the reason: how many there are, and why, is told apart.
#[test]
fn a_field_left_empty_is_counted_by_its_name_and_a_row_of_nothing_else_is_no_value(
) -> anyhow::Result<()> {
    let connection = owned_by_two()?;
    let definition = DEFINITION.replace(
        "{type: array, items: {type: string}}",
        "{type: object, properties: {people: {type: integer}, \
          kinds: {type: [array, 'null'], items: {type: object, properties: {name: {type: string}}}}}}",
    );
    for (columns, rows_told, told) in [
        (
            "count(*) AS people, NULL::VARCHAR AS kinds, ['kinds.name', NULL] AS disagrees",
            1,
            Ok(json!({"disagrees": {"kinds.name": 1}, "unread": {}})),
        ),
        (
            "NULL::INTEGER AS people, ['people', 'people'] AS unread, ['kinds'] AS disagrees",
            0,
            Ok(json!({"disagrees": {"kinds": 1}, "unread": {"people": 1}})),
        ),
        (
            "NULL::INTEGER AS people, [NULL]::VARCHAR[] AS unread",
            0,
            Ok(json!({"disagrees": {}, "unread": {}})),
        ),
        (
            "count(*) AS people, ['name'] AS disagrees",
            0,
            Err("its disagrees names name, no field of its value"),
        ),
    ] {
        let stage = read_by(&definition, &connection, columns)?;
        match (rows(&stage, &connection, true), told) {
            (Ok((rows, empty)), Ok(told)) => {
                assert_eq!((rows.len(), empty), (rows_told, told), "{columns}");
            }
            (Err(error), Err(why)) => {
                let said = format!("{error:#}");
                assert!(said.contains(why), "{columns}: {said}");
            }
            (given, _) => anyhow::bail!("{columns}: {given:?}"),
        }
    }
    Ok(())
}
