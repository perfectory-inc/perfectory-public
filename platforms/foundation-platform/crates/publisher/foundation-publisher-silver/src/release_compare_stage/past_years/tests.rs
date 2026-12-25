use super::*;

/// Two parcels: `rows` are (pnu, year, the four years before it).
fn rows(values: &str) -> String {
    format!(
        "(SELECT *, 'r' AS source_record_id, 's' AS source_snapshot_id, \
           TIMESTAMP '2099-01-01' AS ingested_at_utc, NULL::VARCHAR AS row_state \
         FROM (VALUES {values}) v(pnu, {YEAR}, {}))",
        PRICES.join(", ")
    )
}

#[test]
fn a_release_whose_columns_moved_by_a_year_is_refused() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = &lakehouse_domain::SILVER_LAND_PAST_OFFICIAL_PRICE;
    let table = contract.table_name.as_str();
    assert!(acceptance_gates::judges(PAST_YEARS_GATE, table)?);
    let held = rows(
        "('9999910100100010000', 2098, 97, 96, 95, 94), ('9999910100100020000', 2098, 7, 0, 5, NULL)",
    );
    let counted = |release: &str| -> anyhow::Result<PastYears> {
        let mut years = PastYears::default();
        years.add_bucket(&stage, contract, &rows(release), &held, "TRUE")?;
        Ok(years)
    };
    // The next year: 2097..2095 stand one column further; a year without a price is not compared.
    let next = counted(
        "('9999910100100010000', 2099, 98, 97, 96, 95), ('9999910100100020000', 2099, 8, 7, 6, 5), \
         ('9999910100100030000', 2099, 1, 2, 3, 4)",
    )?;
    assert_eq!((next.shared, next.differing), (5, 0));
    next.check(table)?;
    // The same year published again compares column by column.
    let again = counted("('9999910100100010000', 2098, 97, 96, 95, 94)")?;
    assert_eq!((again.shared, again.differing), (4, 0));
    // Planted: the provider put this year's price where last year's stood.
    let moved = counted("('9999910100100010000', 2099, 99, 98, 97, 96)")?;
    assert_eq!((moved.shared, moved.differing), (3, 3));
    assert!(moved.check(table).is_err());
    Ok(())
}

#[test]
fn a_renumbered_parcel_is_compared_by_the_number_in_force() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    let contract = &lakehouse_domain::SILVER_LAND_PAST_OFFICIAL_PRICE;
    let held = rows(
        "('9999910100100010000', 2098, 97, 96, 95, 94), ('9999910100100020000', 2098, 17, 16, 15, 14), \
         ('9999930100100010000', 2098, 7, 6, 5, 4)",
    );
    let release = rows(
        "('9999920100100010000', 2099, 98, 97, 96, 95), ('9999920100100020000', 2099, 18, 17, 16, 15), \
         ('9999930100100010000', 2099, 1, 1, 1, 1)",
    );
    let counted = |codes: &str| -> anyhow::Result<PastYears> {
        let mut years = PastYears::default();
        let codes = format!("(SELECT * FROM (VALUES {codes}) c(code, current_code))");
        years.add_renumbered(&stage, contract, &release, &held, &codes)?;
        Ok(years)
    };
    // The parcel whose number stayed is its bucket's to compare.
    let right = counted("('9999910100', '9999920100'), ('9999930100', '9999930100')")?;
    assert_eq!((right.shared, right.differing), (6, 0));
    // Planted: the 법정동 renumbered to another's code.
    let wrong = counted("('9999910100', '9999930100')")?;
    assert_eq!((wrong.shared, wrong.differing), (3, 3));
    Ok(())
}
