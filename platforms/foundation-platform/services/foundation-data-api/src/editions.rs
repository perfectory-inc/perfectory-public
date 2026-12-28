//! The edition of the parcels a task answers from, and the next one it has open beside it.
//!
//! The parcel gateway tells anyone which is in service (`serving_edition`). A task begins with the one its init left; the
//! switch then names the next one before it is in service, and the task takes its copies and opens them on the same
//! engine, under one memory limit. Every answer says so in a header, so the switch knows when no task has anything left to
//! open: from then on putting it in service is giving the next request to another router. A request ends on the edition
//! it began with.
//!
//! What cannot be read or opened is told and asked again; the edition in service answers meanwhile.

use std::{collections::BTreeMap, time::Duration};

use axum::{
    extract::Request,
    http::{HeaderName, HeaderValue},
    response::Response,
    Router,
};
use foundation_outbox::object_storage::{
    keep_editions_in, write_record, DEAL_YEARS, FACTORY_POINTS, PARCEL_COPY,
};
use foundation_publisher_core::serving_edition::{self, Edition, ServingEdition};
use foundation_publisher_silver::process_memory::ecs_task_headroom;
use foundation_shared_kernel::panics::in_background;
use tokio::{sync::watch, task::AbortHandle};
use tower::ServiceExt as _;

use crate::{copy, router, AppState, Places};

/// How often the gateway is asked for the edition file; it holds the file for longer itself.
const ASK_EVERY: Duration = Duration::from_secs(15);

/// What a request is given to.
#[derive(Clone)]
struct Doors {
    in_service: Router,
    /// The name of the edition open beside it.
    next: Option<HeaderValue>,
}

/// The editions a task has open, and the loops that take their newer copies.
struct Editions {
    /// Where those come from; a run without it has the copies on its volume alone.
    store: Option<copy::Store>,
    in_service: AppState,
    next: Option<AppState>,
    /// By the place of the copies each loop takes.
    following: BTreeMap<String, AbortHandle>,
    doors: watch::Sender<Doors>,
}

/// The routes over `state`, then over the edition the parcel gateway says is in service, each with the newer copies its
/// lanes leave in `store`.
///
/// # Errors
/// The contract names no header.
pub fn follow(state: AppState, store: Option<copy::Store>) -> anyhow::Result<Router> {
    // An edition is of the whole nation's copies.
    let of_editions = store.is_some() && state.scope.is_empty();
    let (mut editions, app) = Editions::over(state, store)?;
    for (copy, source) in editions.in_service.copies() {
        editions.take_newer(copy, source);
    }
    if of_editions {
        in_background(editions.keep());
    }
    Ok(app)
}

impl Editions {
    /// Those of a task that has `state` open alone, and the routes over whichever is in service.
    fn over(state: AppState, store: Option<copy::Store>) -> anyhow::Result<(Self, Router)> {
        let header = HeaderName::from_bytes(serving_edition::policy()?.next_header.as_bytes())?;
        let (doors, open) = watch::channel(Doors {
            in_service: router(state.clone()),
            next: None,
        });
        let app = Router::new().fallback(move |request: Request| {
            let Doors { in_service, next } = open.borrow().clone();
            let next = next.map(|next| (header.clone(), next));
            async move {
                let Ok(mut response): Result<Response, _> = in_service.oneshot(request).await;
                response.headers_mut().extend(next);
                response
            }
        });
        let editions = Self {
            store,
            in_service: state,
            next: None,
            following: BTreeMap::new(),
            doors,
        };
        Ok((editions, app))
    }

