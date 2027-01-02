use serde_json::json;

use super::{
    append, asset_check, asset_key, child_of_the_run, decode_param, done_check, gate_check,
    materialization, record, recorded, relayed, relayed_record, Judgment, Session, Severity,
    BOOTSTRAP_ENV, GATE_RELAY_ENV,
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
        "data_go_kr_file_shrink",
        "silver.port",
        false,
        [("rows".to_owned(), json!(1))],
    )?;
    assert_eq!(refused["params"]["asset_key"], "iceberg/silver/port");
    assert_eq!(refused["params"]["check_name"], "data_go_kr_file_shrink");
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
        gate_check("data_go_kr_file_shrink", "silver.legal_dong_code", true, []).is_err(),
        "a table the list does not name for the gate"
    );
    Ok(())
}

/// The `report_asset_check` lines a session wrote, each (asset key, check, passed, metadata).
fn written_checks(
    path: &std::path::Path,
) -> anyhow::Result<Vec<(String, String, bool, serde_json::Value)>> {
    let written = std::fs::read_to_string(path)?;
    Ok(written
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|line| line["method"] == "report_asset_check")
        .map(|line| {
            let params = &line["params"];
            (
                params["asset_key"].as_str().unwrap_or_default().to_owned(),
                params["check_name"].as_str().unwrap_or_default().to_owned(),
                params["passed"].as_bool().unwrap_or_default(),
                params["metadata"].clone(),
            )
        })
        .collect())
}

fn session_writing_to(path: &std::path::Path) -> anyhow::Result<Session> {
    Ok(Session {
        messages: std::sync::Mutex::new((std::fs::File::create(path)?, false, false)),
        run_id: None,
        asset_keys: Vec::new(),
        extras: serde_json::Map::new(),
        gates: std::sync::Mutex::default(),
    })
}

