//! Contract tests for the Spark-facing lakehouse contract artifact.

use std::{collections::BTreeMap, error::Error, path::Path};

use lakehouse_domain::{
    bronze_industrial_complexes_raw_jsonl_columns, industrial_complex_lakehouse_contracts,
    ChangedSource, LakehouseEditionRead, LakehouseLoadUnit, LakehouseRowKey, LakehouseRowVersions,
    LakehouseTableContract, BRONZE_INDUSTRIAL_COMPLEXES_RAW_JSONL, COMPUTED_DAY_CRON,
    COMPUTED_DAY_TIMEZONE, INDUSTRIAL_COMPLEX_DEVELOPMENT_STAGE_WIRE_VALUES,
    INDUSTRIAL_COMPLEX_KIND_WIRE_VALUES, INDUSTRIAL_COMPLEX_LOT_SALES_STATUS_WIRE_VALUES,
    INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES, INDUSTRIAL_COMPLEX_SILVER_JOB_DERIVED_COLUMNS,
    INDUSTRIAL_COMPLEX_STATUS_WIRE_VALUES,
};
use serde_json::Value;

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn spark_contract_artifact_matches_rust_lakehouse_contracts() -> TestResult {
    let raw = std::fs::read_to_string(contract_artifact_path()?)?;
    let artifact: Value = serde_json::from_str(&raw)?;
    let contracts = artifact["contracts"]
        .as_object()
        .ok_or("contracts must be a JSON object")?;

    let exported = industrial_complex_lakehouse_contracts()
        .iter()
        .map(|contract| (contract.table_name, contract_json(contract)))
        .collect::<BTreeMap<_, _>>();

    assert_eq!(contracts.len(), exported.len());
    for (table_name, expected) in exported {
        assert_eq!(
            contracts
                .get(table_name.as_str())
                .ok_or("missing exported contract")?,
            &expected,
            "contract artifact drifted for {table_name}"
        );
    }
    Ok(())
}

/// The re-run guard reads each table's load column to compare the identities a batch carries with
/// the ones the table records. Measured 2026-09-01, five of six live tables recorded
/// no identity it could use, and re-running their loads would have appended 133,583,046 rows a
/// second time. `LakehouseLoadUnit` makes the declaration itself required; this keeps the column it
/// names real and required: a missing column fails the load hours into a national run, and an
/// optional one is added empty by the loader, so the guard silently has nothing to count.
#[test]
fn every_load_identity_column_is_a_required_column_of_its_table() {
    for contract in industrial_complex_lakehouse_contracts() {
        let column = match &contract.load {
            LakehouseLoadUnit::Object { column, .. } | LakehouseLoadUnit::Run { column } => column,
            LakehouseLoadUnit::Derived => continue,
        };
        let declared = contract
            .columns
            .iter()
            .find(|candidate| candidate.name == *column);
        assert!(
            declared.is_some(),
            "{}: the load reads {column:?}, which the table does not have",
            contract.table_name
        );
        assert!(
            declared.is_some_and(|candidate| candidate.required),
            "{}: the load reads {column:?}, which the contract marks optional",
            contract.table_name
        );
    }
}

#[test]
fn spark_artifact_exports_the_bronze_jsonl_transport_contract() -> TestResult {
    let raw = std::fs::read_to_string(contract_artifact_path()?)?;
    let artifact: Value = serde_json::from_str(&raw)?;
    let transports = artifact["jsonl_transports"]
        .as_object()
        .ok_or("jsonl_transports must be a JSON object")?;

    assert_eq!(transports.len(), 1);
    assert_eq!(
        transports
            .get(BRONZE_INDUSTRIAL_COMPLEXES_RAW_JSONL)
            .ok_or("missing exported jsonl transport")?,
        &serde_json::json!({
            "target_contract": "silver.industrial_complex",
            "target_derived_columns": INDUSTRIAL_COMPLEX_SILVER_JOB_DERIVED_COLUMNS,
            "columns": bronze_industrial_complexes_raw_jsonl_columns(),
        }),
        "jsonl transport artifact drifted for {BRONZE_INDUSTRIAL_COMPLEXES_RAW_JSONL}"
    );
    Ok(())
}

