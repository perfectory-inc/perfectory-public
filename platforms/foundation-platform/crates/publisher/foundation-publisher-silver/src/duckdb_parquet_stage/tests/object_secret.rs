//! A Lakekeeper stage reads the lane's own objects with a secret of its own, under `bronze` and
//! `work` only (incident: B1's land lanes on AWS, 2026-12-03 20:41Z, read their handoff parts with
//! no R2 secret and were answered 404).

use foundation_outbox::object_storage::{R2KeyNamespace, R2ObjectStorageConfig};

use super::super::{fresh_credentials, object_secret};

fn objects(credential_process: Option<&str>) -> R2ObjectStorageConfig {
    R2ObjectStorageConfig {
        bucket_name: "synthetic-bucket".to_owned(),
        endpoint: "https://synthetic.example/".to_owned(),
        region: "auto".to_owned(),
        access_key_id: "listed-key".to_owned(),
        secret_access_key: "listed-secret".to_owned(),
        session_token: Some("listed-token".to_owned()),
        credential_process: credential_process.map(str::to_owned),
        credential_profile: None,
        namespace: R2KeyNamespace::Production,
    }
}

#[test]
fn the_lane_s_objects_are_read_under_bronze_and_work_and_never_tables() -> anyhow::Result<()> {
    let statements = object_secret(&objects(None))?;
    assert!(statements.contains("SCOPE 's3://synthetic-bucket/bronze'"));
    assert!(statements.contains("SCOPE 's3://synthetic-bucket/work'"));
    assert!(!statements.contains("tables"));
    assert!(statements.contains("SESSION_TOKEN 'listed-token'"));
    assert!(statements.contains("ENDPOINT 'synthetic.example'"));
    Ok(())
}

#[test]
fn a_lane_with_a_credential_command_reads_with_the_keys_it_prints_now() -> anyhow::Result<()> {
    let command = r#"printf '{"Version":1,"AccessKeyId":"fresh-key","SecretAccessKey":"fresh-secret","SessionToken":"fresh-token"}'"#;
    let statements = object_secret(&objects(Some(command)))?;
    assert!(statements.contains("KEY_ID 'fresh-key'"));
    assert!(!statements.contains("listed-key"));
    assert!(fresh_credentials("exit 3").is_err());
    Ok(())
}

/// The keys last an hour and a statement may run longer: `DuckDB` renews them itself, by the profile's command.
#[test]
fn a_lane_with_a_profile_leaves_the_keys_to_duckdb() -> anyhow::Result<()> {
    let lane = R2ObjectStorageConfig {
        credential_profile: Some("lakehouse-reader".to_owned()),
        ..objects(Some("exit 3"))
    };
    let statements = object_secret(&lane)?;
    assert!(statements.contains(
        "PROVIDER credential_chain, CHAIN 'process', PROFILE 'lakehouse-reader', REFRESH auto, "
    ));
    assert!(statements.contains("ENDPOINT 'synthetic.example'"));
    assert!(statements.contains("SCOPE 's3://synthetic-bucket/work'"));
    assert!(!statements.contains("KEY_ID"), "no key is in the statement");
    Ok(())
}
