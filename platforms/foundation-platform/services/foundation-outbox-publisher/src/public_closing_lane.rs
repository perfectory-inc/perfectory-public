//! `close-public`: closes or opens one thing the public could see, as the Dagster lane `public_closing`.
//!
//! A person's run names one sale, document, file or lane (`REQUEST`). What it asks is a file of Bronze before anything says
//! it (`collect::decided`), and what is closed is made of those files: the one private file every door reads (contract
//! `public_closing`), so a thing is closed before anything is built again, and then the rows of `silver.public_closing`,
//! whose current ones the builds of the documents leave out. A sale closes with each place its documents are under and each
//! file it names. Its places open by themselves with the first documents that were made without it.
//!
//! A run its inputs started asks for nothing: it closes what a closed sale has come to name since, and what an earlier run
//! decided and did not get to say. No line of a log says what was closed, and no file or row says why: the run's reason
//! does.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    time::Duration,
};

use anyhow::{bail, ensure, Context as _};
use chrono::{DateTime, Utc};
use collect::decided;
use foundation_listing_api::purge::Queue;
use foundation_outbox::object_storage::{
    ConditionalWrite, ObjectStorageService as _, ObjectWriteMode, PutObjectRequest,
    R2ObjectStorage, WorkStoreSettings,
};
use foundation_publisher_core::{code_change, ledger_pool, pipes};
use foundation_publisher_silver::closed_sales::{self, Closes, Sale};
use foundation_shared_kernel::{
    content_addressed_key, settings, MediaFormat, ObjectKeyPrefix, Sha256Hex,
};
use lakehouse_domain::SILVER_PUBLIC_CLOSING;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::{sync::OnceCell, time::Instant};

use crate::{edge_copy, intelligence_documents_load::Lakehouse};

const R2_CONNECTION_CONTRACT: &str = include_str!("../../../config/r2-connections.contract.json");
/// The lane's environment prefix (contract `collect.command_env_prefixes`).
const PREFIX: &str = "FOUNDATION_PLATFORM_PUBLIC_CLOSING";
/// What is decided here, of what we decide ourselves.
const DECISIONS: &str = "public_closing";
/// A door that read the file just before it was written answers from it this much longer than its hold.
const LAST_READ: Duration = Duration::from_secs(5);

#[derive(Deserialize)]
struct Connections {
    public_closing: Policy,
    parcel_media: Media,
}

/// The contract's block.
#[derive(Deserialize)]
struct Policy {
    schema_version: u32,
    object_key: String,
    hold_seconds: u64,
}

#[derive(Deserialize)]
struct Media {
    display: Display,
}

/// The formats Cloudflare keeps copies of, in the sizes it makes.
#[derive(Deserialize)]
struct Display {
    source_formats: Vec<String>,
}

fn connections() -> anyhow::Result<Connections> {
    serde_json::from_str(R2_CONNECTION_CONTRACT).context("the R2 connection contract")
}

/// One thing that can be closed, as the table's columns name it.
#[derive(Clone, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Thing {
    pub(crate) court_office_code: Option<String>,
    pub(crate) case_no: Option<String>,
    pub(crate) cltr_mng_no: Option<String>,
    pub(crate) lane: Option<String>,
    pub(crate) place_id: Option<String>,
    pub(crate) file_hash: Option<String>,
}

impl Thing {
    fn columns(&self) -> [Option<&str>; 6] {
        [
            &self.court_office_code,
            &self.case_no,
            &self.cltr_mng_no,
            &self.lane,
            &self.place_id,
            &self.file_hash,
        ]
        .map(|column| column.as_deref())
    }

    /// The sale it is of, itself or a thing its sale closed.
    fn sale(&self) -> Option<Self> {
        let sale = Self {
            court_office_code: self.court_office_code.clone(),
            case_no: self.case_no.clone(),
            cltr_mng_no: self.cltr_mng_no.clone(),
            ..Self::default()
        };
        (sale != Self::default()).then_some(sale)
    }

    /// What a person names to close or open it: its sale, else itself.
    fn asked_as(&self) -> Self {
        self.sale().unwrap_or_else(|| self.clone())
    }