#[test]
fn spark_artifact_exports_the_industrial_complex_value_domains() -> TestResult {
    let raw = std::fs::read_to_string(contract_artifact_path()?)?;
    let artifact: Value = serde_json::from_str(&raw)?;
    let domains = artifact["value_domains"]
        .as_object()
        .ok_or("value_domains must be a JSON object")?;

    assert_eq!(domains.len(), 1);
    assert_eq!(
        domains
            .get("silver.industrial_complex")
            .ok_or("missing exported value domains")?,
        &serde_json::json!({
            "complex_kind": INDUSTRIAL_COMPLEX_KIND_WIRE_VALUES,
            "status": INDUSTRIAL_COMPLEX_STATUS_WIRE_VALUES,
            "development_stage": INDUSTRIAL_COMPLEX_DEVELOPMENT_STAGE_WIRE_VALUES,
            "lot_sales_status": INDUSTRIAL_COMPLEX_LOT_SALES_STATUS_WIRE_VALUES,
            "parent_method": INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES,
        }),
        "value domain artifact drifted for silver.industrial_complex"
    );
    Ok(())
}

/// The versions-and-current-rows cases the artifact's SQL passes in `test_current_rows_sql.py`
/// (`SQLite`), applied here by the rule over scanned rows: one fixture holds both renderings of the
/// contract's current-row rule to the same rows.
#[test]
fn the_row_rule_picks_the_rows_the_artifact_sql_picks() -> TestResult {
    let path = contract_artifact_path()?
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or("the artifact lives under contracts/lakehouse")?
        .join("scripts/lakehouse/tests/fixtures/current_rows_cases.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let cases = fixture["cases"]
        .as_array()
        .ok_or("cases must be an array")?;
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["case"].as_str().unwrap_or_default();
        let table = case["table"].as_str().ok_or("a case names its table")?;
        let contract = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
            .ok_or("a case names a contract table")?;
        let versions = case["rows"]
            .as_array()
            .ok_or("rows must be an array")?
            .iter()
            .map(|row| row.as_object().cloned().unwrap_or_default())
            .collect::<Vec<_>>();
        let mut picked = contract
            .current_rows(&versions)?
            .into_iter()
            .map(|row| Value::Object(row.clone()).to_string())
            .collect::<Vec<_>>();
        picked.sort();
        let mut expected = case["current"]
            .as_array()
            .ok_or("current must be an array")?
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>();
        expected.sort();
        assert_eq!(picked, expected, "{name}");
    }
    Ok(())
}

fn contract_artifact_path() -> Result<std::path::PathBuf, &'static str> {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .ok_or("catalog-domain manifest must live under crates/catalog/catalog-domain")?;

    Ok(workspace_root.join("contracts/lakehouse/industrial_complex_lakehouse_contracts.json"))
}

fn contract_json(contract: &LakehouseTableContract) -> Value {
    let mut value = contract_fields(contract);
    // The table that keeps its current rows, named only where one is kept.
    if let Some(current) = contract.current_table() {
        value["current_table"] = Value::String(current.table_name.as_str().to_owned());
    }
    // The source its editions were of before another took its place: a rebuild has none of them.
    if let Some(changed) = ChangedSource::of(contract.table_name) {
        value["changed_source"] = serde_json::json!({"from": changed.from, "to": changed.to});
    }
    // A computed current table: what it reads and, where it follows the day, when that moves
    // (its lane's beat).
    if let Some(computed) = contract.computed_current_table() {
        value["computed"] = serde_json::json!({
            "inputs": computed.inputs.iter().map(|input| input.as_str()).collect::<Vec<_>>()
        });
        if computed.follows_day {
            value["computed"]["day"] =
                serde_json::json!({"cron": COMPUTED_DAY_CRON, "timezone": COMPUTED_DAY_TIMEZONE});
        }
    }
    value
}

