//! The served administrative boundaries' rules on synthetic inputs (codes under `99`, made-up names):
//! the fold of applied edits over the newest round, the stamps outside the digest, and the matching
//! gate's checks.

use duckdb::Connection;

use super::*;

/// (id, code, name, checksum) of the newest round.
type Unit<'a> = (&'a str, &'a str, &'a str, &'a str);
/// (`change_seq`, `feature_id`, op, properties, checksum, base checksum).
type Edit<'a> = (i64, &'a str, &'a str, &'a str, &'a str, &'a str);

const WKB: &str = "'\\x01'::BLOB";

fn loaded(units: &[Unit<'_>], edits: &[Edit<'_>]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let source = units
        .iter()
        .map(|(id, code, name, checksum)| {
            format!("('{id}', 'emd', '{code}', '{name}', {WKB}, 4326, '{checksum}', 'round-1')")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let ledger = edits
        .iter()
        .map(|(seq, feature, op, properties, checksum, base)| {
            let geometry = if *op == "upsert" { WKB } else { "NULL" };
            format!(
                "({seq}, '{feature}', '{op}', {geometry}, 4326, {checksum}, '{properties}', '7', {base})"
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
        "CREATE TABLE admin_source (administrative_unit_id VARCHAR, scope_kind VARCHAR, \
           canonical_code VARCHAR, display_name VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR); \
         INSERT INTO admin_source VALUES {source}; \
         CREATE VIEW fold_source AS SELECT administrative_unit_id AS feature_id, geometry_checksum_sha256 \
           FROM admin_source; \
         CREATE TABLE edit_ledger (change_seq BIGINT, feature_id VARCHAR, op VARCHAR, geometry_wkb BLOB, \
           geometry_srid INTEGER, geometry_checksum_sha256 VARCHAR, properties_json VARCHAR, \
           base_source_snapshot_id VARCHAR, base_geometry_checksum_sha256 VARCHAR); \
         {ledger} \
         CREATE TABLE official_codes (code VARCHAR, status VARCHAR); \
         INSERT INTO official_codes VALUES ('9900000000', '존재'), ('9911110100', '존재'), \
           ('9911110200', '존재'), ('9911110300', '존재'), ('9911110900', '폐지');"
    ))?;
    Ok(connection)
}

fn served(connection: &Connection) -> anyhow::Result<Vec<(String, String, String)>> {
    let mut statement = connection
        .prepare("SELECT administrative_unit_id, canonical_code, origin FROM built ORDER BY 1")?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

fn breaches(connection: &Connection) -> anyhow::Result<Vec<&'static str>> {
    let mut broken = Vec::new();
    for check in matching_checks() {
        let count: i64 = connection.query_row(&check.sql, [], |row| row.get(0))?;
        if count > 0 {
            broken.push(check.name);
        }
    }
    Ok(broken)
}

const UNITS: [Unit<'static>; 2] = [
    ("u1", "9911110100", "가상동", "aa"),
    ("u2", "9911110200", "나상동", "bb"),
];

#[test]
fn the_newest_round_serves_every_applied_edit_and_no_stale_one() -> anyhow::Result<()> {
    let added = r#"{"scope_kind":"emd","canonical_code":"9911110300","display_name":"다상동"}"#;
    let redrawn = r#"{"scope_kind":"emd","canonical_code":"9911110100","display_name":"가상동"}"#;
    let connection = loaded(
        &UNITS,
        &[
            (1, "u3", "upsert", added, "'cc'", "NULL"),
            (2, "u1", "upsert", redrawn, "'dd'", "'aa'"),
            (3, "u2", "delete", "{}", "NULL", "'stale'"),
        ],
    )?;
    let rows = build(&connection, 11, "2099-01-02T03:04:05Z")?;
    assert_eq!(rows, 3);
    assert_eq!(
        served(&connection)?,
        vec![
            ("u1".to_owned(), "9911110100".to_owned(), "edit".to_owned()),
            (
                "u2".to_owned(),
                "9911110200".to_owned(),
                "source".to_owned()
            ),
            ("u3".to_owned(), "9911110300".to_owned(), "edit".to_owned()),
        ]
    );
    let (through, silver, snapshot): (i64, String, String) = connection.query_row(
        "SELECT max(edits_through_change_seq), max(silver_iceberg_snapshot_id), \
         max(source_snapshot_id) FILTER (WHERE administrative_unit_id = 'u3') FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    assert_eq!(
        (through, silver.as_str(), snapshot.as_str()),
        (3, "11", "map-edit-1")
    );
    connection.execute_batch(
        "CREATE TABLE current_rows AS SELECT * FROM built WHERE administrative_unit_id <> 'u3'",
    )?;
    assert_eq!(breaches(&connection)?, Vec::<&str>::new());
    Ok(())
}

#[test]
fn the_digest_follows_the_content_not_the_stamps() -> anyhow::Result<()> {
    let digests = |published: &str, silver: i64| -> anyhow::Result<Vec<String>> {
        let connection = loaded(&UNITS, &[])?;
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
fn the_matching_gate_refuses_what_check_admin_units_refuses() -> anyhow::Result<()> {
    let connection = loaded(
        &[
            ("u1", "9911110100", "가상동", "aa"),
            ("u2", "9911110900", "폐지동", "bb"),
            ("u3", "9911110100", "겹친동", "cc"),
        ],
        &[(1, "u4", "delete", "{}", "NULL", "'dd'")],
    )?;
    build(&connection, 11, "2099-01-02T03:04:05Z")?;
    connection.execute_batch(
        "CREATE TABLE current_rows AS SELECT * FROM built UNION ALL \
         SELECT * REPLACE ('u5' AS administrative_unit_id) FROM built WHERE administrative_unit_id = 'u1' \
         UNION ALL SELECT * REPLACE ('u4' AS administrative_unit_id) FROM built WHERE administrative_unit_id = 'u1';",
    )?;
    connection.execute_batch("INSERT INTO official_codes VALUES ('9800000000', '존재');")?;
    // u4's delete is stale (the source no longer serves u4), so it excuses nothing: u4 and u5 are gone.
    assert_eq!(
        breaches(&connection)?,
        vec![
            "admin_code_not_in_official_list",
            "admin_code_served_twice",
            "admin_sido_with_no_unit",
            "admin_id_served_before_is_gone",
        ]
    );
    Ok(())
}

#[test]
fn an_applied_upsert_without_its_tile_properties_is_refused() -> anyhow::Result<()> {
    let connection = loaded(
        &UNITS,
        &[(1, "u3", "upsert", r#"{"scope_kind":"emd"}"#, "'cc'", "NULL")],
    )?;
    assert!(build(&connection, 11, "2099-01-02T03:04:05Z").is_err());
    Ok(())
}