    fn kind(&self) -> &'static str {
        match self.columns() {
            [.., Some(_)] => "file",
            [.., Some(_), None] => "document",
            [.., Some(_), None, None] => "lane",
            _ => "case",
        }
    }

    fn subject(&self) -> String {
        let used = self.columns().into_iter().flatten();
        std::iter::once(self.kind())
            .chain(used)
            .collect::<Vec<_>>()
            .join("/")
    }

    /// The sale as the closing's tables are asked for it.
    fn asked(&self) -> anyhow::Result<Sale> {
        match (&self.court_office_code, &self.case_no, &self.cltr_mng_no) {
            (Some(court), Some(case), None) => Ok(Sale::Court {
                court: court.clone(),
                case: case.clone(),
            }),
            (None, None, Some(number)) => Ok(Sale::Onbid {
                number: number.clone(),
            }),
            _ => bail!("a sale is a court's case or an Onbid number"),
        }
    }

    /// Whether a request may name it: one sale, or one document, file or lane by its own name.
    fn check(&self) -> anyhow::Result<()> {
        let whole = matches!(
            self.columns(),
            [Some(_), Some(_), None, None, None, None]
                | [None, None, Some(_), None, None, None]
                | [None, None, None, Some(_), None, None]
                | [None, None, None, Some(_), Some(_), None]
                | [None, None, None, None, None, Some(_)]
        );
        ensure!(
            whole && self.columns().into_iter().flatten().all(|column| !column.trim().is_empty()),
            "a request names one of: court_office_code with case_no; cltr_mng_no; file_hash; lane with place_id; lane"
        );
        if let Some(hash) = &self.file_hash {
            Sha256Hex::parse(hash).map_err(|_| anyhow::anyhow!("file_hash is no SHA-256"))?;
        }
        if let Some(lane) = &self.lane {
            sections_of(lane)?;
        }
        if let Some(place) = &self.place_id {
            // The doors compare it as written: another spelling of a place would close nothing.
            ensure!(
                uuid::Uuid::parse_str(place).is_ok_and(|id| id.to_string() == *place),
                "place_id is no UUID in its lowercase hyphenated form"
            );
        }
        Ok(())
    }
}

/// What a row makes of the thing it names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum State {
    #[serde(rename = "closed")]
    Closed,
    /// It was closed, and is no more.
    #[serde(rename = "removed")]
    Opened,
}

/// What a person asked for.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Close(Thing),
    Open(Thing),
}

/// What the run is asked for; `None` for a run its inputs started.
fn asked() -> anyhow::Result<Option<(Thing, State)>> {
    let Some(request) = settings::one(&format!("{PREFIX}_REQUEST"))? else {
        return Ok(None);
    };
    // The error would quote what was asked for.
    let (thing, state) = match serde_json::from_str::<Request>(&request).map_err(|_| {
        anyhow::anyhow!("the request is not close or open with the columns of one thing")
    })? {
        Request::Close(thing) => (thing, State::Closed),
        Request::Open(thing) => (thing, State::Opened),
    };
    thing.check()?;
    Ok(Some((thing, state)))
}

/// What is closed now and the revision that closed it.
type Closed = BTreeMap<Thing, i64>;

/// A row of the table, as a decision is written too.
#[derive(Deserialize)]
struct Row {
    revision: i64,
    row_state: State,
    court_office_code: Option<String>,
    case_no: Option<String>,
    cltr_mng_no: Option<String>,
    lane: Option<String>,
    place_id: Option<String>,
    file_hash: Option<String>,
}

impl From<Row> for (Thing, i64) {
    fn from(row: Row) -> Self {
        let thing = Thing {
            court_office_code: row.court_office_code,
            case_no: row.case_no,
            cltr_mng_no: row.cltr_mng_no,
            lane: row.lane,
            place_id: row.place_id,
            file_hash: row.file_hash,
        };
        (thing, row.revision)
    }
}

/// What a person decided of one thing.
#[derive(Clone)]
struct Decision {
    revision: i64,
    state: State,
    /// As its file holds it.
    line: String,
}

/// The last decision of each thing a person named.
type Decided = BTreeMap<Thing, Decision>;

/// The last of each thing among the decisions of `lines`.
fn last_decided(lines: Vec<String>) -> anyhow::Result<Decided> {
    let mut last = Decided::new();
    for line in lines {
        let row: Row = serde_json::from_str(&line)
            // The error would quote what was decided.
            .map_err(|_| anyhow::anyhow!("a decision is no row of silver.public_closing"))?;
        let state = row.row_state;
        let (thing, revision) = row.into();
        if last
            .get(&thing)
            .is_none_or(|before| before.revision < revision)
        {
            let decision = Decision {
                revision,
                state,
                line,
            };
            last.insert(thing, decision);
        }
    }
    Ok(last)
}

/// What stands of each thing closed or opened by its own name.
type Stands = BTreeMap<Thing, State>;

/// What stands before anything is asked: what was decided last, and what the table alone says is closed.
fn stands(closed: &Closed, decided: &Decided) -> Stands {
    let mut stands: Stands = closed
        .keys()
        .filter(|thing| thing.asked_as() == **thing)
        .map(|thing| (thing.clone(), State::Closed))
        .collect();
    stands.extend(
        decided
            .iter()
            .map(|(thing, last)| (thing.clone(), last.state)),
    );
    stands
}

/// The decision that puts `thing` in `state`: the one that did already, which a run cut short may have left without its
/// row in the ledger, else a new one as `revision`.
fn decision(
    thing: &Thing,
    state: State,
    revision: i64,
    decided: &Decided,
    stands: &Stands,
) -> anyhow::Result<Decision> {
    if let Some(last) = decided.get(thing).filter(|last| last.state == state) {
        return Ok(last.clone());
    }
    ensure!(
        state == State::Closed || stands.get(thing) == Some(&State::Closed),
        "what is to be opened is not closed by its own name: a sale's document or file opens with its sale"
    );
    Ok(Decision {
        revision,
        state,
        line: line(thing, state, revision)?,
    })
}

