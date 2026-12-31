//! The switch of the edition every door answers from (`serving_edition`), the last step of the parcel lane's run.
//!
//! A release of the place registry starts every table of the parcels again, and each door builds its part of the new
//! edition beside the one in service: every by-PNU lane a list of its own, the data API's lanes their files, the map the
//! list of its tiles. When all of them are there and none shows a parcel the documents lack, the edition file is written
//! once and every door changes. Until then nothing does and the lane is not ready, so the waiting tick asks again; no
//! person approves it.
//!
//! By hand (`switch-parcel-edition`) it writes the first file, before which every list is where it always was, once every
//! door has answered from here as the switch will need (its dry run also compares the tables as the switch will: as they
//! stand, and one being built again as far as it is built; that alone once there is a file, so the next edition's are
//! compared before anything is baked from them), and goes back to the edition before the one in service. The
//! lane then leaves the one it went back from alone, and says it is held, until a person lets it go, after which it is
//! compared as any newer one, or the next release comes.

use std::{
    collections::BTreeMap,
    net::SocketAddr,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context as _};
use foundation_outbox::object_storage::{
    ConditionalWrite, ObjectStorageService as _, ObjectWriteMode, PutObjectRequest,
    R2ObjectStorage, ServingFileKind, ServingFileStore, WorkStoreSettings, DEAL_YEARS,
    FACTORY_POINTS, PARCEL_COPY,
};
use foundation_publisher_by_pnu::{
    building_by_pnu_serving_export::section_packs::numbers,
    by_pnu_serving_manifest::ServedManifest,
    by_pnu_serving_pins::{parse_snapshot, past_of, pin, SnapshotPins},
};
use foundation_publisher_core::{
    by_pnu_gateway_contract::ByPnuLane,
    lakehouse_catalog::catalog_from_env,
    partition_states::{settled_snapshot, PartitionStates},
    r2_layout::by_pnu,
    serving_edition::{policy, proof_tile, Edition, ServingEdition},
};
use foundation_publisher_tiles::tile_derivative_object_storage::TileDerivativeR2Config;
use foundation_shared_kernel::{
    ids::VectorTileRuntimeManifestId,
    settings,
    vector_tile_manifest::{
        vector_tile_runtime_manifest_object_key, VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY,
    },
};
use lakehouse_domain::{TableName, GOLD_PLACE_ID_REGISTRY, GOLD_PLACE_NUMBER};
use lakehouse_infrastructure::{
    data_head, iceberg_rest_catalog::rebuild_branch, reader_tag, same_rows, IcebergRestCatalog,
    IcebergSnapshotSummary, SnapshotPin,
};
use serde_json::{json, Value};

use super::{follow, history, lane_env, served_copy, PREFIX};
use crate::{
    edge_copy,
    gold_versions_support::served_edition,
    kind_versions_build::BOUNDARY_SERVED_BUILD,
    parcel_number_gate::{self, Bundle, Door, Found},
};

/// What a person asks for by hand: the first edition file, which edition is before the one in service, or to let go of the
/// one they went back from (by_pnu_rollback.py).
const FIRST: &str = "first_edition";
const PREVIOUS: &str = "previous_edition";
const RELEASE: &str = "release_edition";
/// The files of the data API that hold a parcel's number: an edition has its own of each.
const COPIES: [ServingFileKind; 3] = [PARCEL_COPY, DEAL_YEARS, FACTORY_POINTS];
/// What the first file names its edition by in the place of a release: every release's own then has lists of its own.
const BEFORE_EVERY_RELEASE: i64 = 0;
/// How often the data API is asked what it has open, how long it may take to open an edition (its tasks start with all
/// they serve in a few minutes), and how long one answer.
const ASK_EVERY: Duration = Duration::from_secs(15);
const OPEN_LIMIT: Duration = Duration::from_secs(25 * 60);
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How many times a tile that does not open is asked for.
const TILE_READS: u32 = 3;

/// What the last step of a run did.
pub(super) enum Step {
    /// There is no edition file, or no newer edition to put in service.
    Nothing,
    /// A door has not built its part of the newer one yet.
    Waits(String),
    /// A person went back from the newer one.
    Left(String),
    /// Every door changed: the edition, and what was compared before it.
    Switched(Value),
}

/// What the last release of the place registry asks of the edition file.
#[derive(Debug, Eq, PartialEq)]
enum Due {
    /// An edition of its own.
    Edition,
    /// It is the one in service; the map alone keeps an immutable list, so newer tiles of its parcels are named here.
    Tiles,
    /// A person went back from it.
    Left,
}

fn due(file: &ServingEdition, release: i64) -> anyhow::Result<Due> {
    if file.in_service.registry()? == release {
        return Ok(Due::Tiles);
    }
    let left = file.previous.as_ref().map(Edition::registry).transpose()?;
    Ok(if left == Some(release) {
        Due::Left
    } else {
        Due::Edition
    })
}

/// `<month>-<release>`: the month of the parcel edition the release was made from (`vworld-209912`), and the release.
fn name_of(source_edition: &str, release: i64) -> anyhow::Result<String> {
    let month = source_edition
        .get(source_edition.len().saturating_sub(6)..)
        .filter(|month| month.len() == 6 && month.bytes().all(|digit| digit.is_ascii_digit()))
        .with_context(|| format!("the parcel edition {source_edition:?} ends in no month"))?;
    Ok(format!("{month}-{release}"))
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The table a list names, one of ours: an edition is compared by the tables its lists were baked from.
fn ours(table: &str) -> anyhow::Result<TableName> {
    TableName::known(table).with_context(|| format!("a list names {table}, no table of ours"))
}

/// The newest of `commits` (newest first) made by the time `when`.
fn stood(commits: &[IcebergSnapshotSummary], when: &str) -> anyhow::Result<Option<i64>> {
    let when = chrono::DateTime::parse_from_rfc3339(when)?.timestamp_millis();
    let stood = commits
        .iter()
        .find(|commit| commit.timestamp_ms.is_some_and(|made| made <= when));
    Ok(stood.map(|commit| commit.snapshot_id))
}

fn client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder().timeout(ANSWER_LIMIT).build()?)
}

