//! How a table's values are written in rows read on as JSON (`json_select`).

use crate::duckdb_parquet_stage::{json_select, DuckDbParquetStage};
use lakehouse_domain::LakehouseTableContract;

/// What reads these rows parses their texts: written another way, every instant would be unparseable.
#[test]
fn dates_instants_and_decimals_are_read_on_as_texts() -> anyhow::Result<()> {
    use lakehouse_domain::LakehouseColumn;

    const READ_ON: LakehouseTableContract = LakehouseTableContract {
        table_name: lakehouse_domain::TableName::fixture("silver.read_on"),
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
        ..lakehouse_domain::SILVER_COURT_AUCTION_ITEM_PHOTO
    };
    const QUOTED: LakehouseTableContract = LakehouseTableContract {
        columns: &[LakehouseColumn {
            name: "drop table",
            logical_type: "string",
            required: true,
        }],
        ..READ_ON
    };
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    stage.connection().execute_batch(
        "CREATE TABLE read_on (court_office_code VARCHAR, requested_at_utc TIMESTAMP, decided_on DATE,
                              amount DECIMAL(18, 2), photo_count INTEGER);
         INSERT INTO read_on VALUES ('B000210', TIMESTAMP '2026-12-02 05:46:39', DATE '2026-12-01', 12.50, 3),
                                   ('B000211', TIMESTAMP '2026-12-02 00:00:00', NULL, NULL, NULL);",
    )?;
    let rows = stage
        .json_rows(&format!(
            "{} ORDER BY court_office_code",
            json_select(&READ_ON, "read_on")?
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
    assert!(json_select(&QUOTED, "read_on").is_err());
    Ok(())
}