/// The number of a run that changes anything: the time, so that it is past every run's before it though the table were
/// lost. A place a sale closed opens with the first documents that say they left out that number or a later one.
fn revision_after(before: i64, decided: &Decided) -> i64 {
    let last = decided
        .values()
        .map(|last| last.revision)
        .fold(before, i64::max);
    Utc::now().timestamp_millis().max(last + 1)
}

/// The time a [`revision_after`] is.
fn time_of(revision: i64) -> anyhow::Result<DateTime<Utc>> {
    DateTime::from_timestamp_millis(revision).context("a revision is no time")
}

/// What sales name, each itself among it.
type Named = BTreeMap<Thing, BTreeSet<Thing>>;

/// What a run changes.
type Moves = BTreeMap<Thing, State>;

/// What is to change of what is `closed` for it to be what `stands`: a closed sale closes all it names now by `named`, and
/// an opened one opens all it closed.
fn moves(stands: &Stands, named: &Named, closed: &Closed) -> Moves {
    let is = |thing: &Thing, state| stands.get(thing) == Some(&state);
    let opened = closed
        .keys()
        .filter(|thing| is(&thing.asked_as(), State::Opened))
        .map(|thing| (thing.clone(), State::Opened));
    let asked = stands.keys().filter(|thing| is(thing, State::Closed));
    let theirs = named
        .iter()
        .filter(|(sale, _)| is(sale, State::Closed))
        .flat_map(|(_, names)| names);
    asked
        .chain(theirs)
        .filter(|thing| !closed.contains_key(*thing))
        .map(|thing| (thing.clone(), State::Closed))
        .chain(opened)
        .collect()
}

/// `closed` once `moves` were made as `revision`.
fn after(mut closed: Closed, moves: &Moves, revision: i64) -> Closed {
    for (thing, state) in moves {
        match state {
            State::Closed => closed.insert(thing.clone(), revision),
            State::Opened => closed.remove(thing),
        };
    }
    closed
}

/// The file every door reads (contract `public_closing.fields_reason`).
#[derive(Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct DoorFile {
    schema_version: u32,
    revision: i64,
    files: BTreeSet<String>,
    lanes: BTreeSet<String>,
    documents: BTreeMap<String, BTreeSet<String>>,
    case_documents: BTreeMap<String, BTreeMap<String, i64>>,
    /// The last three again, by the section of the data API's answer that says what the lane's document said.
    #[serde(default)]
    sections: BTreeMap<String, ClosedSection>,
}

/// What is closed of one section.
#[derive(Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct ClosedSection {
    whole: bool,
    places: BTreeSet<String>,
    cases: BTreeMap<String, i64>,
}

impl ClosedSection {
    fn close(&mut self, thing: &Thing, closed_at: i64) {
        match &thing.place_id {
            None => self.whole = true,
            Some(place) if thing.sale().is_some() => {
                let latest = self.cases.entry(place.clone()).or_default();
                *latest = (*latest).max(closed_at);
            }
            Some(place) => {
                self.places.insert(place.clone());
            }
        }
    }
}

/// The sections of the data API's answers that say what the documents of `lane` said.
fn sections_of(lane: &str) -> anyhow::Result<&'static [&'static str]> {
    Ok(match lane {
        "parcel" => &[
            "land_register",
            "characteristics",
            "land_use_plan",
            "official_price",
            "movements",
            "land_rights",
            "road_addresses",
        ],
        "building" => &["buildings", "units"],
        "parcel-building-permits" => &["building_permits"],
        "parcel-court-auction" => &["court_auction"],
        "parcel-demolitions" => &["demolitions"],
        "parcel-energy" => &["energy"],
        "parcel-factories" => &["factories"],
        "parcel-ownership" => &["ownership"],
        "parcel-public-auction" => &["public_auction"],
        "parcel-real-transaction" => &["deals"],
        "parcel-register-masters" => &["register_masters"],
        "parcel-sub-parcels" => &["building_sites"],
        "unit-price" => &["unit_prices"],
        _ => bail!("no section says what the documents of {lane} said"),
    })
}

