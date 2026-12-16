use std::process::Command;

use super::{child, remove_parcel_files};

#[test]
fn a_step_never_sees_the_pipes_bootstrap_so_only_the_run_reports() {
    for name in foundation_publisher_core::pipes::BOOTSTRAP_ENV {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(format!("test -z \"${name}\""))
            .env(name, "/tmp/messages");
        assert!(child(command, "a step").is_ok(), "{name} reached the step");
    }
    let mut failing = Command::new("sh");
    failing.args(["-c", "exit 3"]);
    assert!(child(failing, "a step").is_err());
}

#[test]
fn a_step_hands_the_run_the_acceptance_gates_it_judged() {
    // The run takes each verdict as its own (`pipes::gate_verdict`), which refuses a gate the list
    // does not name for the table: so the step's line reached the run.
    let line = r#"{"gate":"real_transaction_unmasked_lot_link","table":"silver.legal_dong_code","passed":true,"entries":{}}"#;
    let mut command = Command::new("sh");
    command.arg("-c").arg(format!(
        "printf '%s\\n' '{line}' >> \"${}\"",
        foundation_publisher_core::pipes::GATE_RELAY_ENV
    ));
    let taken = child(command, "a step");
    assert!(
        taken.as_ref().is_err_and(|error| format!("{error:#}")
            .contains("real_transaction_unmasked_lot_link judged silver.legal_dong_code")),
        "{taken:?}"
    );
}

#[test]
fn only_the_parcel_files_are_removed() -> anyhow::Result<()> {
    let pair = tempfile::tempdir()?;
    for name in [
        "parcels-0.jsonl",
        "parcels-1.jsonl",
        "requests.json",
        "parcels.json",
    ] {
        std::fs::write(pair.path().join(name), "")?;
    }
    remove_parcel_files(pair.path())?;
    let mut left = std::fs::read_dir(pair.path())?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    left.sort();
    assert_eq!(left, ["parcels.json", "requests.json"]);
    Ok(())
}
