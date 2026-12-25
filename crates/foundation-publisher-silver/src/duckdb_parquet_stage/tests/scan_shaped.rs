//! A frontier read through `DuckDB` renders its rows as the snapshot scan does (`scan_shaped_select`).

use crate::duckdb_parquet_stage::{scan_shaped_select, DuckDbParquetStage};
use lakehouse_domain::LakehouseTableContract;

/// A collector on the Lakekeeper catalog reads its frontier through `DuckDB`; its rows must be the
/// snapshot scan's, value for value, or its frontier would read every instant as unparseable.
#[test]
fn a_scan_shaped_select_renders_dates_instants_and_decimals_as_the_scan_does() -> anyhow::Result<()>
{
    use lakehouse_domain::LakehouseColumn;

    const SHAPED: LakehouseTableContract = LakehouseTableContract {
        table_name: lakehouse_domain::TableName::fixture("silver.scan_shaped"),
        columns: &[
            LakehouseColumn {
                name: "court_office_code",
                logical_type: "string",
                required: true,
            },
            LakehouseColumn {
                name: "requested_at_utc",
                logical_type: "timestamp",
                required: true,
            },
            LakehouseColumn {
                name: "decided_on",
                logical_type: "date",
                required: false,
            },
            LakehouseColumn {
                name: "amount",
                logical_type: "decimal(18,2)",
                required: false,
            },
            LakehouseColumn {
                name: "photo_count",
                logical_type: "int",
                required: false,
            },
        ],
        ..lakehouse_domain::SILVER_COURT_AUCTION_ITEM_DETAIL
    };
    const QUOTED: LakehouseTableContract = LakehouseTableContract {
        columns: &[LakehouseColumn {
            name: "drop table",
            logical_type: "string",
            required: true,
        }],
        ..SHAPED
    };
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    stage.connection().execute_batch(
        "CREATE TABLE shaped (court_office_code VARCHAR, requested_at_utc TIMESTAMP, decided_on DATE,
                              amount DECIMAL(18, 2), photo_count INTEGER);
         INSERT INTO shaped VALUES ('B000210', TIMESTAMP '2026-12-02 05:46:39', DATE '2026-12-01', 12.50, 3),
                                   ('B000211', TIMESTAMP '2026-12-02 00:00:00', NULL, NULL, NULL);",
    )?;
    let rows = stage
        .json_rows(&format!(
            "{} ORDER BY court_office_code",
            scan_shaped_select(&SHAPED, "shaped")?
        ))?
        .iter()
        .map(|row| serde_json::from_str::<serde_json::Value>(row))
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(
        rows,
        [
            serde_json::json!({"court_office_code": "B000210", "requested_at_utc": "2026-12-02T05:46:39Z",
                               "decided_on": "2026-12-01", "amount": "12.50", "photo_count": 3}),
            serde_json::json!({"court_office_code": "B000211", "requested_at_utc": "2026-12-02T00:00:00Z",
                               "decided_on": null, "amount": null, "photo_count": null}),
        ]
    );
    assert!(scan_shaped_select(&QUOTED, "shaped").is_err());
    Ok(())
}