/// Puts the edition of the last release in service once every door has built its part of it and none shows a parcel the
/// documents lack.
///
/// # Errors
/// A store or the catalog does not answer, two doors differ, or the data API did not open the edition: the one in service
/// stays.
pub(super) async fn settle(work: &Path) -> anyhow::Result<Step> {
    let stores = Stores::open().await?;
    let Some(mut held) = stores.edition().await? else {
        return Ok(Step::Nothing);
    };
    // A run cut between the file and its copy left the tile gateway on the one before.
    edge_copy::keep(&stores.own, &policy()?.object_key).await?;
    held.drop_next(&stores).await?;
    let catalog = catalog_from_env().await?;
    let releases = history(&catalog, GOLD_PLACE_ID_REGISTRY.table_name).await?;
    let release = follow::last_release(&releases)?;
    match due(&held.file, release)? {
        Due::Left => Ok(Step::Left(format!(
            "a person went back from the edition of place release {release} to {}, until {RELEASE}",
            held.file.in_service.name
        ))),
        Due::Tiles => newer_tiles(&stores, &catalog, &releases, held, work).await,
        Due::Edition => {
            let name = name_of(&served_edition(&catalog).await?, release)?;
            newer_edition(&stores, &catalog, &releases, held, (name, release), work).await
        }
    }
}

async fn newer_edition(
    stores: &Stores,
    catalog: &IcebergRestCatalog,
    releases: &[IcebergSnapshotSummary],
    held: Held,
    (name, release): (String, i64),
    work: &Path,
) -> anyhow::Result<Step> {
    let in_service = &held.file.in_service;
    let mut missing = Vec::new();
    let mut files = BTreeMap::new();
    let mut doors = Vec::new();
    let mut parcels = None;
    for lane in ByPnuLane::all()? {
        let what = policy()?.documents(lane);
        let own = by_pnu::edition_manifest_key(lane, release)?;
        let Some((table, at)) = stores.list(lane, &own).await? else {
            // A lane that serves nothing yet has no part in an edition.
            if lane == ByPnuLane::Parcel || stores.has(&in_service.documents(lane)?).await? {
                missing.push(format!("{what} is not baked"));
            }
            continue;
        };
        let table = ours(&table)?;
        if let Some(why) = follow::older_rows(releases, &past_of(catalog, table, at).await?, at)? {
            missing.push(format!("{what}: {table} {at} {why}"));
        }
        files.insert(what.clone(), own);
        if lane == ByPnuLane::Parcel {
            parcels = Some((table, at));
        } else {
            doors.push(Door {
                name: what,
                table,
                at: served(at),
            });
        }
    }
    for kind in COPIES {
        let what = policy()?.copy(&kind);
        if let Some(record) = stores.record(kind.of_registry(release)).await? {
            files.insert(what, record);
        } else if stores.record(in_service.place(&kind)?).await?.is_some() {
            missing.push(format!("{what} is not written"));
        }
    }
    let map = stores
        .map(VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY)
        .await?;
    match tiled(catalog, releases, &map).await? {
        Ok(at) => {
            files.insert(policy()?.tiles().to_owned(), map.key);
            doors.push(at);
        }
        Err(why) => missing.push(why),
    }
    let (Some(parcels), true) = (parcels, missing.is_empty()) else {
        return Ok(Step::Waits(format!(
            "the parts of edition {name}: {}",
            missing.join("; ")
        )));
    };
    doors.push(Door {
        name: "search".to_owned(),
        table: GOLD_PLACE_ID_REGISTRY.table_name,
        at: SnapshotPin::head(release),
    });

    let before = stores.numbers(catalog, &held.file).await?;
    let found = compare(catalog, work, parcels, Some(before), &doors).await?;
    let edition = Edition { name, files };
    println!("by-pnu-bake parcel: every door has its part of edition {}, and none a parcel the documents lack; the data API opens it", edition.name);
    let file = take(
        held,
        edition,
        async |file: &ServingEdition, over: &str| stores.write(file, Some(over)).await,
        async |next: &Edition| stores.ready(next).await,
    )
    .await?;
    Ok(Step::Switched(json!({
        "edition": file.in_service.name,
        "before": file.previous.map(|before| before.name),
        "compared": found,
    })))
}

/// Names the map's newer list in the edition in service when its parcels are cut from other rows of the same release: the
/// tile gateway shows a list of the same rows by itself, and holds one of others back until an edition names it.
async fn newer_tiles(
    stores: &Stores,
    catalog: &IcebergRestCatalog,
    releases: &[IcebergSnapshotSummary],
    mut held: Held,
    work: &Path,
) -> anyhow::Result<Step> {
    let Some(shown) = held.file.in_service.tiles()?.map(str::to_owned) else {
        return Ok(Step::Nothing);
    };
    let map = stores
        .map(VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY)
        .await?;
    if map.key == shown || map.at == stores.map(&shown).await?.at {
        return Ok(Step::Nothing);
    }
    // One that is not of the last rows yet is asked for again by the next run: the edition in service is whole.
    let Ok(at) = tiled(catalog, releases, &map).await? else {
        return Ok(Step::Nothing);
    };
    let (table, parcels) = stores.parcels(&held.file.in_service).await?;
    compare(catalog, work, (ours(&table)?, parcels), None, &[at]).await?;
    held.file
        .in_service
        .files
        .insert(policy()?.tiles().to_owned(), map.key.clone());
    stores.write(&held.file, Some(&held.version)).await?;
    Ok(Step::Switched(
        json!({ "edition": held.file.in_service.name, "tiles": map.key }),
    ))
}

/// The snapshot a list was baked from, or the numbers it answers: the publish of the list tagged both, and the write of
/// the first file its numbers.
fn served(at: i64) -> SnapshotPin {
    SnapshotPin::tagged(at, reader_tag!("served-"))
}