fn contract_fields(contract: &LakehouseTableContract) -> Value {
    serde_json::json!({
        "table_name": contract.table_name,
        "physical_format": format!("{:?}", contract.physical_format),
        "serving_role": format!("{:?}", contract.serving_role),
        "current_row_predicate": contract.current_row_predicate,
        "current_row_latest": contract.current_row_latest().map(|latest| {
            let mut rule = serde_json::json!({
                "key": latest.key,
                "newest_first": latest.newest_first,
                "removal_column": latest.removal_column,
                "keep_ties": latest.keep_ties
            });
            if !latest.not_content.is_empty() {
                rule["not_content"] = serde_json::json!(latest.not_content);
            }
            rule
        }),
        // The one SQL rendering of the rule every SQL reader substitutes into.
        "current_rows_sql": contract.current_rows_sql_template(),
        "row_versions": row_versions_json(contract.table_name.as_str(), &contract.row_versions),
        "columns": contract.columns.iter().map(|column| {
            serde_json::json!({
                "name": column.name,
                "logical_type": column.logical_type,
                "required": column.required
            })
        }).collect::<Vec<_>>(),
        "partition_spec": contract.partition_spec,
        "sort_order": contract.sort_order,
        "write_distribution": contract.write_distribution.mode(),
        "quality_gates": contract.quality_gates,
        "load": load_json(&contract.load)
    })
}

/// Exports how the rows pile up. A newest-per-key table's rule is the
/// `current_row_latest` export beside it, not a second copy here.
fn row_versions_json(table: &str, row_versions: &LakehouseRowVersions) -> Value {
    match row_versions {
        LakehouseRowVersions::Replaced { key, twin } => {
            let mut value = match key {
                LakehouseRowKey::Columns(key) => {
                    serde_json::json!({"kind": "replaced", "key": key})
                }
                LakehouseRowKey::Keyless { reason } => {
                    serde_json::json!({"kind": "replaced", "key": null, "keyless_reason": reason})
                }
            };
            // The versions table's switched name, when the contract states one:
            // `platform_contracts.versions_pairs` reads it.
            if let Some(twin) = twin {
                value["twin"] = serde_json::json!(twin);
            }
            value
        }
        // A table of appended row versions names the Gold it versions (the contracts' pairing,
        // `lakehouse_domain::replaced_of`): `platform_contracts.versions_pairs` reads it, also when the
        // versions table took that Gold's own name.
        LakehouseRowVersions::LatestPerKey(_) => lakehouse_domain::replaced_of(table).map_or_else(
            || serde_json::json!({"kind": "latest_per_key"}),
            |replaced| serde_json::json!({"kind": "latest_per_key", "replaces": replaced}),
        ),
        LakehouseRowVersions::Editions {
            edition_column,
            newest_first,
            per,
            read,
        } => serde_json::json!({
            "kind": "editions",
            "edition_column": edition_column,
            "newest_first": newest_first,
            "per": per,
            "read": match read {
                LakehouseEditionRead::Newest => "newest",
                LakehouseEditionRead::Pinned => "pinned",
            },
        }),
        LakehouseRowVersions::Events { canonical_reader } => {
            serde_json::json!({"kind": "events", "canonical_reader": canonical_reader})
        }
    }
}

/// Exports what one load of the table carries, so the Spark side reads it rather than assuming.
///
/// The guard read `source_record_id` on every table. Three of the six live tables identify their
/// loads by something else, and one wraps the object key inside a larger value; read as one shape
/// they recorded nothing the guard could use.
fn load_json(load: &LakehouseLoadUnit) -> Value {
    match load {
        LakehouseLoadUnit::Object {
            column,
            object_prefix,
            object_suffix_separator,
        } => serde_json::json!({
            "unit": load.kind(),
            "column": column,
            "object_prefix": object_prefix,
            "object_suffix_separator": object_suffix_separator
        }),
        LakehouseLoadUnit::Run { column } => serde_json::json!({
            "unit": load.kind(),
            "column": column
        }),
        LakehouseLoadUnit::Derived => serde_json::json!({ "unit": load.kind() }),
    }
}
