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