/// The numbers the list of the parcels baked from their Gold at `at` answers.
async fn numbers_at(catalog: &IcebergRestCatalog, at: i64) -> anyhow::Result<SnapshotPin> {
    numbers::pinned_by(catalog, ByPnuLane::Parcel, &at.to_string())
        .await?
        .map(served)
        .with_context(|| format!("the parcels' {at} pins no {}", GOLD_PLACE_NUMBER.table_name))
}

/// Holds `parcels`, the documents' table at the snapshot their list reflects, and every one of `doors` to the same parcels,
/// and the numbers the edition in service answers (`before`) to a reason when they are gone.
async fn compare(
    catalog: &IcebergRestCatalog,
    work: &Path,
    (gold, at): (TableName, i64),
    before: Option<SnapshotPin>,
    doors: &[Door],
) -> anyhow::Result<Found> {
    let bundle = Bundle {
        gold: (gold, served(at)),
        numbers: numbers_at(catalog, at).await?,
        before,
        partial: false,
    };
    let found = parcel_number_gate::check(catalog, work, &bundle, doors).await?;
    found.hold()?;
    Ok(found)
}

/// The table the map's parcels are cut from.
fn mapped() -> anyhow::Result<TableName> {
    TableName::known(BOUNDARY_SERVED_BUILD.table)
        .with_context(|| format!("no contract of {}", BOUNDARY_SERVED_BUILD.table))
}

/// Where a table stands: what its rebuild under way (`rebuilt`, the past of its branch) holds once it holds a row, and
/// whether some 시도 are not built there yet; else the last whole build of `main`. Else why it has no part in the next
/// edition: nothing is built whole, or what is built is of older places than the last of `releases`.
fn standing(
    releases: &[IcebergSnapshotSummary],
    rebuilt: &[IcebergSnapshotSummary],
    main: &[IcebergSnapshotSummary],
) -> anyhow::Result<Result<(SnapshotPin, bool), String>> {
    let (at, older, partial) = if let Some(head) = data_head(rebuilt) {
        let (at, states) = (head.snapshot_id, PartitionStates::of(rebuilt)?);
        if states.missing().is_empty() {
            (at, follow::older_rows(releases, rebuilt, at)?, false)
        } else {
            (at, follow::older_sidos(releases, &states, at)?, true)
        }
    } else if let Some(at) = settled_snapshot(main)? {
        (at, follow::older_rows(releases, main, at)?, false)
    } else {
        return Ok(Err("nothing built whole".to_owned()));
    };
    Ok(older.map_or_else(
        || Ok((SnapshotPin::head(at), partial)),
        |why| Err(format!("{at} {why}")),
    ))
}

/// Compares every table as it stands now ([`standing`]), as a switch does the parts of an edition, and says what is apart:
/// the switch's own is else the first of them, after everything is built. `before` is the numbers the edition in service
/// answers, once there is one. Nothing is refused.
async fn rehearse(catalog: &IcebergRestCatalog, before: Option<SnapshotPin>) -> anyhow::Result<()> {
    let policy = policy()?;
    let releases = history(catalog, GOLD_PLACE_ID_REGISTRY.table_name).await?;
    let stands = async |table: TableName| -> anyhow::Result<Option<(SnapshotPin, bool)>> {
        let refs = catalog.load_snapshot_refs(table).await?;
        let refs = refs
            .with_context(|| format!("{table} does not exist"))?
            .refs;
        // The name of every rebuild's branch is this and the rebuild's id.
        let rebuild = rebuild_branch("");
        let rebuilt = match refs.iter().find(|(name, _)| name.starts_with(&rebuild)) {
            Some((_, branch)) => past_of(catalog, table, branch.snapshot_id).await?,
            None => Vec::new(),
        };
        let stands = standing(&releases, &rebuilt, &history(catalog, table).await?)?;
        let said = match &stands {
            Ok((at, true)) => format!("{at}, built in part"),
            Ok((at, false)) => at.to_string(),
            Err(why) => format!("{why}, not compared"),
        };
        println!("{table}: {said}");
        Ok(stands.ok())
    };
    // The numbers are written with the release itself.
    let (table, gold) = (
        GOLD_PLACE_NUMBER.table_name,
        ByPnuLane::Parcel.gold().table_name,
    );
    let numbers = settled_snapshot(&history(catalog, table).await?)?;
    let numbers = SnapshotPin::head(numbers.context("no numbers to compare")?);
    println!("{table}: {numbers}");
    let Some((documents, partial)) = stands(gold).await? else {
        println!("there is nothing to compare yet");
        return Ok(());
    };
    let bundle = Bundle {
        gold: (gold, documents),
        numbers,
        before: Some(before.unwrap_or(numbers)),
        partial,
    };
    let mut parts = vec![Door {
        name: "search".to_owned(),
        table: GOLD_PLACE_ID_REGISTRY.table_name,
        at: SnapshotPin::head(follow::last_release(&releases)?),
    }];
    let mut doors = vec![(policy.tiles().to_owned(), mapped()?)];
    for lane in ByPnuLane::all()? {
        if lane != ByPnuLane::Parcel {
            doors.push((policy.documents(lane), lane.gold().table_name));
        }
    }
    for (name, table) in doors {
        if let Some((at, _)) = stands(table).await? {
            parts.push(Door { name, table, at });
        }
    }
    let (work, started) = (lane_env("OUTPUT_DIR")?, Instant::now());
    let found = parcel_number_gate::check(catalog, Path::new(&work), &bundle, &parts).await?;
    println!(
        "the tables as they stand now, compared in {} s: {}",
        started.elapsed().as_secs(),
        serde_json::to_string(&found)?
    );
    Ok(())
}