impl DoorFile {
    fn of(closed: &Closed, schema_version: u32, revision: i64) -> anyhow::Result<Self> {
        let mut file = Self {
            schema_version,
            revision,
            ..Self::default()
        };
        for (thing, closed_at) in closed {
            if let Some(lane) = &thing.lane {
                for section in sections_of(lane)? {
                    let of_section = file.sections.entry((*section).to_owned()).or_default();
                    of_section.close(thing, *closed_at);
                }
            }
            if let Some(hash) = &thing.file_hash {
                file.files.insert(hash.clone());
            } else if let (Some(lane), Some(place)) = (&thing.lane, &thing.place_id) {
                if thing.sale().is_some() {
                    let places = file.case_documents.entry(lane.clone()).or_default();
                    let latest = places.entry(place.clone()).or_default();
                    *latest = (*latest).max(*closed_at);
                } else {
                    let places = file.documents.entry(lane.clone()).or_default();
                    places.insert(place.clone());
                }
            } else if let Some(lane) = &thing.lane {
                file.lanes.insert(lane.clone());
            }
        }
        Ok(file)
    }
}

/// Writes `file` where the doors read it, over the one there: whether any of them read another.
async fn write(policy: &Policy, file: &DoorFile) -> anyhow::Result<bool> {
    let store = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
    let key = &policy.object_key;
    let over = if store.object_exists(key).await? {
        let (bytes, version) = store.get_object_bytes_and_e_tag(key).await?;
        let there: DoorFile = serde_json::from_slice(&bytes).context("the closed file")?;
        if there == *file {
            return edge_copy::keep(&store, key).await;
        }
        Some(version)
    } else {
        None
    };
    let body = serde_json::to_vec(file)?;
    let request = PutObjectRequest {
        key: key.clone(),
        body: body.clone(),
        content_type: "application/json".to_owned(),
        cache_control: "no-store".to_owned(),
        write_mode: if over.is_some() {
            ObjectWriteMode::OverwriteAllowed
        } else {
            ObjectWriteMode::CreateOnly
        },
        sha256: None,
    };
    match over {
        Some(version) => ensure!(
            store.put_object_if_match(request, &version).await? == ConditionalWrite::Written,
            "another run wrote {key} meanwhile"
        ),
        None => store.put_object(request).await?,
    }
    ensure!(
        store.get_object_bytes(key).await? == body,
        "another run wrote {key} meanwhile"
    );
    edge_copy::keep(&store, key).await?;
    Ok(true)
}

/// The keys Cloudflare may hold copies of, for each of `files`: which of the formats a file is, the table does not say.
fn copied_keys(files: &[&str], formats: &[String]) -> anyhow::Result<Vec<String>> {
    let prefix = ObjectKeyPrefix::parse("media")?;
    let mut keys = Vec::new();
    for file in files {
        let hash = Sha256Hex::parse(file).map_err(|_| anyhow::anyhow!("a file's hash is none"))?;
        for format in formats {
            let format = MediaFormat::from_extension(format)
                .with_context(|| format!("{format} is no media format"))?;
            keys.push(
                content_addressed_key(&prefix, &hash, format)?
                    .as_str()
                    .to_owned(),
            );
        }
    }
    Ok(keys)
}

/// Drops the copies Cloudflare holds of `files`, once every door is past its hold of the file it read before `written`: one
/// that is not would put a copy back.
async fn purge(
    files: &BTreeSet<String>,
    written: Instant,
    contract: &Connections,
) -> anyhow::Result<()> {
    let hold = Duration::from_secs(contract.public_closing.hold_seconds) + LAST_READ;
    tokio::time::sleep_until(written + hold).await;
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    let keys = copied_keys(&files, &contract.parcel_media.display.source_formats)?;
    let queue = format!(
        "https://sqs.{}.amazonaws.com/{}/{}",
        setting("PURGE_REGION")?,
        setting("PURGE_ACCOUNT")?,
        setting("PURGE_QUEUE")?
    );
    Queue::open(&queue).await.send(&keys).await
}

fn setting(name: &str) -> Result<String, settings::Refused> {
    settings::required(&format!("{PREFIX}_{name}"))
}

/// Says what the run did, in counts alone: `summary`, what is closed after it and how much of that it changed.
fn report(mut summary: serde_json::Value, closed: &Closed, moves: &Moves) -> anyhow::Result<()> {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for thing in closed.keys() {
        *kinds.entry(thing.kind()).or_default() += 1;
    }
    let opened = moves
        .values()
        .filter(|state| **state == State::Opened)
        .count();
    summary["closed_now"] = json!(kinds);
    summary["newly_closed"] = (moves.len() - opened).into();
    summary["opened"] = opened.into();
    // The rows are what people asked for: a code change owes none.
    if let Some(version) = code_change::rebuild()? {
        summary[code_change::REBUILT_UNDER] = version.into();
    }
    println!("public-closing {summary}");
    pipes::outcome(
        if moves.is_empty() {
            "unchanged"
        } else {
            "changed"
        },
        Some(&summary),
    );
    Ok(())
}

/// A row of [`last_sql`].
#[derive(Deserialize)]
struct Last {
    revision: i64,
}

/// The last revision of the closings' `rows`, 0 of none.
pub(crate) fn last_sql(rows: &str) -> String {
    format!("SELECT coalesce(max(revision), 0) AS revision FROM {rows}")
}

