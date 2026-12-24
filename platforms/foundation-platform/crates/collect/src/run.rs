//! One collection run: the datasets a lane names of one source, each planned, fetched and landed.

use std::path::PathBuf;

use anyhow::Context as _;
use chrono::Utc;
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_publisher_core::{
    ledger_pool, pipes, provider_outcome, public_data_control_support::bronze_force_refetch_enabled,
};
use foundation_shared_kernel::settings;

use crate::{
    bronze::Bronze,
    bronze_object_storage::{
        live_write_bronze_object_storage_from_env,
        live_write_bronze_streaming_object_storage_from_env, live_write_target_preflight,
    },
    content_spool::SpoolDir,
    http::Http,
    mode::releases::{distinct, newest_first, receive, Catalogue, Spool},
    seen::Seen,
    source::Source,
    sources::{self, code_go_kr, Make},
    spec::Dataset,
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
    let regions = match make {
        Make::Regions(_) => Some(code_go_kr::regions(&pool, &ledger, at).await?),
        _ => None,
    };
    let (mut landed, mut failed) = (0, Vec::new());
    for dataset in datasets {
        let seen = Seen::load(&pool, &spec.bronze_source(dataset)?).await?;
        let mut out = Bronze::new(&spec, dataset, seen, &ledger, storage.as_ref(), at);
        let failures = match make {
            Make::Sources(make) => collect(&make(dataset)?, &http, &mut out).await,
            Make::Regions(make) => {
                let regions = regions.as_ref().context("the regions were read")?;
                collect(&make(&spec, dataset, regions)?, &http, &mut out).await
            }
            Make::Catalogue(make) => {
                match every_release(make(&spec)?.as_ref(), dataset, &mut out).await {
                    Err(error) if waits_for_the_owner(&error) => return Ok(()),
                    Err(error) => vec![("plan".to_owned(), error)],
                    Ok(failures) => failures,
                }
            }
        };
        failed.extend(
            failures
                .into_iter()
                .map(|(what, error)| (format!("{} {what}", dataset.slug), error)),
        );
        landed += out.landed();
    }
    if let Some(error) = as_one(failed) {
        return Err(error);
    }
    pipes::outcome(if landed == 0 { "unchanged" } else { "changed" }, None);
    Ok(())
}

/// What failed of a run, by name.
type Failed = Vec<(String, anyhow::Error)>;

/// What failed as one error, of the provider's own class when the provider is behind every failure: the run then ends as
/// one whose provider did not serve, or as one that is not worth asking again soon. Each failure is in the log.
#[must_use]
pub fn as_one(mut failed: Failed) -> Option<anyhow::Error> {
    if failed.is_empty() {
        return None;
    }
    let names: Vec<_> = failed.iter().map(|(what, _)| what.as_str()).collect();
    let names = format!("{} did not land: {}", failed.len(), names.join(", "));
    let ours = failed
        .iter()
        .position(|(_, error)| {
            provider_outcome::provider_side(error).is_none() && !provider_outcome::is_stop(error)
        })
        .unwrap_or(0);
    Some(failed.swap_remove(ours).1.context(names))
}

/// Receives every release `from` lists of `dataset` that Bronze lacks, and returns what failed.
async fn every_release(
    from: &dyn Catalogue,
    dataset: &Dataset,
    out: &mut Bronze<'_>,
) -> anyhow::Result<Failed> {
    let mut files = from.list(dataset).await?;
    distinct(&files)?;
    // The provider may change a file's bytes under the same number and day; a person then asks for all of them again.
    let again = bronze_force_refetch_enabled()?;
    // A file only the provider's own agent gives has a lane of its own.
    files.retain(|file| !file.by_agent && (again || file.held(&out.seen).is_none()));
    newest_first(&mut files, |file| file);
    let storage = live_write_bronze_streaming_object_storage_from_env().await?;
    let work = PathBuf::from(settings::required(
        "FOUNDATION_PLATFORM_COLLECT_OUTPUT_DIR",
    )?);
    let spool = Spool {
        dir: SpoolDir::open(&work.join("spool"))?,
        storage: storage.as_ref(),
    };
    receive(&files, from, &spool, out).await
}

/// Whether the provider refuses the account until its owner acts on the site. The run then ends as one that waits: no
/// later run of this release clears it.
pub fn waits_for_the_owner(error: &anyhow::Error) -> bool {
    let Some((line, code)) = provider_outcome::provider_side(error) else {
        return false;
    };
    let waits = code == provider_outcome::PROVIDER_ACCOUNT_ACTION_EXIT_CODE;
    if waits {
        // What opens the provider's account alert.
        eprintln!("{line}");
        pipes::not_ready("the owner's action on the provider's site: it refused the account");
        pipes::outcome("waiting", None);
    }
    waits
}

/// Runs `sources` one after another into `out` and returns what failed. A failure stops neither the tasks nor the
/// sources after it, unless the provider will answer none of the source's; the next run asks it again.
pub async fn collect(sources: &[Box<dyn Source>], http: &Http, out: &mut Bronze<'_>) -> Failed {
    let mut failed = Vec::new();
    let mut fail = |what: &str, error: anyhow::Error| {
        tracing::error!(what, error = %format!("{error:#}"), "collection failed");
        failed.push((what.to_owned(), error));
    };
    for source in sources {
        let tasks = match source.plan(out, http).await {
            Ok(tasks) => tasks,
            Err(error) => {
                fail("plan", error);
                continue;
            }
        };
        for task in &tasks {
            if let Err(error) = source.fetch(task, http, out).await {
                let stop = provider_outcome::is_stop(&error);
                fail(&task.0, error);
                if stop {
                    break;
                }
            }
        }
    }
    failed
}