    /// Keeps open what the edition file names, for as long as the service runs.
    async fn keep(mut self) {
        let mut asked = tokio::time::interval(ASK_EVERY);
        asked.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            asked.tick().await;
            match serving_edition::read().await {
                Ok(Some(file)) => self.settle(&file).await,
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "the edition in service stays");
                }
            }
        }
    }

    /// Makes the editions `file` names in service and next the open ones, and lets go of every other's copies.
    async fn settle(&mut self, file: &ServingEdition) {
        if !self.in_service.is_of(&file.in_service) {
            self.open_beside(&file.in_service).await;
            if let Some(next) = self.next.take_if(|next| next.is_of(&file.in_service)) {
                self.in_service = next;
                self.show();
                tracing::info!(edition = %file.in_service.name, "another edition is in service");
                // Where a container started again in its task reads which copies are in service.
                let left = self.in_service.dir.join(&self.in_service.files.edition);
                if let Err(error) = write_record(&file.in_service, &left) {
                    tracing::warn!(%error, "a restart would not find the edition in service");
                }
            }
        }
        match &file.next {
            Some(next) => self.open_beside(next).await,
            None => self.close_next(),
        }
        if let Err(error) = self.let_go(file) {
            tracing::warn!(
                error = format!("{error:#}"),
                "an edition no longer open keeps its copies"
            );
        }
    }

    /// Opens `edition` beside the one in service, in the place of any other there.
    async fn open_beside(&mut self, edition: &Edition) {
        if self.next.as_ref().is_some_and(|next| next.is_of(edition)) {
            return;
        }
        self.close_next();
        match self.open(edition).await {
            Ok(next) => {
                self.next = Some(next);
                self.show();
                // Two editions share one engine's memory limit; this says what that leaves the task.
                let headroom = tokio::task::spawn_blocking(ecs_task_headroom).await;
                tracing::info!(edition = %edition.name, task_headroom_bytes = ?headroom.ok().flatten(), "an edition is open beside the one in service");
            }
            Err(error) => {
                tracing::warn!(edition = %edition.name, error = format!("{error:#}"), "an edition was not opened");
            }
        }
    }

    /// The state of `edition`, every copy the one in service has not at the same place taken and open.
    async fn open(&mut self, edition: &Edition) -> anyhow::Result<AppState> {
        let state = self.in_service.of_edition(edition)?;
        let held = self.in_service.copies().map(|(_, held)| held.kind.name);
        let mut taken = Vec::new();
        for (copy, source) in state.copies() {
            if !held.contains(&source.kind.name) {
                copy::take(&copy, self.store.as_ref(), &source).await?;
                taken.push((copy, source));
            }
        }
        for (copy, source) in taken {
            self.take_newer(copy, source);
        }
        Ok(state)
    }

    fn close_next(&mut self) {
        if self.next.take().is_some() {
            self.show();
            self.stop_unread();
        }
    }

    /// Gives the next request to what is open now.
    fn show(&self) {
        let next = self.next.as_ref().and_then(|next| next.named.clone());
        self.doors.send_replace(Doors {
            in_service: router(self.in_service.clone()),
            next: next.map(|(_, name)| name),
        });
    }

    /// Takes the newer copies of `source` into `copy` until no open edition reads them ([`Self::stop_unread`]).
    fn take_newer(&mut self, copy: copy::Copy, source: copy::Source) {
        let Some(store) = self.store.clone() else {
            return;
        };
        let place = source.kind.name.clone().into_owned();
        let following = in_background(copy::follow(copy, store, source));
        self.following.insert(place, following.abort_handle());
    }

    /// Ends the loops of the copies no open edition reads.
    fn stop_unread(&mut self) {
        let open = std::iter::once(&self.in_service).chain(&self.next);
        let read: Vec<_> = open
            .flat_map(|state| state.copies().map(|(_, source)| source.kind.name))
            .collect();
        self.following.retain(|place, following| {
            let read = read.iter().any(|read| read == place);
            if !read {
                following.abort();
            }
            read
        });
    }

    /// Ends the loops and clears the volume of every copy that is neither in service nor of an edition `file` has the task
    /// open.
    fn let_go(&mut self, file: &ServingEdition) -> anyhow::Result<()> {
        self.stop_unread();
        let named = std::iter::once(&file.in_service).chain(&file.next);
        let named = named
            .map(|edition| Places::of(Some(edition)))
            .collect::<Result<Vec<_>, _>>()?;
        let AppState {
            copies_from,
            dir,
            files,
            ..
        } = &self.in_service;
        let kept = || std::iter::once(&**copies_from).chain(&named);
        let parcels: Vec<_> = kept()
            .map(|places| places.parcels.edition_of(&PARCEL_COPY))
            .collect();
        let deal_years: Vec<_> = kept()
            .map(|places| places.deal_years.edition_of(&DEAL_YEARS))
            .collect();
        let factory_points: Vec<_> = kept()
            .map(|places| places.factory_points.edition_of(&FACTORY_POINTS))
            .collect();
        keep_editions_in(dir, &files.parcels, &parcels)?;
        keep_editions_in(dir, &files.deals_by_year, &deal_years)?;
        keep_editions_in(dir, &files.factory_points, &factory_points)?;
        Ok(())
    }
}