/// One run of the lane.
pub(crate) async fn run() -> anyhow::Result<()> {
    let connections = connections()?;
    let mut asked = asked()?;

    let directory = PathBuf::from(setting("WORK_ROOT")?);
    let table = SILVER_PUBLIC_CLOSING.table_name;
    let lakehouse = Lakehouse::open(&directory, &[table.as_str()]).await?;
    let rows = lakehouse.at_head(table).await?;
    let before: i64 = lakehouse
        .rows::<Last>(&last_sql(&rows))?
        .first()
        .context("DuckDB counted no revision")?
        .revision;
    let closed: Closed = lakehouse
        .rows::<Row>(&closed_sql(&rows)?)?
        .into_iter()
        .map(Into::into)
        .collect();
    let bronze = R2ObjectStorage::from_env()?;
    let decided = last_decided(decided::read(&bronze, DECISIONS).await?)?;
    let next = revision_after(before, &decided);

    let sales = Sales::of(&lakehouse);
    let mut stands = stands(&closed, &decided);
    let (mut named, mut shared) = (Named::new(), 0);
    if let Some((thing, state)) = &mut asked {
        if thing.sale().is_some() && !stands.contains_key(thing) {
            (named, shared) = sales.name(&BTreeSet::from([thing.clone()])).await?;
            // As the tables write its number, whichever way a person did.
            thing.clone_from(named.keys().next().context("no sale was found")?);
        }
        let decision = decision(thing, *state, next, &decided, &stands)?;
        let pool = ledger_pool::connect(&settings::required("DATABASE_URL")?).await?;
        let (ledger, at) = (decided::Ledger::new(pool), time_of(decision.revision)?);
        decided::write(&ledger, &bronze, DECISIONS, &decision.line, at).await?;
        stands.insert(thing.clone(), *state);
    }

    let closed_sales: BTreeSet<Thing> = stands
        .iter()
        .filter(|(thing, state)| thing.sale().is_some() && **state == State::Closed)
        .map(|(sale, _)| sale.clone())
        .collect();
    // Another request does not wait for what the sales closed before it have come to name: a run their tables start closes
    // that.
    let of_sales = asked
        .as_ref()
        .is_none_or(|(thing, state)| *state == State::Closed && thing.sale().is_some());
    let unsaid = closed_sales.iter().any(|sale| !closed.contains_key(sale));
    if (of_sales || unsaid) && !named.keys().eq(&closed_sales) {
        // All of them at once: a file that closed sales alone name is no open sale's any more.
        (named, shared) = sales.name(&closed_sales).await?;
    }
    let moves = moves(&stands, &named, &closed);
    let revision = if moves.is_empty() { before } else { next };
    let closed = after(closed, &moves, revision);

    // Before the table, which no door waits for. While nothing is closed too: where there is no file, the documents' door
    // stays shut.
    let door = DoorFile::of(&closed, connections.public_closing.schema_version, revision)?;
    let written = write(&connections.public_closing, &door).await?;
    let written_at = Instant::now();
    if !moves.is_empty() {
        let path = directory.join("rows.jsonl");
        std::fs::write(&path, lines(&moves, revision)?)?;
        lakehouse
            .append_run(table, &path, &format!("revision-{revision}"))
            .await?;
    }
    // Every closed file, not this run's: a run tried again finds its rows there and has none of its own.
    // shortcut: a purge is a few keys a closed file, keep the last purged revision once there are thousands.
    if !door.files.is_empty() {
        purge(&door.files, written_at, &connections).await?;
    }
    let summary = json!({
        "revision": revision, "decided_before": decided.len(), "file_written": written,
        "purged_files": door.files.len(),
        // Of several sales' notices: closed only by their own name.
        "shared_attachments": shared,
    });
    report(summary, &closed, &moves)
}

/// The tables that say what a sale names, each at the head it had when a sale was first asked for.
struct Sales<'a> {
    lakehouse: &'a Lakehouse,
    at: OnceCell<HashMap<&'static str, String>>,
}

impl<'a> Sales<'a> {
    fn of(lakehouse: &'a Lakehouse) -> Self {
        Self {
            lakehouse,
            at: OnceCell::new(),
        }
    }

