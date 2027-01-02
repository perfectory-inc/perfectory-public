use super::*;

const TABLE: &str = "title: t\nrow: r\nabsent: []\nkey: [code]\nsplit: whole\nstage: code_change\nreads:\n  a: {table: \
    silver.a}\ncolumns:\n  code: {meaning: m, required: true}\n  hops: {type: long, meaning: m}\nrun: {size: small, \
    each_day: true}\n";

/// The lane, its job's name first, the table's constant and its computation's.
fn made(
    place: &str,
    definition: &str,
    sql: &str,
) -> anyhow::Result<(String, Value, String, String)> {
    let definition = Definition::read(definition)?;
    let computed = Computed::of(place, &definition, sql)?;
    let (job, lane) = computed.lane();
    Ok((job, lane, computed.constant(), computed.computation()))
}

#[test]
fn a_table_is_computed_when_what_it_reads_moves_and_each_day_where_it_says_so() -> anyhow::Result<()>
{
    let (job, lane, constant, computation) = made("silver/a_table", TABLE, "")?;
    assert_eq!(job, "a_table");
    assert_eq!(
        (&lane["role"], &lane["size"], &lane["environment"]["TABLE"]),
        (&json!("a-table"), &json!("small"), &json!("silver.a_table"))
    );
    assert_eq!(
        lane["beat"]["at"],
        "industrial_complex_lakehouse_contracts.json#/contracts/silver.a_table/computed/day"
    );
    assert!(
        constant.contains(r#"LakehouseRowKey::Columns(&["code"])"#)
            && constant.contains(r#"column(("hops", "long", false))"#),
        "{constant}"
    );
    assert!(
        computation.contains(r#"inputs: &[TableName::new("silver.a")]"#)
            && computation.contains("follows_day: true"),
        "{computation}"
    );

    let by_its_inputs = TABLE.replace(", each_day: true", "");
    let (_, lane, _, computation) = made("silver/a_table", &by_its_inputs, "")?;
    assert!(lane.get("beat").is_none(), "{lane}");
    assert!(computation.contains("follows_day: false"), "{computation}");
    Ok(())
}

#[test]
fn a_folder_that_says_less_than_its_computation_needs_or_more_is_refused() {
    let refused = |place: &str, from: &str, to: &str, sql: &str| {
        assert!(TABLE.contains(from), "{from}");
        let changed = TABLE.replacen(from, to, 1);
        assert!(
            made(place, &changed, sql).is_err(),
            "{place}\n{changed}\n{sql}"
        );
    };
    refused("silver/a-table", "", "", "");
    refused("gold/a_table", "", "", "");
    refused("silver/a_table", "", "", "SELECT 1");
    for (from, to) in [
        ("stage: code_change\n", ""),
        ("{table: silver.a}", "{table: silver.a, columns: [b]}"),
        ("hops: {type: long, meaning: m}", "hops: {type: long}"),
        ("meaning: m, required: true", "meaning: m"),
        ("size: small", "called: another"),
        ("size: small", "keeps: true"),
        ("size: small", "changes_within_hours: 24"),
    ] {
        refused("silver/a_table", from, to, "");
    }
}
