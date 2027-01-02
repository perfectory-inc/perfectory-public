use super::*;

const SQL: &str = "SELECT a.name, a.complex_id FROM a";

/// A table whose own SQL makes it, and one a stage makes by 시도.
const BY_SQL: &str = "title: t\nrow: r\nabsent: []\nkey: [complex_id]\nsplit: whole\nreads:\n  a:\n    \
    table: silver.a\n    columns: [name]\ncolumns:\n  complex_id: {meaning: m, required: true}\n  name: {}\nrun: {}\n";
const BY_STAGE: &str = "title: t\nrow: r\nabsent: []\nkey: [pnu]\nsplit: sido\nstage: parcel_marker\nreads:\n  a: \
    {table: gold.a}\ncolumns:\n  pnu: {required: true}\n  place_id: {}\n  place_unit: {}\n  published_at_utc: \
    {required: true}\nrun: {}\n";

/// The lane, its job's name first, and the table's constant.
fn made(definition: &str, sql: &str) -> anyhow::Result<(String, Value, String)> {
    let definition = Definition::read(definition)?;
    let built = Built::of("gold/a_table", &definition, sql)?;
    let (job, lane) = built.lane();
    Ok((job, lane, built.constant()))
}

#[test]
fn a_lane_goes_by_its_table_or_by_what_it_is_called() -> anyhow::Result<()> {
    let (job, lane, constant) = made(BY_SQL, SQL)?;
    assert_eq!(job, "gold_a_table_versions_build");
    assert_eq!(lane["environment"]["BUILD"], "build-a-table-versions");
    assert_eq!(lane["write_prefixes"], json!([]));
    assert!(constant.contains("Distribution::Hash"), "{constant}");

    let called = BY_SQL.replace(
        "run: {}",
        "sort: [name, complex_id]\nrun: {called: a_catalog}",
    );
    let (job, lane, constant) = made(&called, SQL)?;
    assert_eq!(job, "gold_a_catalog_versions_build");
    assert_eq!(lane["role"], "gold-a-catalog-versions");
    assert!(
        constant.contains(r#"TableName::new("gold.a_table")"#)
            && constant.contains(r#"&["name", "complex_id"]"#),
        "{constant}"
    );

    let keeps = BY_STAGE.replace("run: {}", "run: {keeps: true}");
    let (_, lane, constant) = made(&keeps, "")?;
    assert_eq!(
        lane["write_prefixes"],
        json!(["work/build-a-table-versions/"])
    );
    assert!(constant.contains("Distribution::Range"), "{constant}");
    Ok(())
}

#[test]
fn a_folder_that_says_two_things_of_its_build_or_none_is_refused() {
    for (definition, sql, from, to) in [
        // Its SQL makes it, or a stage.
        (BY_SQL, "", "", ""),
        (BY_STAGE, SQL, "", ""),
        (BY_STAGE, "", "stage: parcel_marker\n", ""),
        (BY_STAGE, SQL, "stage: parcel_marker\n", ""),
        // The stage's Rust says which columns it reads.
        (
            BY_STAGE,
            "",
            "{table: gold.a}",
            "{table: gold.a, columns: [b]}",
        ),
        (BY_SQL, SQL, "    columns: [name]\n", ""),
        // A table of the parcels has its place beside its number.
        (BY_STAGE, "", "  place_unit: {}\n", ""),
        (BY_STAGE, "", "key: [pnu]", "key: [place_id]"),
        (BY_SQL, SQL, "run: {}", "run: {keeps: true}"),
        (BY_SQL, SQL, "run: {}", "run: {each_day: true}"),
        (BY_SQL, SQL, "run: {}", "run: {called: A-catalog}"),
        (BY_SQL, SQL, "run: {}", "sort: [elsewhere]\nrun: {}"),
        // The hour is text only where a stage writes it so.
        (
            BY_SQL,
            SQL,
            "  name: {}",
            "  name: {}\n  published_at_utc: {required: true}",
        ),
    ] {
        assert!(definition.contains(from), "{from}");
        let changed = definition.replacen(from, to, 1);
        assert!(made(&changed, sql).is_err(), "{changed}\n{sql}");
    }
}