impl AppState {
    /// Whether it is what `edition` says, its name and its places both.
    fn is_of(&self, edition: &Edition) -> bool {
        self.edition.as_deref() == Some(edition)
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, path::Path};

    use axum::body::{to_bytes, Body};
    use serde_json::{json, Value};

    use super::*;
    use crate::DataApiSettings;

    type Outcome = Result<(), Box<dyn Error>>;

    /// One edition's copies in `dir`, the name of each with `ending`, as a task keeps them; its one 시도 is called `sido`.
    fn write_copies(dir: &Path, ending: &str, sido: &str) -> Outcome {
        let open = |file: String| duckdb::Connection::open(dir.join(file));
        open(format!("parcels{ending}.duckdb"))?.execute_batch(&format!(
            "CREATE TABLE parcel_codes (n INT); CREATE TABLE place_current (n INT); \
             CREATE TABLE place_versions (n INT); CREATE TABLE place_of_code (n INT); \
             CREATE TABLE road_addresses (n INT); \
             CREATE TABLE region_moves (code VARCHAR, current_code VARCHAR, status VARCHAR); \
             CREATE TABLE regions AS SELECT '9900000000' AS code, '{sido}' AS name, '{sido}' AS full_name, \
               NULL::DOUBLE AS lat, NULL::DOUBLE AS lon;"
        ))?;
        open(format!("factory-points{ending}.duckdb"))?.execute_batch(
            "CREATE TABLE factory_points (n INT); CREATE TABLE factory_regions (n INT);",
        )?;
        let years = dir.join(format!("deals-by-year{ending}"));
        std::fs::create_dir(&years)?;
        let mut parts = serde_json::Map::new();
        for kind in ["commercial", "factory", "land"] {
            duckdb::Connection::open(years.join(format!("{kind}.part")))?
                .execute_batch(&format!("CREATE TABLE {kind} (n INT);"))?;
            parts.insert(
                format!("{kind}-2099"),
                json!({"key": kind, "sha256": kind, "bytes": 1, "previous": null}),
            );
        }
        std::fs::write(
            years.join("parts.json"),
            json!({ "parts": parts }).to_string(),
        )?;
        Ok(())
    }

    /// An edition whose records are at places of their own, each with `ending`.
    fn edition(name: &str, ending: &str) -> Value {
        let files: serde_json::Map<_, _> = ["parcels", "deals-by-year", "factory-points"]
            .iter()
            .map(|kind| {
                (
                    format!("data-api/{kind}"),
                    json!(format!("copies/all/{kind}{ending}.json")),
                )
            })
            .collect();
        json!({"edition": name, "files": files})
    }

    fn file_of(in_service: &Value, next: Option<&Value>) -> anyhow::Result<ServingEdition> {
        let mut file = in_service.clone();
        file["schema_version"] = json!(1);
        file["switched_at_utc"] = json!("2099-12-01T00:00:00Z");
        file["next"] = json!(next);
        file["previous"] = Value::Null;
        ServingEdition::parse(file.to_string().as_bytes())
    }