/// The door the map's list `map` is, when its parcels are cut from the last rows of [`BOUNDARY_SERVED_BUILD`], all of the
/// last release, and a tile of it opens; else what it lacks.
async fn tiled(
    catalog: &IcebergRestCatalog,
    releases: &[IcebergSnapshotSummary],
    map: &Map,
) -> anyhow::Result<Result<Door, String>> {
    let name = policy()?.tiles();
    let table = mapped()?;
    let history = history(catalog, table).await?;
    let Some(head) = settled_snapshot(&history)?.filter(|head| same_rows(&history, map.at, *head))
    else {
        return Ok(Err(format!(
            "{name}: they are cut from {table} {}, not from its last rows",
            map.at
        )));
    };
    if let Some(why) = follow::older_rows(releases, &history, head)? {
        return Ok(Err(format!("{name}: {table} {head} {why}")));
    }
    if let Some(why) = closed(&map.tile).await? {
        return Ok(Err(format!("{name}: {why}")));
    }
    Ok(Ok(Door {
        name: name.to_owned(),
        table,
        at: SnapshotPin::head(head),
    }))
}

/// Why the tile at `address` does not open; `None` when it does.
async fn closed(address: &str) -> anyhow::Result<Option<String>> {
    let client = client()?;
    let mut said = String::new();
    for _ in 0..TILE_READS {
        said = match client.get(address).send().await {
            Ok(answer) if answer.status() == reqwest::StatusCode::OK => return Ok(None),
            Ok(answer) => answer.status().to_string(),
            Err(error) => format!("{error:#}"),
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    Ok(Some(format!("{address} answers {said}")))
}

/// The edition file, and the version of it the next write must still find.
struct Held {
    file: ServingEdition,
    version: String,
}

impl Held {
    /// Takes out the next edition a run left named when it was cut inside its switch: no door answers from it.
    async fn drop_next(&mut self, stores: &Stores) -> anyhow::Result<()> {
        if self.file.next.take().is_some() {
            self.version = stores.write(&self.file, Some(&self.version)).await?;
        }
        Ok(())
    }
}

/// Names `to` as the next edition and puts it in service once `ready` says every door can answer from it. When it does
/// not, every door stays on the edition in service, and none is left named after it.
async fn take(
    Held { file, version }: Held,
    to: Edition,
    write: impl AsyncFn(&ServingEdition, &str) -> anyhow::Result<String>,
    ready: impl AsyncFn(&Edition) -> anyhow::Result<()>,
) -> anyhow::Result<ServingEdition> {
    let named = ServingEdition {
        next: Some(to.clone()),
        ..file.clone()
    };
    let version = write(&named, &version).await?;
    let done: anyhow::Result<ServingEdition> = async {
        ready(&to).await?;
        let switched = ServingEdition {
            in_service: to,
            previous: Some(file.in_service.clone()),
            next: None,
            switched_at_utc: now(),
            ..file.clone()
        };
        write(&switched, &version).await?;
        Ok(switched)
    }
    .await;
    if done.is_err() {
        if let Err(error) = write(&file, &version).await {
            println!("the next edition stays named until the lane's next run: {error:#}");
        }
    }
    done
}

/// The map's list of tiles: the immutable copy of it, the snapshot its parcels are cut from, and the tile everyone who
/// judges the map reads.
#[derive(Debug, Eq, PartialEq)]
struct Map {
    key: String,
    at: i64,
    tile: String,
}

impl Map {
    /// Reads the three values it needs and no more: the list in service may be of an older writer, whose other names the
    /// type written today no longer has.
    fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let list: Value = serde_json::from_slice(bytes).context("the map's list does not read")?;
        let said = |name: &str| {
            list.pointer(name)
                .and_then(Value::as_str)
                .with_context(|| format!("the map's list has no {name}"))
        };
        let unit = format!("/publication_units/{}", policy()?.tiles_unit);
        let version = said("/current_version")?.parse()?;
        let address = said(&format!("{unit}/source/tiles_url_template"))?;
        Ok(Self {
            key: vector_tile_runtime_manifest_object_key(VectorTileRuntimeManifestId::new(version)),
            at: parse_snapshot(said(&format!("{unit}/canonical_iceberg_snapshot_id"))?)?,
            tile: address.replace("{z}/{x}/{y}", proof_tile()?),
        })
    }
}

/// Where the edition file and the parts of an edition are.
struct Stores {
    /// The work store: the edition file and every lane's list of its documents.
    own: R2ObjectStorage,
    /// The bucket of the map's tiles and their lists, as this lane reads it.
    tiles: R2ObjectStorage,
    /// Where the data API's files are: the work store, under `copies`.
    work: WorkStoreSettings,
    copies: String,
}

impl Stores {
    async fn open() -> anyhow::Result<Self> {
        let work = WorkStoreSettings::from_env()?;
        Ok(Self {
            own: R2ObjectStorage::work_store(&work).await?,
            tiles: R2ObjectStorage::from_config(TileDerivativeR2Config::reader_from_env()?),
            work,
            copies: lane_env("COPY_PREFIX")?,
        })
    }

    /// The edition file, from the store itself: the gateway's answer may be its hold old. `None` while there is none.
    async fn edition(&self) -> anyhow::Result<Option<Held>> {
        let key = &policy()?.object_key;
        if !self.own.object_exists(key).await? {
            return Ok(None);
        }
        let (bytes, version) = self.own.get_object_bytes_and_e_tag(key).await?;
        let file = ServingEdition::parse(&bytes)?;
        Ok(Some(Held { file, version }))
    }

    /// Writes the edition file over the version `over`, or where there is none yet, and the tile gateway's copy of it:
    /// the file's new version.
    ///
    /// # Errors
    /// Another run wrote it meanwhile, or a store refuses.
    async fn write(&self, file: &ServingEdition, over: Option<&str>) -> anyhow::Result<String> {
        let key = &policy()?.object_key;
        let body = serde_json::to_vec(file)?;
        ServingEdition::parse(&body)?;
        let lists = ByPnuLane::Parcel.policy()?;
        let request = PutObjectRequest {
            key: key.clone(),
            body: body.clone(),
            content_type: lists.content_type.clone(),
            cache_control: lists.manifest_cache_control.clone(),
            write_mode: if over.is_some() {
                ObjectWriteMode::OverwriteAllowed
            } else {
                ObjectWriteMode::CreateOnly
            },
            sha256: None,
        };
        match over {
            Some(version) => ensure!(
                self.own.put_object_if_match(request, version).await? == ConditionalWrite::Written,
                "another run wrote {key} meanwhile"
            ),
            None => self.own.put_object(request).await?,
        }
        let (written, version) = self.own.get_object_bytes_and_e_tag(key).await?;
        ensure!(written == body, "another run wrote {key} meanwhile");
        edge_copy::keep(&self.own, key).await?;
        Ok(version)
    }

    async fn has(&self, key: &str) -> anyhow::Result<bool> {
        Ok(self.own.object_exists(key).await?)
    }

    /// The name of the table `lane`'s list at `key` was baked from and the snapshot it reflects; `None` when there is no
    /// such list.
    async fn list(&self, lane: ByPnuLane, key: &str) -> anyhow::Result<Option<(String, i64)>> {
        if !self.has(key).await? {
            return Ok(None);
        }
        let list = ServedManifest::parse(lane, &self.own.get_object_bytes(key).await?)?;
        let packs = list
            .section_packs
            .with_context(|| format!("{key} serves no section packs"))?;
        let at = parse_snapshot(&packs.reflected_gold_iceberg_snapshot_id)?;
        Ok(Some((packs.gold_table, at)))
    }

    /// [`Self::list`] of the parcels of `edition`.
    async fn parcels(&self, edition: &Edition) -> anyhow::Result<(String, i64)> {
        let key = edition.documents(ByPnuLane::Parcel)?;
        self.list(ByPnuLane::Parcel, &key)
            .await?
            .with_context(|| format!("edition {} has no {key}", edition.name))
    }

    /// The numbers the edition in service of `file` answers, in the number table: those its list of the parcels was baked
    /// with. The first edition's was baked before the table was, so for it what the table held when it was put in service,
    /// tagged then ([`by_hand`]).
    async fn numbers(
        &self,
        catalog: &IcebergRestCatalog,
        file: &ServingEdition,
    ) -> anyhow::Result<SnapshotPin> {
        if file.in_service.registry()? != BEFORE_EVERY_RELEASE {
            return numbers_at(catalog, self.parcels(&file.in_service).await?.1).await;
        }
        let (table, when) = (GOLD_PLACE_NUMBER.table_name, &file.switched_at_utc);
        let at = stood(&history(catalog, table).await?, when)?
            .with_context(|| format!("{table} holds no commit made by {when}"))?;
        Ok(served(at))
    }

    /// The record of the data API's files of `kind`, once a lane has written it.
    async fn record(&self, kind: ServingFileKind) -> anyhow::Result<Option<String>> {
        let store = ServingFileStore::<Value>::open(&self.work, &self.copies, &[], kind).await?;
        Ok(store.written().await?)
    }

    async fn map(&self, key: &str) -> anyhow::Result<Map> {
        Map::parse(&self.tiles.get_object_bytes(key).await?)
    }

    /// Asks every door for what it has in the edition of the `first` file, whose tiles are `map`'s, and the number table for
    /// what it answers: the switch is else the first to ask them, after everything is built.
    ///
    /// # Errors
    /// A door is not reached from here, or its list does not read.
    async fn reach(
        &self,
        catalog: &IcebergRestCatalog,
        first: &ServingEdition,
        map: &Map,
    ) -> anyhow::Result<()> {
        let numbers = self.numbers(catalog, first).await?;
        println!("{}: {}", GOLD_PLACE_NUMBER.table_name, numbers.id());
        let (first, policy) = (&first.in_service, policy()?);
        let none = || "none yet".to_owned();
        for lane in ByPnuLane::all()? {
            let list = self.list(lane, &first.documents(lane)?).await?;
            let list = list.map_or_else(none, |(table, at)| format!("{table} {at}"));
            println!("{}: {list}", policy.documents(lane));
        }
        for kind in COPIES {
            let record = self.record(first.place(&kind)?).await?;
            println!("{}: {}", policy.copy(&kind), record.unwrap_or_else(none));
        }
        if let Some(why) = closed(&map.tile).await? {
            bail!("{}: {why}", policy.tiles());
        }
        let lacks = asked(&client()?, &data_api()?, &first.name).await?;
        println!("the data API answers: {}", lacks.unwrap_or_default());
        Ok(())
    }

    /// Waits until the data API has `next` open, then looks for its lists a last time: by then whoever clears the files of
    /// an edition nobody names has read this one's name, and what was cleared before is gone.
    async fn ready(&self, next: &Edition) -> anyhow::Result<()> {
        opened(&next.name).await?;
        let policy = policy()?;
        for (name, key) in &next.files {
            let there = match COPIES.iter().find(|kind| policy.copy(kind) == *name) {
                Some(kind) => self.record(next.place(kind)?).await?.is_some(),
                None if name == policy.tiles() => self.tiles.object_exists(key).await?,
                None => self.has(key).await?,
            };
            ensure!(there, "{name} of edition {} is gone ({key})", next.name);
        }
        Ok(())
    }
}

/// Waits until every task of the data API says it has `edition` open beside the one it answers from, and for longer than a
/// door answers from the edition file it last read.
async fn opened(edition: &str) -> anyhow::Result<()> {
    let hold = Duration::from_secs(policy()?.hold_seconds);
    let (client, api) = (client()?, data_api()?);
    let named = Instant::now();
    loop {
        tokio::time::sleep(ASK_EVERY).await;
        let lacks = asked(&client, &api, edition)
            .await
            .unwrap_or_else(|error| Some(format!("{error:#}")));
        let Some(lacks) = lacks.or_else(|| {
            (named.elapsed() <= hold)
                .then(|| "the doors may still answer from the file before".to_owned())
        }) else {
            return Ok(());
        };
        ensure!(
            named.elapsed() < OPEN_LIMIT,
            "the data API did not open edition {edition} in {} minutes: {lacks}",
            OPEN_LIMIT.as_secs() / 60
        );
    }
}

/// The name and port the data API's tasks answer at from inside, and the path they are asked.
fn data_api() -> anyhow::Result<(String, String)> {
    let name = lane_env("DATA_API")?;
    let (domain, port) = (lane_env("DATA_API_DOMAIN")?, lane_env("DATA_API_PORT")?);
    Ok((
        format!("{name}.{domain}:{port}"),
        lane_env("DATA_API_PATH")?,
    ))
}

/// [`unopened`] of the tasks of the data API that run: a task that starts later opens what the file names by itself.
async fn asked(
    client: &reqwest::Client,
    (api, path): &(String, String),
    edition: &str,
) -> anyhow::Result<Option<String>> {
    // One address a task.
    let tasks = tokio::net::lookup_host(api)
        .await
        .context("no address of its tasks")?;
    unopened(client, &tasks.collect::<Vec<_>>(), path, edition).await
}

/// The first of `tasks` that does not say it has `edition` open, and what it says; `None` when every one does.
///
/// # Errors
/// There is no task, or one does not answer.
async fn unopened(
    client: &reqwest::Client,
    tasks: &[SocketAddr],
    path: &str,
    edition: &str,
) -> anyhow::Result<Option<String>> {
    ensure!(!tasks.is_empty(), "it has no task");
    let header = policy()?.next_header.as_str();
    for task in tasks {
        let answer = client
            .get(format!("http://{task}{path}"))
            .send()
            .await
            .context("a task does not answer")?;
        let open = answer.headers().get(header);
        let open = open.map(|open| String::from_utf8_lossy(open.as_bytes()));
        if open.as_deref() != Some(edition) {
            let open = open.as_deref().unwrap_or("no next edition");
            return Ok(Some(format!("a task has {open} open")));
        }
    }
    Ok(None)
}

/// `switch-parcel-edition`: what a person asks of the edition file (`EDITION_TO`: [`FIRST`], the name of the edition
/// before the one in service, which a dry run to [`PREVIOUS`] says, or [`RELEASE`]). Without `EDITION_DRY_RUN` false it
/// only says what it would write, and of the first file, written or not, what a switch would find ([`rehearse`]). Until
/// the documents have moved, also their one copy ([`served_copy`]).
///
/// # Errors
/// There is no such edition, or a door is not ready for it.
pub(super) async fn by_hand() -> anyhow::Result<()> {
    let to = lane_env("EDITION_TO")?;
    let dry_run = settings::one_switch(&format!("{PREFIX}_EDITION_DRY_RUN"))?.unwrap_or(true);
    if to == served_copy::COPY {
        return Box::pin(served_copy::run(dry_run)).await;
    }
    let stores = Stores::open().await?;
    let catalog = catalog_from_env().await?;
    let written = match (to.as_str(), stores.edition().await?) {
        (FIRST, None) => {
            let map = stores
                .map(VECTOR_TILE_RUNTIME_MANIFEST_POINTER_OBJECT_KEY)
                .await?;
            ensure!(
                stores.map(&map.key).await? == map,
                "the map's {} is not the list it names",
                map.key
            );
            let file = ServingEdition::first(
                Edition {
                    name: name_of(&served_edition(&catalog).await?, BEFORE_EVERY_RELEASE)?,
                    files: BTreeMap::from([(policy()?.tiles().to_owned(), map.key.clone())]),
                },
                now(),
            )?;
            stores.reach(&catalog, &file, &map).await?;
            if dry_run {
                rehearse(&catalog, None).await?;
            } else {
                // Only the first switch reads them, and a snapshot is let go 30 days after its commit: this one was made
                // before the file is written, and the switch comes once everything is built.
                let numbers = stores.numbers(&catalog, &file).await?.id().to_string();
                let (tags, table) = (
                    SnapshotPins::Catalog(Box::new(catalog)),
                    GOLD_PLACE_NUMBER.table_name,
                );
                let when = &file.switched_at_utc;
                pin(&tags, ByPnuLane::Parcel, table, &numbers, when).await?;
                stores.write(&file, None).await?;
            }
            file
        }
        (FIRST, Some(held)) => {
            let in_service = &held.file.in_service.name;
            ensure!(
                dry_run,
                "there is an edition file: {in_service} is in service"
            );
            let before = stores.numbers(&catalog, &held.file).await?;
            rehearse(&catalog, Some(before)).await?;
            held.file
        }
        (_, None) => bail!("there is no edition file, so none to go back to"),
        (to, Some(mut held)) => {
            let releases = history(&catalog, GOLD_PLACE_ID_REGISTRY.table_name).await?;
            let left = due(&held.file, follow::last_release(&releases)?)? == Due::Left;
            let in_service = &held.file.in_service.name;
            let before = held
                .file
                .previous
                .clone()
                .with_context(|| format!("no edition is before {in_service}"))?;
            if to == RELEASE {
                ensure!(left, "no one went back from an edition to {in_service}");
                let file = ServingEdition {
                    previous: None,
                    ..held.file
                };
                if !dry_run {
                    stores.write(&file, Some(&held.version)).await?;
                }
                return said(&file, dry_run);
            }
            ensure!(
                !left,
                "{in_service} is what a person went back to from {}, which only the lane puts in service again: {RELEASE}",
                before.name
            );
            ensure!(
                to == before.name || (to == PREVIOUS && dry_run),
                "the edition before {in_service} is {}, and going back names it, not {to:?}",
                before.name
            );
            if dry_run {
                ServingEdition {
                    in_service: before,
                    previous: Some(held.file.in_service.clone()),
                    next: None,
                    ..held.file
                }
            } else {
                held.drop_next(&stores).await?;
                take(
                    held,
                    before,
                    async |file: &ServingEdition, over: &str| stores.write(file, Some(over)).await,
                    async |next: &Edition| stores.ready(next).await,
                )
                .await?
            }
        }
    };
    said(&written, dry_run)
}

fn said(file: &ServingEdition, dry_run: bool) -> anyhow::Result<()> {
    println!(
        "{}: {}",
        if dry_run { "it would be" } else { "written" },
        serde_json::to_string(file)?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use foundation_publisher_core::partition_states::{
        BuiltFrom, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY,
    };
    use wiremock::{matchers::path, Mock, MockServer, ResponseTemplate};

    use super::*;

    fn edition(name: &str) -> Edition {
        Edition {
            name: name.to_owned(),
            files: BTreeMap::new(),
        }
    }

    fn held(in_service: &str, previous: Option<&str>) -> anyhow::Result<Held> {
        let first = ServingEdition::first(edition(in_service), "2099-12-01T00:00:00Z".to_owned())?;
        Ok(Held {
            file: ServingEdition {
                previous: previous.map(edition),
                ..first
            },
            version: "1".to_owned(),
        })
    }

    #[test]
    fn a_release_is_an_edition_until_it_is_in_service_or_a_person_left_it() -> anyhow::Result<()> {
        let file = held("209912-32", Some("209911-31"))?.file;
        assert_eq!(due(&file, 33)?, Due::Edition);
        assert_eq!(due(&file, 32)?, Due::Tiles);
        assert_eq!(due(&file, 31)?, Due::Left);
        // Let go of, it is an edition again: the lane compares it before it is in service.
        let let_go = held("209912-32", None)?.file;
        assert_eq!(due(&let_go, 31)?, Due::Edition);
        // The first file is of no release: the one its lists were built from takes places of its own too.
        assert_eq!(due(&held("209911-0", None)?.file, 31)?, Due::Edition);
        Ok(())
    }

    #[test]
    fn an_edition_is_named_by_its_month_and_its_release() -> anyhow::Result<()> {
        assert_eq!(name_of("vworld-209912", 31)?, "209912-31");
        for other in ["", "9912", "vworld-2099-12", "vworld"] {
            assert!(name_of(other, 31).is_err(), "{other}");
        }
        Ok(())
    }

    #[test]
    fn what_stood_at_a_time_is_the_newest_commit_made_by_then() -> anyhow::Result<()> {
        let at = |when: &str| -> anyhow::Result<i64> {
            Ok(chrono::DateTime::parse_from_rfc3339(when)?.timestamp_millis())
        };
        let commit = |snapshot_id, timestamp_ms| IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms,
            summary: BTreeMap::new(),
        };
        // Newest first; a rebuild's rows, made after, are not what was answered then.
        let commits = [
            commit(3, Some(at("2099-12-01T00:00:01Z")?)),
            commit(2, Some(at("2099-11-30T09:00:00Z")?)),
            commit(1, Some(at("2099-11-01T00:00:00Z")?)),
        ];
        assert_eq!(stood(&commits, "2099-12-01T00:00:00Z")?, Some(2));
        assert_eq!(stood(&commits, "2099-12-01T00:00:01Z")?, Some(3));
        assert_eq!(stood(&commits, "2099-10-31T00:00:00Z")?, None);
        assert_eq!(
            stood(&[commit(4, None)], "2099-12-01T00:00:00Z")?,
            None,
            "a commit that says no time is not taken for an older one"
        );
        Ok(())
    }

    /// Until a rebuild's branch holds a row the table stands on `main`, and only where every 시도 of it is of one build. What
    /// is whole has a part in the next edition when it is built from the last release.
    #[test]
    fn a_table_being_built_again_stands_at_what_is_built_of_it() -> anyhow::Result<()> {
        let releases = [7, 5].map(|snapshot_id| IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms: None,
            summary: BTreeMap::from([("operation".to_owned(), "append".to_owned())]),
        });
        let built_from = |release, snapshot_id, rows: &str, built: &[&str]| -> anyhow::Result<_> {
            let from = BuiltFrom {
                pins: BTreeMap::from([(GOLD_PLACE_ID_REGISTRY.table_name.to_string(), release)]),
                code_version: "code".to_owned(),
                served_edition: "edition".to_owned(),
                editions: BTreeMap::new(),
            };
            let mut states = PartitionStates {
                owed: ["98", "99"].map(str::to_owned).into(),
                ..PartitionStates::default()
            };
            for sido in built {
                states.record(sido, "v1", &from, 1, None);
            }
            let summary = [
                (VERSION_SEQ_PROPERTY, "1".to_owned()),
                (PARTITION_STATE_PROPERTY, states.property()?),
                ("total-records", rows.to_owned()),
            ];
            Ok(IcebergSnapshotSummary {
                snapshot_id,
                timestamp_ms: None,
                summary: summary.map(|(key, text)| (key.to_owned(), text)).into(),
            })
        };
        let commit =
            |snapshot_id, rows: &str, built: &[&str]| built_from(7, snapshot_id, rows, built);
        let standing = |rebuilt: &[_], main: &[_]| standing(&releases, rebuilt, main);
        let head = |at, partial| Ok((SnapshotPin::head(at), partial));
        let (main, mark) = ([commit(1, "2", &["98", "99"])?], commit(2, "0", &[])?);
        assert_eq!(standing(&[], &main)?, head(1, false));
        assert_eq!(
            standing(std::slice::from_ref(&mark), &main)?,
            head(1, false)
        );
        let part = [commit(3, "1", &["99"])?, mark];
        assert_eq!(standing(&part, &main)?, head(3, true));
        assert_eq!(
            standing(&[commit(4, "2", &["98", "99"])?], &main)?,
            head(4, false)
        );
        let none =
            |main: &[_]| Ok::<_, anyhow::Error>(standing(&[], main)?.err().unwrap_or_default());
        assert_eq!(none(&part)?, "nothing built whole");
        let older = none(&[built_from(5, 8, "2", &["98", "99"])?])?;
        assert!(older.contains("before the release 7"), "{older}");
        let older = standing(&[built_from(5, 9, "1", &["99"])?], &main)?;
        let older = older.err().unwrap_or_default();
        assert!(older.contains("before the release 7 (시도 99)"), "{older}");
        Ok(())
    }

    /// Takes `209912-32` over `209911-31`: every file written, and what came of it.
    async fn switched(
        ready: anyhow::Result<()>,
        lost: Option<usize>,
    ) -> anyhow::Result<(Vec<ServingEdition>, anyhow::Result<ServingEdition>)> {
        let (writes, ready) = (RefCell::new(Vec::new()), RefCell::new(Some(ready)));
        let write = async |file: &ServingEdition, over: &str| {
            let mut writes = writes.borrow_mut();
            assert_eq!(
                over,
                (writes.len() + 1).to_string(),
                "each write is over the one before"
            );
            if lost == Some(writes.len()) {
                bail!("another run wrote it");
            }
            writes.push(file.clone());
            Ok((writes.len() + 1).to_string())
        };
        let ready = async |next: &Edition| {
            assert_eq!(next.name, "209912-32");
            ready.borrow_mut().take().context("asked twice")?
        };
        let done = take(held("209911-31", None)?, edition("209912-32"), write, ready).await;
        Ok((writes.into_inner(), done))
    }

    #[tokio::test]
    async fn an_edition_is_named_before_it_is_in_service() -> anyhow::Result<()> {
        let (writes, done) = switched(Ok(()), None).await?;
        let [named, last] = writes.as_slice() else {
            bail!("{} writes", writes.len());
        };
        let next = named.next.as_ref().map(|next| next.name.as_str());
        assert_eq!(
            (named.in_service.name.as_str(), next),
            ("209911-31", Some("209912-32"))
        );
        assert_eq!(last, &done?);
        assert_eq!(
            (last.in_service.name.as_str(), &last.next),
            ("209912-32", &None)
        );
        let before = last.previous.as_ref().map(|before| before.name.as_str());
        assert_eq!(before, Some("209911-31"));
        assert_ne!(last.switched_at_utc, named.switched_at_utc);
        Ok(())
    }

    #[tokio::test]
    async fn a_door_that_is_not_ready_changes_nothing_and_leaves_no_next_edition(
    ) -> anyhow::Result<()> {
        let as_it_was = held("209911-31", None)?.file;
        let (writes, done) = switched(Err(anyhow::anyhow!("not open")), None).await?;
        assert!(done.is_err());
        assert_eq!(writes.last(), Some(&as_it_was));
        // Nothing is written over a file another run wrote, before the wait or after it.
        for lost in [0, 1] {
            let (writes, done) = switched(Ok(()), Some(lost)).await?;
            assert!(done.is_err());
            assert_eq!(writes.len(), lost);
        }
        Ok(())
    }

    #[tokio::test]
    async fn every_task_of_the_data_api_says_it_has_the_edition_open() -> anyhow::Result<()> {
        let task = async |open: Option<&str>| -> anyhow::Result<MockServer> {
            let server = MockServer::start().await;
            let mut answer = ResponseTemplate::new(200);
            if let Some(open) = open {
                answer = answer.insert_header(policy()?.next_header.as_str(), open);
            }
            Mock::given(path("/v1/regions"))
                .respond_with(answer)
                .mount(&server)
                .await;
            Ok(server)
        };
        let (opened, older, none) = (
            task(Some("209912-32")).await?,
            task(Some("209911-31")).await?,
            task(None).await?,
        );
        let client = client()?;
        let lacks = async |tasks: &[&MockServer]| {
            let tasks: Vec<_> = tasks.iter().map(|task| *task.address()).collect();
            unopened(&client, &tasks, "/v1/regions", "209912-32").await
        };
        assert_eq!(lacks(&[&opened, &opened]).await?, None);
        assert!(lacks(&[&opened, &older])
            .await?
            .is_some_and(|why| why.contains("209911-31")));
        assert!(lacks(&[&none]).await?.is_some());
        assert!(lacks(&[]).await.is_err(), "no task is not every task");
        // Nobody listens there any more: a task that does not answer is not one that lacks the edition.
        let gone = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
        let silent = unopened(&client, &[gone], "/v1/regions", "209912-32").await;
        assert!(silent.is_err());
        Ok(())
    }

    #[test]
    fn the_map_s_list_says_what_its_parcels_are_cut_from() -> anyhow::Result<()> {
        const LIST: &str = r#"{"schema_version": 2, "current_version": "0196e7e0-3c20-7000-8000-000000000052",
            "manifest_generation": 108, "published_at": "2099-12-01T00:00:00Z", "refresh_after_seconds": 4,
            "publication_units": {"parcels": {
              "data_revision": "0196e7e0-3c20-7000-8000-000000000061", "serving_generation": 42,
              "active_release_id": "0196e7e0-3c20-7000-8000-000000000062",
              "canonical_iceberg_snapshot_id": "70000000000000001",
              "source": {"kind": "static_pmtiles", "martin_source_id": "parcels-0196e7e0-3c20-7000-8000-000000000062",
                "tiles_url_template": "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062/{z}/{x}/{y}",
                "pmtiles_object_key": "gold/vector-tiles/releases/parcels-0196e7e0-3c20-7000-8000-000000000062.pmtiles",
                "pmtiles_file_asset_id": "0196e7e0-3c20-7000-8000-000000000063", "pmtiles_sha256": "@digest@",
                "pmtiles_bytes": 1, "patch_generation": null},
              "layers": {"parcels": {"source_layer": "parcels", "feature_id_property": "pnu", "tile_min_zoom": 14,
                "tile_max_zoom": 17, "render_min_zoom": 14, "render_max_zoom": 22}},
              "lineage": {"source_record_id": "0196e7e0-3c20-7000-8000-000000000064",
                "source_file_asset_ids": ["0196e7e0-3c20-7000-8000-000000000065"]}}}}"#;
        let list = LIST.replace("@digest@", &"a".repeat(64));
        let at = "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062";
        assert_eq!(
            Map::parse(list.as_bytes())?,
            Map {
                key: "gold/vector-tiles/manifests/0196e7e0-3c20-7000-8000-000000000052.json"
                    .to_owned(),
                at: 70_000_000_000_000_001,
                tile: format!("{at}/{}", proof_tile()?),
            }
        );
        let other = list.replace(r#"units": {"parcels""#, r#"units": {"zones""#);
        assert!(Map::parse(other.as_bytes()).is_err());
        Ok(())
    }
}
