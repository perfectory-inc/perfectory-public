//! One collection run: the datasets a lane names of one source, each planned, fetched and landed.

use anyhow::{bail, Context as _};
use chrono::Utc;
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_publisher_core::{ledger_pool, pipes};
use foundation_shared_kernel::settings;

use crate::{
    bronze::Bronze,
    bronze_object_storage::{
        live_write_bronze_object_storage_from_env, live_write_target_preflight,
    },
    http::Http,
    seen::Seen,
    source::Source,
    sources,
};

/// Collects the datasets `FOUNDATION_PLATFORM_COLLECT_DATASETS` names of the source `FOUNDATION_PLATFORM_COLLECT_SOURCE`.
///
/// # Errors
/// The settings are wrong or the ledger is out of reach. A dataset that fails does not stop the others: the run ends
/// failed and names each.
pub async fn run() -> anyhow::Result<()> {
    let (spec, make) = sources::named(&settings::required("FOUNDATION_PLATFORM_COLLECT_SOURCE")?)?;
    let datasets = spec.selected(&settings::required("FOUNDATION_PLATFORM_COLLECT_DATASETS")?)?;
    live_write_target_preflight().context("the collection may not write to this target")?;
    let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let storage = live_write_bronze_object_storage_from_env().await?;
    let http = Http::new(&spec, &spec.base_url)?;
    let at = Utc::now();
    let (mut landed, mut failed) = (0, Vec::new());
    for dataset in datasets {
        let seen = Seen::load(&pool, &spec.bronze_source(dataset)?).await?;
        let mut out = Bronze::new(&spec, dataset, seen, &ledger, storage.as_ref(), at);
        for failure in collect(&make(dataset), &http, &mut out).await {
            failed.push(format!("{}: {failure}", dataset.slug));
        }
        landed += out.landed();
    }
    if !failed.is_empty() {
        bail!(
            "{} of the collection failed: {}",
            failed.len(),
            failed.join("; ")
        );
    }
    pipes::outcome(if landed == 0 { "unchanged" } else { "changed" }, None);
    Ok(())
}

/// Runs `sources` one after another into `out` and returns what failed. A failure stops neither the tasks nor the
/// sources after it, and the next run asks it again.
pub async fn collect(
    sources: &[Box<dyn Source>],
    http: &Http,
    out: &mut Bronze<'_>,
) -> Vec<String> {
    let mut failed = Vec::new();
    let mut fail = |what: &str, error: &anyhow::Error| {
        tracing::error!(what, error = %format!("{error:#}"), "collection failed");
        failed.push(format!("{what}: {error:#}"));
    };
    for source in sources {
        let tasks = match source.plan(&out.seen, http).await {
            Ok(tasks) => tasks,
            Err(error) => {
                fail("plan", &error);
                continue;
            }
        };
        for task in &tasks {
            if let Err(error) = source.fetch(task, http, out).await {
                fail(&task.0, &error);
            }
        }
    }
    failed
}
