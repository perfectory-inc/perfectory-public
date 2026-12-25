//! The served complex boundaries' rules on synthetic inputs (made-up ids and codes): the fold of applied
//! edits over the official boundaries, the stamps outside the digest, and the code check.

use duckdb::Connection;

use super::*;

/// (id, code, checksum) of the current official boundaries, each of no known level.
type Complex<'a> = (&'a str, &'a str, &'a str);
/// (`change_seq`, `feature_id`, op, properties, checksum, base checksum).
type Edit<'a> = (i64, &'a str, &'a str, &'a str, &'a str, &'a str);

const WKB: &str = "'\\x01'::BLOB";

fn loaded(complexes: &[Complex<'_>], edits: &[Edit<'_>]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let source = complexes
        .iter()
        .map(|(id, code, checksum)| {
            format!("('{id}', '{code}', {WKB}, 5186, '{checksum}', 'file-1')")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let ledger = edits
        .iter()
        .map(|(seq, feature, op, properties, checksum, base)| {
            let geometry = if *op == "upsert" { WKB } else { "NULL" };
            format!(
                "({seq}, '{feature}', '{op}', {geometry}, 5186, {checksum}, '{properties}', '7', {base})"
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let ledger = if ledger.is_empty() {
        String::new()
    } else {
        format!("INSERT INTO edit_ledger VALUES {ledger};")
    };
    connection.execute_batch(&format!(
        "CREATE TABLE complex_source (complex_id VARCHAR, official_complex_code VARCHAR, \
           geometry_wkb BLOB, geometry_srid INTEGER, geometry_checksum_sha256 VARCHAR, \
           source_snapshot_id VARCHAR, hierarchy_level INTEGER); \
         INSERT INTO complex_source (complex_id, official_complex_code, geometry_wkb, geometry_srid, \
           geometry_checksum_sha256, source_snapshot_id) VALUES {source}; \
         CREATE VIEW fold_source AS SELECT complex_id AS feature_id, geometry_checksum_sha256 \
           FROM complex_source; \
         CREATE TABLE edit_ledger (change_seq BIGINT, feature_id VARCHAR, op VARCHAR, geometry_wkb BLOB, \
           geometry_srid INTEGER, geometry_checksum_sha256 VARCHAR, properties_json VARCHAR, \
           base_source_snapshot_id VARCHAR, base_geometry_checksum_sha256 VARCHAR); \
         {ledger}"
    ))?;
    Ok(connection)
}

fn served(connection: &Connection) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut statement = connection
        .prepare("SELECT complex_id, official_complex_code, origin FROM built ORDER BY 1")?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

fn breaches(connection: &Connection) -> anyhow::Result<Vec<&'static str>> {
    let mut broken = Vec::new();
    for check in result_checks() {
        let count: i64 = connection.query_row(&check.sql, [], |row| row.get(0))?;
        if count > 0 {
            broken.push(check.name);
        }
    }
    Ok(broken)
}

const COMPLEXES: [Complex<'static>; 2] = [("c1", "K-1", "aa"), ("c2", "K-2", "bb")];

#[test]
fn the_official_boundaries_serve_every_applied_edit_and_no_stale_one() -> anyhow::Result<()> {
    let connection = loaded(
        &COMPLEXES,
        &[
            (
                1,
                "c3",
                "upsert",
                r#"{"official_complex_code":"K-3"}"#,
                "'cc'",
                "NULL",
            ),
            (
                2,
                "c1",
                "upsert",
                r#"{"official_complex_code":"K-1"}"#,
                "'dd'",
                "'aa'",
            ),
            (3, "c2", "delete", "{}", "NULL", "'stale'"),
        ],
    )?;
    assert_eq!(build(&connection, 11, "2099-01-02T03:04:05Z")?, 3);
    assert_eq!(
        served(&connection)?,
        vec![
            ("c1".to_owned(), "K-1".to_owned(), "edit".to_owned()),
            ("c2".to_owned(), "K-2".to_owned(), "source".to_owned()),
            ("c3".to_owned(), "K-3".to_owned(), "edit".to_owned()),
        ]
    );
    let (through, silver): (i64, String) = connection.query_row(
        "SELECT max(edits_through_change_seq), max(silver_iceberg_snapshot_id) FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!((through, silver.as_str()), (3, "11"));
    assert_eq!(breaches(&connection)?, Vec::<&str>::new());
    Ok(())
}

#[test]
fn the_digest_follows_the_content_not_the_stamps() -> anyhow::Result<()> {
    let digests = |published: &str, silver: i64| -> anyhow::Result<Vec<String>> {
        let connection = loaded(&COMPLEXES, &[])?;
        build(&connection, silver, published)?;
        let mut statement = connection.prepare("SELECT row_digest FROM built ORDER BY 1")?;
        let rows = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    };
    assert_eq!(
        digests("2099-01-02T03:04:05Z", 11)?,
        digests("2099-02-03T04:05:06Z", 12)?
    );
    Ok(())
}

#[test]
fn an_edit_that_gives_two_complexes_one_code_is_refused() -> anyhow::Result<()> {
    let connection = loaded(
        &COMPLEXES,
        &[(
            1,
            "c3",
            "upsert",
            r#"{"official_complex_code":"K-1"}"#,
            "'cc'",
            "NULL",
        )],
    )?;
    build(&connection, 11, "2099-01-02T03:04:05Z")?;
    assert_eq!(breaches(&connection)?, vec!["complex_code_served_twice"]);
    Ok(())
}

#[test]
fn a_part_is_served_with_its_level_and_an_edited_one_too() -> anyhow::Result<()> {
    let connection = loaded(
        &COMPLEXES,
        &[(
            1,
            "c2",
            "upsert",
            r#"{"official_complex_code":"K-2"}"#,
            "'dd'",
            "'bb'",
        )],
    )?;
    connection.execute_batch(
        "UPDATE complex_source SET hierarchy_level = 0 WHERE complex_id = 'c1'; \
         UPDATE complex_source SET hierarchy_level = 1 WHERE complex_id = 'c2';",
    )?;
    assert_eq!(build(&connection, 11, "2099-01-02T03:04:05Z")?, 2);
    let levels: String = connection.query_row(
        "SELECT string_agg(complex_id || ' ' || origin || ' ' || hierarchy_level, ', ' ORDER BY complex_id) \
         FROM built",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(levels, "c1 source 0, c2 edit 1");
    Ok(())
}

#[test]
fn an_applied_upsert_without_the_code_is_refused() -> anyhow::Result<()> {
    let connection = loaded(&COMPLEXES, &[(1, "c3", "upsert", "{}", "'cc'", "NULL")])?;
    assert!(build(&connection, 11, "2099-01-02T03:04:05Z").is_err());
    Ok(())
}
