use serde_json::json;

use super::{
    asset_check, asset_key, decode_param, done_check, gate_check, materialization, Severity,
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