    async fn heads(&self) -> anyhow::Result<HashMap<&'static str, String>> {
        self.lakehouse.make(closed_sales::LOT_RULE)?;
        let mut at = HashMap::new();
        for contract in closed_sales::READS {
            let name = contract.table_name;
            at.insert(name.as_str(), self.lakehouse.at_head(name).await?);
        }
        Ok(at)
    }

    /// What each of `sales` names, itself among it, and how many files of theirs other sales on show name too, which stay
    /// open.
    ///
    /// # Errors
    /// A sale is none or more than one of the store's.
    async fn name(&self, sales: &BTreeSet<Thing>) -> anyhow::Result<(Named, i64)> {
        let mut named = Named::new();
        if sales.is_empty() {
            return Ok((named, 0));
        }
        let asked = sales
            .iter()
            .map(Thing::asked)
            .collect::<anyhow::Result<Vec<_>>>()?;
        let at = self.at.get_or_try_init(|| self.heads()).await?;
        let mut shared = 0;
        let closes = closed_sales::closes_sql(&asked, at)?;
        for row in self.lakehouse.rows::<Closes>(&closes)? {
            shared += row.shared_files.unwrap_or(0);
            let thing = Thing {
                court_office_code: row.court_office_code,
                case_no: row.case_no,
                cltr_mng_no: row.cltr_mng_no,
                lane: row.lane,
                place_id: row.place_id,
                file_hash: row.file_hash,
            };
            let sale = thing.sale().context("a sale's row names no sale")?;
            named.entry(sale).or_default().insert(thing);
        }
        ensure!(
            named.len() == sales.len() && named.iter().all(|(sale, names)| names.contains(sale)),
            "{} sales were asked for and {} found: a number is none, or of more than one sale",
            sales.len(),
            named.len()
        );
        Ok((named, shared))
    }
}

/// What is closed now, of the table's `rows`.
fn closed_sql(rows: &str) -> anyhow::Result<String> {
    Ok(SILVER_PUBLIC_CLOSING
        .current_row_latest()
        .context("silver.public_closing keeps no newest row per key")?
        .current_rows_sql(
            rows,
            &[
                "revision",
                "row_state",
                "court_office_code",
                "case_no",
                "cltr_mng_no",
                "lane",
                "place_id",
                "file_hash",
            ],
            "TRUE",
        ))
}

/// The table's row that puts `thing` in `state` as `revision`.
fn line(thing: &Thing, state: State, revision: i64) -> anyhow::Result<String> {
    let mut row = serde_json::to_value(thing)?;
    row["revision"] = revision.into();
    row["row_state"] = serde_json::to_value(state)?;
    row["subject"] = thing.subject().into();
    row["kind"] = thing.kind().into();
    row["recorded_at_utc"] = time_of(revision)?
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
        .into();
    Ok(row.to_string())
}