/// Dagster's reader takes a half-written line as a whole one, and dies of it.
#[test]
fn messages_reach_the_file_in_one_write_of_whole_lines() -> std::io::Result<()> {
    #[derive(Default)]
    struct Writes(Vec<String>);
    impl std::io::Write for Writes {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.push(String::from_utf8_lossy(bytes).into_owned());
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let (first, second) = (json!({"a": [1, "b"]}), json!({"c": null}));
    let mut file = Writes::default();
    append(&mut file, [&first, &second])?;
    assert_eq!(file.0, [format!("{first}\n{second}\n")]);
    Ok(())
}

fn judged(passed: bool, entries: serde_json::Value) -> Judgment {
    Judgment {
        passed,
        entries: entries.as_object().cloned().unwrap_or_default(),
    }
}

#[test]
fn a_gate_judged_a_sido_at_a_time_reports_one_result_failed_with_every_held_sido(
) -> anyhow::Result<()> {
    // 2026-12-10: the ownership versions build judged its changed-key share a 시도 at a time and
    // held two; the check said only that no verdict came (W129).
    let path = std::env::temp_dir().join(format!("pipes-gate-sidos-{}.jsonl", std::process::id()));
    let session = session_writing_to(&path)?;
    let share = (
        "gold_versions_changed_key_share".to_owned(),
        "gold.parcel_real_transaction".to_owned(),
    );
    session.gate(
        share.clone(),
        judged(true, json!({"sido": "97", "changed_key_share": 0.01})),
    );
    session.gate(
        share.clone(),
        judged(false, json!({"sido": "98", "changed_key_share": 1.006})),
    );
    session.gate(
        share.clone(),
        judged(true, json!({"sido": "99", "changed_key_share": 0.02})),
    );
    let loss = (
        "gold_row_loss".to_owned(),
        "gold.parcel_real_transaction".to_owned(),
    );
    session.gate(
        loss.clone(),
        judged(true, json!({"sido": "97", "rows_after": 10})),
    );
    session.gate(
        loss.clone(),
        judged(true, json!({"sido": "99", "rows_after": 12})),
    );
    session.write_gates();
    // A check has its result: a later verdict on it is not written again.
    session.gate(
        share,
        judged(true, json!({"sido": "96", "changed_key_share": 0.0})),
    );
    session.write_gates();
    let checks = written_checks(&path)?;
    std::fs::remove_file(&path)?;
    let raw = |metadata: &serde_json::Value, name: &str| metadata[name]["raw_value"].clone();
    assert_eq!(checks.len(), 2, "one result a check: {checks:?}");
    let (asset, check, passed, metadata) = &checks[1];
    assert_eq!(
        (asset.as_str(), check.as_str(), *passed),
        (
            "iceberg/gold/parcel_real_transaction",
            "gold_versions_changed_key_share",
            false
        )
    );
    assert_eq!(
        raw(metadata, "sido"),
        json!("98"),
        "the deciding verdict is the refusal"
    );
    assert_eq!(raw(metadata, "judgments"), json!(3));
    assert_eq!(
        raw(metadata, "refusals"),
        json!([{"sido": "98", "changed_key_share": 1.006}]),
        "every held 시도 with its numbers"
    );
    let (_, check, passed, metadata) = &checks[0];
    assert_eq!((check.as_str(), *passed), ("gold_row_loss", true));
    assert_eq!(
        raw(metadata, "sido"),
        json!("99"),
        "the deciding verdict is the last pass"
    );
    assert_eq!(raw(metadata, "refusals"), json!([]));
    Ok(())
}

#[test]
fn a_gate_judged_once_reports_its_verdict_as_it_was() -> anyhow::Result<()> {
    let path = std::env::temp_dir().join(format!("pipes-gate-once-{}.jsonl", std::process::id()));
    let session = session_writing_to(&path)?;
    session.gate(
        (
            "data_go_kr_file_shrink".to_owned(),
            "silver.port".to_owned(),
        ),
        judged(false, json!({"rows": 1})),
    );
    session.write_gates();
    let checks = written_checks(&path)?;
    std::fs::remove_file(&path)?;
    assert_eq!(
        checks,
        vec![(
            "iceberg/silver/port".to_owned(),
            "data_go_kr_file_shrink".to_owned(),
            false,
            json!({"rows": {"raw_value": 1, "type": "__infer__"}}),
        )]
    );
    Ok(())
}

#[test]
fn a_child_of_the_run_has_no_session_and_hands_what_it_judged_and_measured_to_the_run(
) -> anyhow::Result<()> {
    // 2026-12-10: run-gold-versions runs the build as its child, without the session, and every
    // gate the build judged showed on Dagster as not judged (W129).
    let mut command = std::process::Command::new("true");
    let relay = child_of_the_run(&mut command);
    let envs: std::collections::BTreeMap<_, _> = command
        .get_envs()
        .map(|(name, value)| (name.to_owned(), value.map(std::ffi::OsStr::to_owned)))
        .collect();
    for name in BOOTSTRAP_ENV {
        assert_eq!(
            envs.get(std::ffi::OsStr::new(name)),
            Some(&None),
            "{name} is removed"
        );
    }
    assert_eq!(
        envs.get(std::ffi::OsStr::new(GATE_RELAY_ENV)),
        Some(&Some(relay.path().as_os_str().to_owned()))
    );
    assert!(
        relay.lines()?.is_empty(),
        "a child that judged and measured nothing hands nothing"
    );
    let held = judged(false, json!({"sido": "98", "changed_key_share": 1.006}));
    // 2026-12-22: a build's commit was recorded in the child alone, so the step took the table for
    // unchanged: its contract checks were skipped and its data version stood still.
    let measured =
        |snapshot: &str| serde_json::Map::from_iter([("snapshot_id".to_owned(), json!(snapshot))]);
    std::fs::write(
        relay.path(),
        format!(
            "{}\n{}\n{}\n",
            relayed(
                "gold_versions_changed_key_share",
                "gold.parcel_real_transaction",
                &held
            ),
            relayed_record("gold.example_a_child_committed", &measured("1")),
            relayed_record("gold.example_a_child_committed", &measured("2")),
        ),
    )?;
    let path = relay.path().to_owned();
    relay.take()?;
    assert!(!path.exists(), "the relay file goes with the relay");
    assert_eq!(
        recorded(&asset_key("gold.example_a_child_committed")),
        [("snapshot_id".to_owned(), json!("2"))],
        "the run reports the child's last commit of the table"
    );

    let mut command = std::process::Command::new("true");
    let relay = child_of_the_run(&mut command);
    std::fs::write(
        relay.path(),
        "{\"table\": \"gold.parcel_real_transaction\"}\n",
    )?;
    assert!(relay.take().is_err(), "a line that is neither is refused");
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
fn what_a_run_records_of_a_table_is_on_its_asset_the_last_commit_winning() {
    record(
        "silver.recorded_example",
        [("current_records".to_owned(), json!(10))],
    );
    record(
        "silver.recorded_example",
        [("current_records".to_owned(), json!(12))],
    );
    assert_eq!(
        recorded("iceberg/silver/recorded_example"),
        vec![("current_records".to_owned(), json!(12))]
    );
    assert!(recorded("iceberg/silver/never_recorded").is_empty());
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
