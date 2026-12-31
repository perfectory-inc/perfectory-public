//! One collection run: the datasets a lane names of one source, each planned, fetched and landed.

use std::{collections::BTreeSet, path::PathBuf};

use anyhow::{bail, ensure, Context as _};
use chrono::{DateTime, SecondsFormat, Utc};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_outbox::ObjectStorageService;
use foundation_publisher_core::{
    ledger_pool, pipes,
    provider_outcome::{self, Stopped},
    public_data_control_support::bronze_force_refetch_enabled,
};
use foundation_shared_kernel::settings;
use serde_json::json;
use sqlx::PgPool;

use crate::{
    bronze::Bronze,
    bronze_object_storage::{
        live_write_bronze_object_storage_from_env,
        live_write_bronze_streaming_object_storage_from_env, live_write_target_preflight,
    },
    content_spool::SpoolDir,
    http::Http,
    lane,
    media_store::MediaStore,
    mode::{
        posts::{self, walk},
        releases::{distinct, newest_first, receive, Catalogue, Spool},
        windows,
    },
    seen::{Rule, Seen},
    source::Source,
    sources::{self, code_go_kr, court_auction, ilis, Make},
    spec::{Dataset, FileFormat, Files, Mode, Spec},
};

/// Collects the datasets `FOUNDATION_PLATFORM_COLLECT_DATASETS` names of the source `FOUNDATION_PLATFORM_COLLECT_SOURCE`.
///
/// # Errors
/// The settings are wrong or the ledger is out of reach. A dataset that fails does not stop the others: the run ends
/// failed and names each.
pub async fn run() -> anyhow::Result<()> {
    let (spec, kind) = sources::named(&settings::required("FOUNDATION_PLATFORM_COLLECT_SOURCE")?)?;
    let datasets = spec.selected(&settings::required("FOUNDATION_PLATFORM_COLLECT_DATASETS")?)?;
    let count_only = settings::one_switch("FOUNDATION_PLATFORM_COLLECT_COUNT_ONLY")? == Some(true);
    if count_only {
        let boards = datasets.iter().all(|it| matches!(it.mode, Mode::Posts(_)));
        ensure!(boards, "only the posts of a board are counted unread");
    }
    live_write_target_preflight().context("the collection may not write to this target")?;
    let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let storage = live_write_bronze_object_storage_from_env().await?;
    let http = Http::new(&spec, &spec.base_url)?;
    let at = Utc::now();
    let mut held = Held::default();
    if let Make::Feed(make) = kind {
        let feed = make(&spec)?;
        let mut outs = Vec::new();
        for dataset in datasets {
            let seen = seen_of(&pool, &spec, dataset, storage.as_ref(), kind).await?;
            let out = Bronze::new(&spec, dataset, seen, &ledger, storage.as_ref(), at);
            outs.push((dataset.windows()?, out));
        }
        let failed = windows::walk(feed.as_ref(), spec.windows()?, &http, &mut outs).await;
        outs.iter().for_each(|(_, out)| held.add(out));
        return end(&held, failed);
    }
    if matches!(kind, Make::Site) {
        return screens(&spec, &datasets, &pool, &ledger, storage.as_ref(), at).await;
    }
    let regions = match kind {
        Make::Regions(_) => Some(code_go_kr::regions(&pool, &ledger, at).await?),
        _ => None,
    };
    let streaming = match &spec.media {
        Some(_) => Some(live_write_bronze_streaming_object_storage_from_env().await?),
        None => None,
    };
    let zipped = zipped_editions(&spec, &datasets)?;
    let (mut failed, mut counted) = (Vec::new(), Vec::new());
    for dataset in datasets {
        let seen = seen_of(&pool, &spec, dataset, storage.as_ref(), kind).await?;
        let mut out = Bronze::new(&spec, dataset, seen, &ledger, storage.as_ref(), at);
        if let (true, Mode::Posts(posts)) = (count_only, &dataset.mode) {
            let board = kind.board(dataset, at)?;
            let owed = posts::count(board.as_ref(), posts, &http, &out).await?;
            counted.push(format!("{owed} of {}", dataset.slug));
            continue;
        }
        out.media = streaming.as_deref().map(|stream| MediaStore {
            head: storage.as_ref(),
            stream,
        });
        let failures = match (kind, &dataset.mode) {
            (_, Mode::Posts(posts)) => {
                let mut kept = match &posts.kept_in {
                    Some(list) => {
                        let list = spec.datasets.get(list).context("kept in no dataset")?;
                        let seen = seen_of(&pool, &spec, list, storage.as_ref(), kind).await?;
                        Some(Bronze::new(
                            &spec,
                            list,
                            seen,
                            &ledger,
                            storage.as_ref(),
                            at,
                        ))
                    }
                    None => None,
                };
                let board = kind.board(dataset, at)?;
                let walked = walk(board.as_ref(), posts, &http, &mut out, kept.as_mut()).await;
                kept.iter().for_each(|kept| held.add(kept));
                match walked {
                    Err(error) if waits_for_the_owner(&error) => return Ok(()),
                    Err(error) => vec![("posts".to_owned(), error)],
                    Ok(()) => Vec::new(),
                }
            }
            (Make::Board(_) | Make::Feed(_) | Make::Site, _) => {
                bail!("{} is of another shape than its source", dataset.slug)
            }
            (Make::Answers(make, _), _) => {
                let listed = match &dataset.answers()?.asked_of {
                    Some(list) => {
                        let list = spec.datasets.get(list).context("asked of no dataset")?;
                        Some(seen_of(&pool, &spec, list, storage.as_ref(), kind).await?)
                    }
                    None => None,
                };
                let sources = make(&spec, dataset, &out.seen, listed.as_ref(), at)?;
                collect(&sources, &http, &mut out).await
            }
            (Make::Sources(make), _) => collect(&make(dataset)?, &http, &mut out).await,
            (Make::Regions(make), _) => {
                let regions = regions.as_ref().context("the regions were read")?;
                collect(&make(&spec, dataset, regions)?, &http, &mut out).await
            }
            (Make::Codes(make, _), _) => {
                match ilis::codes(&pool, &ledger, storage.as_ref(), &spec, dataset, at).await {
                    Ok(codes) => collect(&make(dataset, codes)?, &http, &mut out).await,
                    Err(error) => vec![("plan".to_owned(), error)],
                }
            }
            (Make::Catalogue(make), _) => {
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
        held.add(&out);
    }
    if count_only {
        // It received nothing, so it must not read as a collection.
        let counted = counted.join(", ");
        pipes::not_ready(&format!("a run that reads the posts it counted: {counted}"));
        pipes::outcome("waiting", None);
        return Ok(());
    }
    if !zipped.is_empty() {
        // Also when nothing landed: what an earlier run left unmeasured is measured now.
        let measured = lane::measured(&zipped).await?;
        tracing::info!(%measured, "measured the ZIPs");
    }
    end(&held, failed)
}

/// The sources of `datasets` whose files are ZIPs, each an edition: a load tells the edition by the names inside, and
/// refuses the source while one ZIP is not measured.
fn zipped_editions(spec: &Spec, datasets: &[&Dataset]) -> anyhow::Result<BTreeSet<String>> {
    datasets
        .iter()
        .filter(|dataset| {
            matches!(
                dataset.mode,
                Mode::Files(Files {
                    format: FileFormat::Zip,
                    ..
                })
            )
        })
        .map(|dataset| spec.bronze_source(dataset))
        .collect()
}

/// Collects a site asked as its own screens ask it, on browser sessions.
#[cfg(unix)]
async fn screens(
    spec: &Spec,
    datasets: &[&Dataset],
    pool: &PgPool,
    ledger: &PgBronzeIngestUnitOfWork,
    storage: &dyn ObjectStorageService,
    at: chrono::DateTime<Utc>,
) -> anyhow::Result<()> {
    let sessions = court_auction::sessions(spec, &spec.base_url)?;
    let streaming = live_write_bronze_streaming_object_storage_from_env().await?;
    let (mut outs, mut failed) = (court_auction::Outs::default(), Failed::new());
    for &dataset in datasets {
        let seen = match seen_of(pool, spec, dataset, storage, Make::Site).await {
            Ok(seen) => seen,
            Err(error) => {
                failed.push((format!("{} seen", dataset.slug), error));
                outs.unknown.insert(dataset.slug.clone());
                Seen::nothing(&dataset.slug)
            }
        };
        let mut out = Bronze::new(spec, dataset, seen, ledger, storage, at);
        out.media = Some(MediaStore {
            head: storage,
            stream: streaming.as_ref(),
        });
        outs.all.insert(dataset.slug.clone(), out);
    }
    failed.extend(court_auction::collect(spec, &sessions, &mut outs, at, Utc::now).await);
    let mut held = Held::default();
    outs.all.values().for_each(|out| held.add(out));
    end(&held, failed)
}

#[cfg(not(unix))]
#[allow(clippy::unused_async)]
async fn screens(
    spec: &Spec,
    _: &[&Dataset],
    _: &PgPool,
    _: &PgBronzeIngestUnitOfWork,
    _: &dyn ObjectStorageService,
    _: chrono::DateTime<Utc>,
) -> anyhow::Result<()> {
    bail!("{} is asked from Linux only (BoringSSL)", spec.provider)
}

/// What Bronze holds of a run's sources as the run leaves them.
#[derive(Default)]
struct Held {
    /// How many objects this run added.
    landed: usize,
    /// When the newest object was collected, by whichever run.
    last: Option<DateTime<Utc>>,
}

impl Held {
    fn add(&mut self, out: &Bronze<'_>) {
        self.landed += out.landed();
        self.last = self.last.max(out.last_landed_at());
    }

    /// The report the lane's data version is read from (`foundation_dagster/lanes.py`): what landed in a run that then
    /// failed is new to the loads at the next run that ends well, whether or not that one lands anything. To the
    /// microsecond, as the ledger keeps it.
    fn summary(&self) -> Option<serde_json::Value> {
        self.last
            .map(|at| json!({"last_landed_at": at.to_rfc3339_opts(SecondsFormat::Micros, true)}))
    }
}

/// Ends the run: with what Bronze holds after it, or as failed.
fn end(held: &Held, failed: Failed) -> anyhow::Result<()> {
    let left = ended(failed)?;
    let word = if held.landed == 0 {
        "unchanged"
    } else {
        "changed"
    };
    pipes::outcome_warned(word, held.summary().as_ref(), left.as_deref());
    Ok(())
}

/// What a run that ends well left for the next one: a provider whose day is spent, or that went quiet, answers it, and
/// nobody has to act.
fn ended(failed: Failed) -> anyhow::Result<Option<String>> {
    let left = failed
        .iter()
        .all(|(_, error)| error.chain().any(|cause| cause.is::<Stopped>()));
    match as_one(failed) {
        Some(error) if left => Ok(Some(format!("{error:#}"))),
        Some(error) => Err(error),
        None => Ok(None),
    }
}

/// What `dataset` gave before.
async fn seen_of(
    ledger: &PgPool,
    spec: &Spec,
    dataset: &Dataset,
    storage: &dyn ObjectStorageService,
    kind: Make,
) -> anyhow::Result<Seen> {
    let source = spec.bronze_source(dataset)?;
    match (kind, &dataset.mode) {
        (_, Mode::Posts(_)) => {
            Seen::load_answers(ledger, &source, storage, Rule::first(posts::told)).await
        }
        (Make::Site, _) => match court_auction::rule(dataset) {
            Some(rule) => Seen::load_answers(ledger, &source, storage, rule).await,
            None => Seen::load(ledger, &source).await,
        },
        (Make::Answers(_, told), _) => {
            let rule = Rule::first(told(dataset.answers()?)?);
            Seen::load_answers(ledger, &source, storage, rule).await
        }
        _ => Seen::load(ledger, &source).await,
    }
}

/// What failed of a run, by name.
pub type Failed = Vec<(String, anyhow::Error)>;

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

#[cfg(test)]
mod tests;