/// The table's rows of `moves`, a line each.
fn lines(moves: &Moves, revision: i64) -> anyhow::Result<String> {
    moves
        .iter()
        .map(|(thing, state)| Ok(line(thing, *state, revision)? + "\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use collect::recording_ledger::RecordingLedger;
    use foundation_outbox::FileObjectStorage;
    use foundation_publisher_silver::{
        duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::stage_run_rows,
    };
    use tempfile::TempDir;

    use super::*;

    const HASH: &str = "9999999999999999999999999999999999999999999999999999999999999999";
    const PLACE: &str = "99999999-9999-7999-8999-999999999999";

    fn thing(columns: serde_json::Value) -> anyhow::Result<Thing> {
        Ok(serde_json::from_value(columns)?)
    }

    /// A made-up sale, its document and its file.
    fn sale() -> anyhow::Result<[Thing; 3]> {
        Ok([
            thing(json!({"cltr_mng_no": "9999-1"}))?,
            thing(
                json!({"cltr_mng_no": "9999-1", "lane": "parcel-public-auction", "place_id": PLACE}),
            )?,
            thing(json!({"cltr_mng_no": "9999-1", "file_hash": HASH}))?,
        ])
    }

    #[test]
    fn a_request_names_one_thing() -> anyhow::Result<()> {
        for one in [
            json!({"court_office_code": "B999999", "case_no": "1"}),
            json!({"cltr_mng_no": "9999-1"}),
            json!({"file_hash": HASH}),
            json!({"lane": "parcel-public-auction"}),
            json!({"lane": "parcel-public-auction", "place_id": PLACE}),
        ] {
            thing(one.clone())?
                .check()
                .with_context(|| one.to_string())?;
        }
        for none in [
            json!({}),
            json!({"case_no": "1"}),
            json!({"cltr_mng_no": " "}),
            json!({"file_hash": "9"}),
            json!({"place_id": PLACE}),
            json!({"lane": "parcel-public-auction", "place_id": PLACE.replace('-', "")}),
            json!({"lane": "parcel-public-auction", "place_id": "AAAAAAAA-9999-7999-8999-999999999999"}),
            json!({"file_hash": "A".repeat(64)}),
            json!({"lane": "no-such-lane"}),
            json!({"cltr_mng_no": "9999-1", "file_hash": HASH}),
        ] {
            assert!(thing(none.clone())?.check().is_err(), "{none}");
        }
        assert!(thing(json!({"case": "9999-1"})).is_err());
        Ok(())
    }

    /// Bronze as a run finds and leaves it.
    struct Bronze {
        root: TempDir,
        store: FileObjectStorage,
        ledger: RecordingLedger,
    }

    impl Bronze {
        fn new() -> anyhow::Result<Self> {
            let root = tempfile::tempdir()?;
            Ok(Self {
                store: FileObjectStorage::new(root.path())?,
                ledger: RecordingLedger::default(),
                root,
            })
        }

        /// The decisions' files, the ledger not asked.
        fn keys(&self) -> anyhow::Result<Vec<String>> {
            let folder = "bronze/source=perfectory__public_closing";
            let held = self.root.path().join(folder);
            if !held.exists() {
                return Ok(Vec::new());
            }
            std::fs::read_dir(held)?
                .map(|file| Ok(format!("{folder}/{}", file?.file_name().to_string_lossy())))
                .collect()
        }

        async fn decided(&self) -> anyhow::Result<Decided> {
            last_decided(decided::lines(&self.store, self.keys()?).await?)
        }

        /// A run asked to put `thing` in `state`, as far as what it writes here.
        async fn asked(
            &self,
            thing: &Thing,
            state: State,
            closed: &Closed,
            revision: i64,
        ) -> anyhow::Result<()> {
            let decided = self.decided().await?;
            let decision = decision(thing, state, revision, &decided, &stands(closed, &decided))?;
            let at = time_of(decision.revision)?;
            decided::write(&self.ledger, &self.store, DECISIONS, &decision.line, at).await
        }

        /// The rest of that run, or a run asked for nothing, as `revision`: what is closed after it of what was `closed`.
        async fn made(
            &self,
            closed: Closed,
            named: &Named,
            revision: i64,
        ) -> anyhow::Result<Closed> {
            let stands = stands(&closed, &self.decided().await?);
            let moves = moves(&stands, named, &closed);
            Ok(after(closed, &moves, revision))
        }
    }

    #[tokio::test]
    async fn a_sale_closes_and_opens_with_all_it_names_and_nothing_closed_by_its_own_name(
    ) -> anyhow::Result<()> {
        let [case, document, file] = sale()?;
        let own = thing(json!({"lane": "parcel-public-auction", "place_id": PLACE}))?;
        let named = Named::from([(
            case.clone(),
            BTreeSet::from([case.clone(), document.clone(), file.clone()]),
        )]);
        let bronze = Bronze::new()?;
        let none = Closed::new();
        bronze.asked(&own, State::Closed, &none, 1).await?;
        let closed = bronze.made(none, &Named::new(), 1).await?;
        bronze.asked(&case, State::Closed, &closed, 2).await?;
        let closed = bronze.made(closed, &named, 2).await?;
        assert_eq!(
            serde_json::to_value(DoorFile::of(&closed, 1, 2)?)?,
            json!({"schema_version": 1, "revision": 2, "files": [HASH], "lanes": [],
                   "documents": {"parcel-public-auction": [PLACE]},
                   "case_documents": {"parcel-public-auction": {PLACE: 2}},
                   "sections": {"public_auction": {"whole": false, "places": [PLACE], "cases": {PLACE: 2}}}})
        );
        // Asked again, and by a run its inputs started: nothing moves until the sale names another place.
        bronze.asked(&case, State::Closed, &closed, 3).await?;
        assert_eq!(bronze.keys()?.len(), 2);
        assert_eq!(bronze.made(closed.clone(), &named, 3).await?, closed);
        let mut more = named.clone();
        let another = Thing {
            place_id: Some("99999999-9999-7999-8999-999999999998".to_owned()),
            ..document
        };
        more.entry(case.clone())
            .or_default()
            .insert(another.clone());
        let mut wider = closed.clone();
        wider.insert(another, 3);
        assert_eq!(bronze.made(closed.clone(), &more, 3).await?, wider);
        // Its file alone does not open; the sale does, and what was closed by its own name stays.
        let alone = thing(json!({"file_hash": HASH}))?;
        assert!(bronze
            .asked(&alone, State::Opened, &closed, 4)
            .await
            .is_err());
        assert_eq!(bronze.keys()?.len(), 2);
        bronze.asked(&case, State::Opened, &closed, 4).await?;
        assert_eq!(
            bronze.made(closed, &named, 4).await?,
            Closed::from([(own, 1)])
        );
        Ok(())
    }

    #[tokio::test]
    async fn what_was_decided_is_closed_again_of_a_table_that_was_lost() -> anyhow::Result<()> {
        let [case, document, file] = sale()?;
        let stays = thing(json!({"court_office_code": "B999999", "case_no": "1"}))?;
        let lane = thing(json!({"lane": "parcel-court-auction"}))?;
        let named = Named::from([
            (case.clone(), BTreeSet::from([case.clone(), document, file])),
            (
                stays.clone(),
                BTreeSet::from([
                    stays.clone(),
                    Thing {
                        file_hash: Some(HASH.to_owned()),
                        ..stays.clone()
                    },
                ]),
            ),
        ]);
        let bronze = Bronze::new()?;
        let mut closed = Closed::new();
        for (revision, (thing, state)) in (1..).zip([
            (&case, State::Closed),
            (&lane, State::Closed),
            (&stays, State::Closed),
            (&case, State::Opened),
            (&lane, State::Opened),
            (&lane, State::Closed),
        ]) {
            bronze.asked(thing, state, &closed, revision).await?;
            closed = bronze.made(closed, &named, revision).await?;
        }
        assert_eq!(closed.len(), 3);
        assert_eq!(bronze.keys()?.len(), 6);

        let again = bronze.made(Closed::new(), &named, 7).await?;
        assert!(again.keys().eq(closed.keys()));
        // The number a bake left out before says nothing of these.
        assert!(again.values().all(|revision| *revision == 7));
        assert!(revision_after(0, &bronze.decided().await?) > 7);
        Ok(())
    }

    #[tokio::test]
    async fn a_run_cut_short_after_its_decision_is_finished_by_the_next() -> anyhow::Result<()> {
        let file = thing(json!({"file_hash": HASH}))?;
        let bronze = Bronze::new()?;
        bronze
            .asked(&file, State::Closed, &Closed::new(), 1)
            .await?;
        // Asked for nothing, it closes the file. Asked the same, it writes no second one.
        let closed = bronze.made(Closed::new(), &Named::new(), 2).await?;
        assert_eq!(closed, Closed::from([(file.clone(), 2)]));
        bronze
            .asked(&file, State::Closed, &Closed::new(), 3)
            .await?;
        assert_eq!(bronze.keys()?.len(), 1);
        assert_eq!(bronze.ledger.objects()?.len(), 1);

        // An opening cut short is finished too.
        bronze.asked(&file, State::Opened, &closed, 4).await?;
        assert!(bronze.made(closed, &Named::new(), 5).await?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn what_the_table_alone_says_is_closed_stays_until_it_is_opened() -> anyhow::Result<()> {
        let file = thing(json!({"file_hash": HASH}))?;
        let bronze = Bronze::new()?;
        let closed = Closed::from([(file.clone(), 1)]);
        assert_eq!(bronze.made(closed.clone(), &Named::new(), 2).await?, closed);
        bronze.asked(&file, State::Opened, &closed, 3).await?;
        assert!(bronze.made(closed, &Named::new(), 3).await?.is_empty());
        Ok(())
    }

    #[test]
    fn a_lane_closed_whole_closes_every_section_it_became() -> anyhow::Result<()> {
        let closed = Closed::from([(thing(json!({"lane": "building"}))?, 3)]);
        let file = DoorFile::of(&closed, 1, 3)?;
        assert_eq!(
            file.sections.keys().collect::<Vec<_>>(),
            ["buildings", "units"]
        );
        assert!(file.sections.values().all(|section| section.whole));
        let contract: serde_json::Value = serde_json::from_str(R2_CONNECTION_CONTRACT)?;
        let lanes = contract["by_pnu_lanes"]
            .as_object()
            .context("the gateways' lanes")?;
        for lane in lanes.keys().map(String::as_str).chain(["parcel"]) {
            assert!(!sections_of(lane)?.is_empty(), "{lane}");
        }
        // The file there was written before the sections were.
        let before = json!({"schema_version": 1, "revision": 2, "files": [], "lanes": ["building"], "documents": {},
                            "case_documents": {}});
        let before: DoorFile = serde_json::from_value(before)?;
        assert_ne!(before, DoorFile::of(&closed, 1, 2)?, "it is written anew");
        Ok(())
    }

    #[test]
    fn the_rows_of_a_move_are_the_tables_and_the_last_of_a_thing_stands() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
        let [case, document, file] = sale()?;
        let path = root.path().join("rows.jsonl");
        let closing = [case, document, file.clone()].map(|thing| (thing, State::Closed));
        let opening = BTreeMap::from([(file, State::Opened)]);
        std::fs::write(
            &path,
            lines(&BTreeMap::from(closing), 1)? + &lines(&opening, 2)?,
        )?;
        assert_eq!(
            stage_run_rows(&stage, &SILVER_PUBLIC_CLOSING, &path, "revision-1")?,
            4
        );
        let rows = "(SELECT * FROM id_run_rows)";
        let closed = stage
            .json_rows(&closed_sql(rows)?)?
            .iter()
            .map(|row| Ok(serde_json::from_str::<Row>(row)?.into()))
            .collect::<anyhow::Result<Closed>>()?;
        assert_eq!(
            closed.keys().map(Thing::subject).collect::<Vec<_>>(),
            [
                "case/9999-1".to_owned(),
                format!("document/9999-1/parcel-public-auction/{PLACE}"),
            ]
        );
        let last: Last = serde_json::from_str(&stage.json_rows(&last_sql(rows))?[0])?;
        assert_eq!(last.revision, 2);
        Ok(())
    }

    #[test]
    fn a_closed_files_copies_are_named_in_every_format_cloudflare_makes_sizes_of(
    ) -> anyhow::Result<()> {
        let formats = connections()?.parcel_media.display.source_formats;
        let keys = copied_keys(&[HASH], &formats)?;
        assert_eq!(keys.len(), formats.len());
        assert!(keys.contains(&format!("media/display/sha256/{HASH}.jpg")));
        Ok(())
    }
}
