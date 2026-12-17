# Fixture for tools/semgrep/rules/parcel-reads.yml (`opengrep scan --test`). Not imported.


def selectors(frame, spark, contract):
    # ok: parcel-current-row-selector-comes-from-the-contract
    current = frame.where(F.expr(current_row_predicate(contract)))
    # ok: parcel-current-row-selector-comes-from-the-contract
    schema_only = frame.select(F.col("valid_to_utc"))
    # ok: parcel-current-row-selector-comes-from-the-contract
    unrelated = frame.where(F.col("geometry_wkb").isNull())
    # ok: parcel-current-row-selector-comes-from-the-contract
    unrelated_sql = "geometry_wkb IS NULL"
    # current = frame.where(F.col("valid_to_utc").isNull())
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = spark.sql("SELECT * FROM parcels WHERE valid_to_utc IS NULL")
    current = frame.where(
        # ruleid: parcel-current-row-selector-comes-from-the-contract
        F.col("valid_to_utc").isNull()
    )
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = frame["valid_to_utc"].isNotNull()
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = frame.valid_to_utc.isNull()
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = frame.where(F.isnull(F.col("valid_to_utc")))
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = spark.sql("SELECT * FROM parcels WHERE `valid_to_utc` IS NOT NULL")
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = contract["current_row_predicate"]
    # ruleid: parcel-current-row-selector-comes-from-the-contract
    current = contract.get("current_row_predicate")
    return current, schema_only, unrelated, unrelated_sql
