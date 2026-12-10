use std::collections::BTreeMap;

use serde_json::json;

use super::{
    asset_check, asset_key, decode_param, done_check, gate_check, materialization,
    measured_materialization, Session, Severity,
};

#[test]
fn a_check_is_the_protocols_envelope_on_the_tables_asset_with_its_severity() {
    let line = asset_check(
        &asset_key("gold.parcel_example_versions"),
        "rows_and_keys",
        true,
        Severity::Error,
        [("sido".to_owned(), json!("99"))],
    );
    assert_eq!(
        line,
        json!({
            "__dagster_pipes_version": "0.1",
            "method": "report_asset_check",
            "params": {
                "asset_key": "iceberg/gold/parcel_example_versions",
                "check_name": "rows_and_keys",
                "passed": true,
                "severity": "ERROR",
                "metadata": {"sido": {"raw_value": "99", "type": "__infer__"}},
            },
        })
    );
}

#[test]
fn a_gate_verdict_is_its_check_with_the_gate_s_severity() -> anyhow::Result<()> {
    let refused = gate_check(
        "data_go_kr_file_rows",
        "silver.port",
        false,
        [("rows".to_owned(), json!(1))],
    )?;
    assert_eq!(refused["params"]["asset_key"], "iceberg/silver/port");
    assert_eq!(refused["params"]["check_name"], "data_go_kr_file_rows");
    assert_eq!(refused["params"]["passed"], false);
    assert_eq!(refused["params"]["severity"], "ERROR");
    let shown = gate_check(
        "parcel_source_resolution",
        "silver.real_transaction",
        true,
        [],
    )?;
    assert_eq!(shown["params"]["severity"], "WARN");
    assert!(
        gate_check("data_go_kr_file_rows", "silver.legal_dong_code", true, []).is_err(),
        "a table the list does not name for the gate"
    );
    Ok(())
}

#[test]
fn a_gate_judged_twice_reports_its_first_refusal_else_its_last_pass() -> anyhow::Result<()> {
    let path =
        std::env::temp_dir().join(format!("pipes-gate-verdicts-{}.jsonl", std::process::id()));
    let session = Session {
        messages: std::sync::Mutex::new((std::fs::File::create(&path)?, false, false)),
        asset_keys: Vec::new(),
        extras: serde_json::Map::new(),
        gates: std::sync::Mutex::default(),
    };
    let verdict = |table: &str, passed: bool, scope: u64| -> anyhow::Result<()> {
        let message = gate_check(
            "data_go_kr_file_rows",
            table,
            passed,
            [("scope".to_owned(), json!(scope))],
        )?;
        session.gate(
            ("data_go_kr_file_rows".to_owned(), table.to_owned()),
            passed,
            message,
        );
        Ok(())
    };
    verdict("silver.port", true, 1)?;
    verdict("silver.port", false, 2)?;
    verdict("silver.port", false, 3)?;
    verdict("silver.port", true, 4)?;
    verdict("silver.airport", true, 5)?;
    verdict("silver.airport", true, 6)?;
    session.write_gate_passes();
    // A check has its result: a later verdict on it is not written again.
    verdict("silver.airport", false, 7)?;
    session.write_gate_passes();
    let written = std::fs::read_to_string(&path)?;
    std::fs::remove_file(&path)?;
    let checks = written
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|line| line["method"] == "report_asset_check")
        .map(|line| {
            let params = &line["params"];
            (
                params["asset_key"].as_str().unwrap_or_default().to_owned(),
                params["passed"].as_bool().unwrap_or_default(),
                params["metadata"]["scope"]["raw_value"]
                    .as_u64()
                    .unwrap_or_default(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        checks,
        vec![
            ("iceberg/silver/port".to_owned(), false, 2),
            ("iceberg/silver/airport".to_owned(), true, 6),
        ],
        "one result a check: the first refusal at once, else the last pass at the outcome"
    );
    Ok(())
}

#[test]
fn a_materialization_names_a_null_data_version() {
    assert_eq!(
        materialization(
            "collect/example",
            [("outcome".to_owned(), json!("changed"))]
        ),
        json!({
            "__dagster_pipes_version": "0.1",
            "method": "report_asset_materialization",
            "params": {
                "asset_key": "collect/example",
                "metadata": {"outcome": {"raw_value": "changed", "type": "__infer__"}},
                "data_version": null,
            },
        })
    );
}

#[test]
fn what_a_run_measured_of_a_table_is_on_that_tables_materialization_alone() {
    let measured = BTreeMap::from([(
        asset_key("silver.written"),
        serde_json::Map::from_iter([("r2_bytes_written".to_owned(), json!(4096))]),
    )]);
    let outcome = || [("outcome".to_owned(), json!("changed"))];
    let written = measured_materialization("iceberg/silver/written", outcome(), &measured);
    let other = measured_materialization("iceberg/silver/other", outcome(), &measured);
    assert_eq!(
        written["params"]["metadata"]["r2_bytes_written"],
        json!({"raw_value": 4096, "type": "__infer__"})
    );
    assert_eq!(
        written["params"]["metadata"]["outcome"]["raw_value"],
        "changed"
    );
    assert!(other["params"]["metadata"]
        .get("r2_bytes_written")
        .is_none());
}

#[test]
fn a_bootstrap_variable_is_base64_of_zlib_compressed_json() {
    use base64::Engine as _;
    use std::io::Write as _;

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(br#"{"path": "/tmp/messages"}"#)
        .unwrap_or_default();
    let raw =
        base64::engine::general_purpose::STANDARD.encode(encoder.finish().unwrap_or_default());
    assert_eq!(decode_param(&raw), Some(json!({"path": "/tmp/messages"})));
    assert_eq!(decode_param("not base64 at all!"), None);
}

#[test]
fn a_run_that_read_to_the_end_with_a_warning_fails_its_done_check_as_a_warning() {
    let check = |read_to_the_end, warned| {
        let line = done_check("collect/x", "collected", read_to_the_end, warned, []);
        (
            line["params"]["passed"].clone(),
            line["params"]["severity"].clone(),
        )
    };
    assert_eq!(check(true, false), (json!(true), json!("ERROR")));
    assert_eq!(check(true, true), (json!(false), json!("WARN")));
    assert_eq!(check(false, true), (json!(false), json!("ERROR")));
    assert_eq!(check(false, false), (json!(false), json!("ERROR")));
}
