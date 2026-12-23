use std::time::Duration;

use identity_policy_worker::{PublisherEndpoint, WorkerConfig, WorkerOptions};

use clap::Parser as _;

use super::{check_worker_readiness, Cli};

#[test]
fn healthcheck_mode_is_explicit() -> anyhow::Result<()> {
    assert!(Cli::try_parse_from(["identity-policy-worker", "--healthcheck"])?.healthcheck);
    assert!(!Cli::try_parse_from(["identity-policy-worker"])?.healthcheck);
    assert!(Cli::try_parse_from(["identity-policy-worker", "run"]).is_err());
    Ok(())
}

#[tokio::test]
async fn healthcheck_rejects_an_unreachable_database() -> anyhow::Result<()> {
    let config = readiness_config("postgres://identity_policy_worker:unused@127.0.0.1:1/identity")?;

    assert!(check_worker_readiness(&config).await.is_err());
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated Identity database"]
async fn healthcheck_accepts_a_reachable_migrated_database() -> anyhow::Result<()> {
    let database_url = std::env::var("IDENTITY_PROVISIONER_TEST_DATABASE_URL")?;
    let config = readiness_config(&database_url)?;

    check_worker_readiness(&config).await
}

fn readiness_config(database_url: &str) -> anyhow::Result<WorkerConfig> {
    Ok(WorkerConfig {
        database_url: database_url.to_owned(),
        endpoint: PublisherEndpoint::parse("http://127.0.0.1:19090/identity-events")?,
        poll_interval: Duration::from_secs(1),
        publish_timeout: Duration::from_secs(1),
        repository_timeout: Duration::from_millis(200),
        worker_options: WorkerOptions {
            worker_id: "healthcheck-test".to_owned(),
            batch_size: 1,
            lease_duration: Duration::from_secs(10),
            base_backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(2),
        },
    })
}
