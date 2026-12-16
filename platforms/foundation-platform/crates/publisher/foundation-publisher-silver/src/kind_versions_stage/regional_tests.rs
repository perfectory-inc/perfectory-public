//! The current rows of a regionally spooled row set, chosen one 시군구 at a time
//! ([`load_current_by_part`]): the same rows as one rule over the 시도, with no split left behind.

use super::regional::{load_current_by_prefix, BY_PART};
use super::*;

/// Two parts of 시도 `99` (seven leading digits: the repository's PNUs share their first five), each
/// parcel in two versions: the newest of each, from both.
#[test]
fn each_sigungu_keeps_its_newest_version_and_the_split_goes() -> anyhow::Result<()> {
    let set = crate::land_section_stage::land_section_row_sets()
        .into_iter()
        .find(|set| set.name == "zonings")
        .context("the 용도지역 row set")?;
    let (latest, rule) = regional_rule(&set)?;
    let connection = Connection::open_in_memory()?;
    let dir = tempfile::tempdir()?;
    let dir_text = sql_dir(dir.path())?;
    let kept: Vec<&str> = set.columns.iter().map(|(_, column)| *column).collect();
    // A kept column's value: the zone's name differs between the versions.
    let kept_value = |column: &str, name: &str| match column {
        "zone_name" => format!("'{name}'"),
        "inclusion_code" => "'1'".to_owned(),
        _ => "'UQA100'".to_owned(),
    };
    // One spool row: the served PNU, the set's columns, then the rule's columns as `rule_<n>`.
    let row = |pnu: &str, name: &str, version: &str| -> String {
        let values = std::iter::once(format!("'{pnu}'"))
            .chain(kept.iter().map(|column| kept_value(column, name)))
            .chain(rule.iter().map(|column| {
                if *column == set.pnu {
                    format!("'{pnu}'")
                } else if latest.newest_first.contains(column) {
                    format!("'{version}'")
                } else if latest.removal_column == Some(*column) {
                    "CAST(NULL AS VARCHAR)".to_owned()
                } else if kept.contains(column) {
                    kept_value(column, name)
                } else {
                    "'k'".to_owned()
                }
            }))
            .collect::<Vec<_>>();
        format!("({})", values.join(", "))
    };
    let names = std::iter::once("pnu".to_owned())
        .chain(kept.iter().map(|column| (*column).to_owned()))
        .chain((0..rule.len()).map(|index| format!("rule_{index}")))
        .collect::<Vec<_>>()
        .join(", ");
    let (a, b) = ("9999910100100010000", "9999920100100010000");
    let rows = [
        row(a, "old", "2099-01-01"),
        row(a, "new", "2099-02-01"),
        row(b, "old", "2099-01-01"),
        row(b, "new", "2099-02-01"),
    ]
    .join(", ");
    std::fs::create_dir_all(dir.path().join("zonings").join("sido=99"))?;
    connection.execute_batch(&format!(
        "COPY (SELECT * FROM (VALUES {rows}) v({names})) TO '{dir_text}/zonings/sido=99/data_0.parquet' (FORMAT parquet); \
         CREATE TABLE served AS SELECT * FROM (VALUES ('{a}'), ('{b}')) v(pnu);"
    ))?;
    assert!(load_current_by_prefix(
        &connection,
        &set,
        dir.path(),
        "",
        "99",
        7
    )?);
    let mut got = connection.prepare("SELECT pnu, zone_name FROM zonings ORDER BY pnu")?;
    let got = got
        .query_map([], |found| {
            Ok((found.get::<_, String>(0)?, found.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        got,
        vec![
            (a.to_owned(), "new".to_owned()),
            (b.to_owned(), "new".to_owned())
        ]
    );
    assert!(!dir.path().join(format!("zonings{BY_PART}")).exists());
    Ok(())
}
