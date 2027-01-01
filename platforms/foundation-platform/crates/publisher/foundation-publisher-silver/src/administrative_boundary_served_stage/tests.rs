//! The served administrative boundaries' rules on synthetic inputs (codes under `99`, made-up names):
//! the newest round as it is, the stamps outside the digest, and the matching gate's checks.

use duckdb::Connection;

use super::*;

/// (id, code, name, checksum) of the newest round.
type Unit<'a> = (&'a str, &'a str, &'a str, &'a str);
const WKB: &str = "'\\x01'::BLOB";

fn loaded(units: &[Unit<'_>]) -> anyhow::Result<Connection> {
    let connection = Connection::open_in_memory()?;
    let source = units
        .iter()
        .map(|(id, code, name, checksum)| {
            format!("('{id}', 'emd', '{code}', '{name}', {WKB}, 4326, '{checksum}', 'round-1')")
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection.execute_batch(&format!(
        "CREATE TABLE admin_source (administrative_unit_id VARCHAR, scope_kind VARCHAR, \
           canonical_code VARCHAR, display_name VARCHAR, geometry_wkb BLOB, geometry_srid INTEGER, \
           geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR); \
         INSERT INTO admin_source VALUES {source}; \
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
fn the_newest_round_is_served_as_it_is() -> anyhow::Result<()> {
    let connection = loaded(&UNITS)?;
    assert_eq!(build(&connection, 11, "2099-01-02T03:04:05Z")?, 2);
    assert_eq!(
        served(&connection)?,
        UNITS
            .map(|(id, code, _, _)| (id.to_owned(), code.to_owned(), "source".to_owned()))
            .to_vec()
    );
    let silver: String = connection.query_row(
        "SELECT max(silver_iceberg_snapshot_id) FROM built",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(silver, "11");
    connection.execute_batch("CREATE TABLE current_rows AS SELECT * FROM built")?;
    assert_eq!(breaches(&connection)?, Vec::<&str>::new());
    Ok(())
}

#[test]
fn the_digest_follows_the_content_not_the_stamps() -> anyhow::Result<()> {
    let digests = |published: &str, silver: i64| -> anyhow::Result<Vec<String>> {
        let connection = loaded(&UNITS)?;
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
    let connection = loaded(&[
        ("u1", "9911110100", "가상동", "aa"),
        ("u2", "9911110900", "폐지동", "bb"),
        ("u3", "9911110100", "겹친동", "cc"),
    ])?;
    build(&connection, 11, "2099-01-02T03:04:05Z")?;
    connection.execute_batch(
        "CREATE TABLE current_rows AS SELECT * FROM built UNION ALL \
         SELECT * REPLACE ('u5' AS administrative_unit_id) FROM built WHERE administrative_unit_id = 'u1';",
    )?;
    connection.execute_batch("INSERT INTO official_codes VALUES ('9800000000', '존재');")?;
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