    fn state_in(dir: &Path) -> anyhow::Result<AppState> {
        AppState::open(&DataApiSettings {
            listen: "127.0.0.1:0".to_owned(),
            search_url: "http://127.0.0.1:9".to_owned(),
            serving_dir: dir.to_string_lossy().into_owned(),
            copy_store: None,
            copy_region: None,
            copy_prefix: None,
            sido: Vec::new(),
            documents_url: None,
            release: None,
        })
    }

    /// What `app` calls the one 시도, the edition it says that is of and the one it says is open beside it.
    async fn ask(app: &Router) -> Result<[String; 3], Box<dyn Error>> {
        let request = axum::http::Request::get("/v1/regions").body(Body::empty())?;
        let answer = app.clone().oneshot(request).await?;
        let policy = serving_edition::policy()?;
        let [edition, next] = [&policy.header, &policy.next_header].map(|name| {
            let named = answer.headers().get(name.as_str());
            let named = named.map(HeaderValue::as_bytes).unwrap_or_default();
            String::from_utf8_lossy(named).into_owned()
        });
        let body: Value = serde_json::from_slice(&to_bytes(answer.into_body(), 1 << 20).await?)?;
        let sido = body["regions"][0]["name"].as_str().ok_or("no 시도")?;
        Ok([sido.to_owned(), edition, next])
    }

    #[tokio::test]
    async fn the_next_edition_is_open_before_a_request_is_given_to_it() -> Outcome {
        let volume = tempfile::tempdir()?;
        let dir = volume.path();
        std::fs::write(dir.join("search.key"), "synthetic")?;
        std::fs::write(
            dir.join("said-names.json"),
            json!({"names": {}, "names-31": {}}).to_string(),
        )?;
        write_copies(dir, "", "앞")?;
        let (mut editions, app) = Editions::over(state_in(dir)?, None)?;
        assert_eq!(ask(&app).await?, ["앞", "", ""]);

        // The first edition names the places the copies always had: nothing is opened again.
        let first = edition("209911-30", "");
        editions.settle(&file_of(&first, None)?).await;
        assert_eq!(ask(&app).await?, ["앞", "209911-30", ""]);

        let second = edition("209912-31", "-31");
        editions.settle(&file_of(&first, Some(&second))?).await;
        assert_eq!(
            ask(&app).await?,
            ["앞", "209911-30", ""],
            "its copies are not there yet"
        );
        write_copies(dir, "-31", "뒤")?;
        editions.settle(&file_of(&first, Some(&second))?).await;
        assert_eq!(ask(&app).await?, ["앞", "209911-30", "209912-31"]);
        // Withdrawn, and named again.
        editions.settle(&file_of(&first, None)?).await;
        assert_eq!(ask(&app).await?, ["앞", "209911-30", ""]);
        for copy in ["parcels-31.duckdb", "deals-by-year-31"] {
            assert!(!dir.join(copy).exists(), "{copy}");
        }
        write_copies(dir, "-31", "뒤")?;
        editions.settle(&file_of(&first, Some(&second))?).await;
        assert_eq!(ask(&app).await?, ["앞", "209911-30", "209912-31"]);

        editions.settle(&file_of(&second, None)?).await;
        assert_eq!(ask(&app).await?, ["뒤", "209912-31", ""]);
        assert!(!dir.join("parcels.duckdb").exists());
        // A container started again in its task goes on with it.
        drop((editions, app));
        let (mut editions, app) = Editions::over(state_in(dir)?, None)?;
        assert_eq!(ask(&app).await?, ["뒤", "209912-31", ""]);

        // The engine was given no names of this one: the task cannot answer from it.
        let third = edition("210001-32", "-32");
        write_copies(dir, "-32", "없음")?;
        editions.settle(&file_of(&second, Some(&third))?).await;
        editions.settle(&file_of(&third, None)?).await;
        assert_eq!(ask(&app).await?, ["뒤", "209912-31", ""]);
        Ok(())
    }
}
