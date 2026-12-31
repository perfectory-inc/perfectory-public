//! `close-public`: closes or opens one thing the public could see, as the Dagster lane `public_closing`.
//!
//! A person's run names one sale, document, file or lane (`REQUEST`). `silver.public_closing` gets a row of it and, for a
//! sale, of each place its documents are under and each file it names; the builds of the documents leave out what the
//! table's current rows name. Every door reads one private file instead (contract `public_closing`), written here from
//! the same rows, so a thing is closed before anything is built again. A sale's places open by themselves once a bake
//! counted none of it in what it baked (closings_left_out.rs).
//!
//! A run its inputs started asks for nothing: it closes what a closed sale has come to name since. No line of a log says
//! what was closed, and no row says why: the run's reason does.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    time::Duration,
};

use anyhow::{bail, ensure, Context as _};
use foundation_listing_api::purge::Queue;
use foundation_outbox::object_storage::{
    ConditionalWrite, ObjectStorageService as _, ObjectWriteMode, PutObjectRequest,
    R2ObjectStorage, WorkStoreSettings,
};
use foundation_publisher_core::{by_pnu_gateway_contract::ByPnuLane, code_change, pipes};
use foundation_publisher_silver::closed_sales::{self, Closes, Sale};
use foundation_shared_kernel::{
    content_addressed_key, settings, MediaFormat, ObjectKeyPrefix, Sha256Hex,
};
use lakehouse_domain::SILVER_PUBLIC_CLOSING;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    closings_left_out::{last_sql, Last},
    edge_copy,
    intelligence_documents_load::Lakehouse,
};

const R2_CONNECTION_CONTRACT: &str = include_str!("../../../config/r2-connections.contract.json");
/// The lane's environment prefix (contract `collect.command_env_prefixes`).
const PREFIX: &str = "FOUNDATION_PLATFORM_PUBLIC_CLOSING";
const CLOSED: &str = "closed";
/// Of a row that opens what it names again.
const OPENED: &str = "removed";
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
            ByPnuLane::named(lane)?.context("the contract names no such lane")?;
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

/// What a person asked for.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Request {
    Close(Thing),
    Open(Thing),
}

impl Request {
    const fn thing(&self) -> &Thing {
        match self {
            Self::Close(thing) | Self::Open(thing) => thing,
        }
    }

    /// The same asked of `thing`.
    fn of(&self, thing: Thing) -> Self {
        match self {
            Self::Close(_) => Self::Close(thing),
            Self::Open(_) => Self::Open(thing),
        }
    }
}

/// What is closed now and the revision that closed it.
type Closed = BTreeMap<Thing, i64>;

#[derive(Deserialize)]
struct ClosedRow {
    revision: i64,
    court_office_code: Option<String>,
    case_no: Option<String>,
    cltr_mng_no: Option<String>,
    lane: Option<String>,
    place_id: Option<String>,
    file_hash: Option<String>,
}

impl From<ClosedRow> for (Thing, i64) {
    fn from(row: ClosedRow) -> Self {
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

/// What the run closes and opens over what is `closed`. `named` gives what the sales it looks at name now: the request's,
/// or every closed one for a run without a request.
fn moves(
    request: Option<&Request>,
    closed: &Closed,
    named: &BTreeMap<Thing, BTreeSet<Thing>>,
) -> anyhow::Result<BTreeMap<Thing, &'static str>> {
    let mut moves = BTreeMap::new();
    let mut opened = None;
    match request {
        Some(Request::Close(thing)) => {
            moves.insert(thing.clone(), CLOSED);
        }
        Some(Request::Open(thing)) => {
            for each in closed.keys() {
                if each == thing || each.sale().as_ref() == Some(thing) {
                    moves.insert(each.clone(), OPENED);
                }
            }
            ensure!(
                !moves.is_empty(),
                "what is to be opened is not closed by its own name: a sale's document or file opens with its sale"
            );
            opened = thing.sale();
        }
        None => {}
    }
    for (sale, names) in named {
        if opened.as_ref() != Some(sale) {
            moves.extend(names.iter().map(|name| (name.clone(), CLOSED)));
        }
    }
    moves.retain(|thing, state| *state == OPENED || !closed.contains_key(thing));
    Ok(moves)
}

/// `closed` once `moves` were made as `revision`.
fn after(mut closed: Closed, moves: &BTreeMap<Thing, &'static str>, revision: i64) -> Closed {
    for (thing, state) in moves {
        if *state == OPENED {
            closed.remove(thing);
        } else {
            closed.insert(thing.clone(), revision);
        }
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

/// Writes `file` where the doors read it, over the one there: whether any of them read another. `before` is the table's
/// last revision: a file past it is a run's whose rows never reached the table, and only the same thing asked for again
/// may write over it.
async fn write(policy: &Policy, file: &DoorFile, before: i64) -> anyhow::Result<bool> {
    let store = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
    let key = &policy.object_key;
    let over = if store.object_exists(key).await? {
        let (bytes, version) = store.get_object_bytes_and_e_tag(key).await?;
        let there: DoorFile = serde_json::from_slice(&bytes).context("the closed file")?;
        if there == *file {
            return edge_copy::keep(&store, key).await;
        }
        ensure!(
            there.revision <= before,
            "{key} is of a run whose rows are not in the table: ask for what it asked for again, before anything else"
        );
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

/// One run of the lane.
pub(crate) async fn run() -> anyhow::Result<()> {
    let setting = |name: &str| settings::required(&format!("{PREFIX}_{name}"));
    let connections = connections()?;
    let policy = &connections.public_closing;
    let request: Option<Request> = settings::one(&format!("{PREFIX}_REQUEST"))?
        .map(|request| serde_json::from_str(&request))
        .transpose()
        // The error would quote what was asked for.
        .map_err(|_| {
            anyhow::anyhow!("the request is not close or open with the columns of one thing")
        })?;
    if let Some(request) = &request {
        request.thing().check()?;
    }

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
        .rows::<ClosedRow>(&closed_sql(&rows)?)?
        .into_iter()
        .map(Into::into)
        .collect();

    let mut sales: BTreeSet<Thing> = closed
        .keys()
        .filter(|thing| thing.kind() == "case")
        .cloned()
        .collect();
    let closed_before = sales.clone();
    if let Some(request) = &request {
        sales = request.thing().sale().into_iter().collect();
    }
    let mut at = HashMap::new();
    if !sales.is_empty() {
        lakehouse.make(closed_sales::LOT_RULE)?;
        for contract in closed_sales::READS {
            let name = contract.table_name;
            at.insert(name.as_str(), lakehouse.at_head(name).await?);
        }
    }
    let (mut named, mut shared) = sales_name(&lakehouse, &at, &sales)?;
    // The sale as the tables write its number, whichever way a person did.
    let request = request.map(|request| match named.keys().next() {
        Some(sale) => request.of(sale.clone()),
        None => request,
    });
    if matches!(request, Some(Request::Close(_))) && !named.is_empty() && !closed_before.is_empty()
    {
        // With those closed before it: a file that closed sales alone name is no open sale's any more.
        let all = named.keys().chain(&closed_before).cloned().collect();
        (named, shared) = sales_name(&lakehouse, &at, &all)?;
    }
    let moves = moves(request.as_ref(), &closed, &named)?;
    let revision = before + i64::from(!moves.is_empty());

    if !moves.is_empty() {
        // Named by its revision: the run tried again finds its rows on its candidate and appends none twice.
        let run_id = format!("revision-{revision}");
        let path = directory.join("rows.jsonl");
        std::fs::write(&path, lines(&moves, revision)?)?;
        lakehouse.append_run(table, &path, &run_id).await?;
    }
    let closed = after(closed, &moves, revision);
    // While nothing is closed too: where there is no file, the documents' door stays shut.
    let door = DoorFile::of(&closed, policy.schema_version, revision)?;
    let written = write(policy, &door, before).await?;

    // Every closed file, not this run's: a run tried again finds its rows there and has none of its own.
    // shortcut: a purge is a few keys a closed file, keep the last purged revision once there are thousands.
    let files: Vec<&str> = door.files.iter().map(String::as_str).collect();
    if !files.is_empty() {
        // Every door is past its hold first, or one would put a copy back after the purge.
        tokio::time::sleep(Duration::from_secs(policy.hold_seconds) + LAST_READ).await;
        let queue = format!(
            "https://sqs.{}.amazonaws.com/{}/{}",
            setting("PURGE_REGION")?,
            setting("PURGE_ACCOUNT")?,
            setting("PURGE_QUEUE")?
        );
        let keys = copied_keys(&files, &connections.parcel_media.display.source_formats)?;
        Queue::open(&queue).await.send(&keys).await?;
    }

    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for thing in closed.keys() {
        *kinds.entry(thing.kind()).or_default() += 1;
    }
    let opened = moves.values().filter(|state| **state == OPENED).count();
    let mut summary = json!({
        "revision": revision, "closed_now": kinds, "newly_closed": moves.len() - opened, "opened": opened,
        "file_written": written, "purged_files": files.len(),
        // Of several sales' notices: closed only by their own name.
        "shared_attachments": shared,
    });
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

/// What each of `sales` names in the tables `at` holds, itself among it, and how many files of theirs other sales on show
/// name too, which stay open.
///
/// # Errors
/// A sale is none or more than one of the store's.
fn sales_name(
    lakehouse: &Lakehouse,
    at: &HashMap<&str, String>,
    sales: &BTreeSet<Thing>,
) -> anyhow::Result<(BTreeMap<Thing, BTreeSet<Thing>>, i64)> {
    let mut named: BTreeMap<Thing, BTreeSet<Thing>> = BTreeMap::new();
    if sales.is_empty() {
        return Ok((named, 0));
    }
    let asked = sales
        .iter()
        .map(Thing::asked)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let mut shared = 0;
    for row in lakehouse.rows::<Closes>(&closed_sales::closes_sql(&asked, at)?)? {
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

/// What is closed now, of the table's `rows`.
fn closed_sql(rows: &str) -> anyhow::Result<String> {
    Ok(SILVER_PUBLIC_CLOSING
        .current_row_latest()
        .context("silver.public_closing keeps no newest row per key")?
        .current_rows_sql(
            rows,
            &[
                "revision",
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

/// The table's rows of `moves`, a line each.
fn lines(moves: &BTreeMap<Thing, &'static str>, revision: i64) -> anyhow::Result<String> {
    let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let mut lines = String::new();
    for (thing, state) in moves {
        let mut row = serde_json::to_value(thing)?;
        row["revision"] = revision.into();
        row["row_state"] = (*state).into();
        row["subject"] = thing.subject().into();
        row["kind"] = thing.kind().into();
        row["recorded_at_utc"] = at.as_str().into();
        lines.push_str(&format!("{row}\n"));
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use foundation_publisher_silver::{
        duckdb_parquet_stage::DuckDbParquetStage, intelligence_documents_stage::stage_run_rows,
    };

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

    #[test]
    fn a_sale_closes_and_opens_with_all_it_names_and_nothing_closed_by_its_own_name(
    ) -> anyhow::Result<()> {
        let [case, document, file] = sale()?;
        let own = thing(json!({"lane": "parcel-public-auction", "place_id": PLACE}))?;
        let named = BTreeMap::from([(
            case.clone(),
            BTreeSet::from([case.clone(), document.clone(), file.clone()]),
        )]);
        let first = moves(
            Some(&Request::Close(own.clone())),
            &Closed::new(),
            &BTreeMap::new(),
        )?;
        let closed = after(Closed::new(), &first, 1);
        let second = moves(Some(&Request::Close(case.clone())), &closed, &named)?;
        assert_eq!(second.len(), 3);
        let closed = after(closed, &second, 2);
        assert_eq!(
            serde_json::to_value(DoorFile::of(&closed, 1, 2)?)?,
            json!({"schema_version": 1, "revision": 2, "files": [HASH], "lanes": [],
                   "documents": {"parcel-public-auction": [PLACE]},
                   "case_documents": {"parcel-public-auction": {PLACE: 2}},
                   "sections": {"public_auction": {"whole": false, "places": [PLACE], "cases": {PLACE: 2}}}})
        );
        // Asked again, and by a run its inputs started: nothing moves until the sale names another place.
        assert!(moves(Some(&Request::Close(case.clone())), &closed, &named)?.is_empty());
        assert!(moves(None, &closed, &named)?.is_empty());
        let mut more = named.clone();
        let another = Thing {
            place_id: Some("99999999-9999-7999-8999-999999999998".to_owned()),
            ..document.clone()
        };
        more.entry(case.clone())
            .or_default()
            .insert(another.clone());
        assert_eq!(
            moves(None, &closed, &more)?,
            BTreeMap::from([(another, CLOSED)])
        );
        // Its file alone does not open; the sale does, and what was closed by its own name stays.
        let alone = thing(json!({"file_hash": HASH}))?;
        assert!(moves(Some(&Request::Open(alone)), &closed, &BTreeMap::new()).is_err());
        let third = moves(Some(&Request::Open(case)), &closed, &named)?;
        assert_eq!(after(closed, &third, 3), Closed::from([(own, 1)]));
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
        for lane in ByPnuLane::all()? {
            assert!(!sections_of(lane.name())?.is_empty(), "{}", lane.name());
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
        let closing = BTreeMap::from([(case, CLOSED), (document, CLOSED), (file.clone(), CLOSED)]);
        let opening = BTreeMap::from([(file, OPENED)]);
        std::fs::write(&path, lines(&closing, 1)? + &lines(&opening, 2)?)?;
        assert_eq!(
            stage_run_rows(&stage, &SILVER_PUBLIC_CLOSING, &path, "revision-1")?,
            4
        );
        let rows = "(SELECT * FROM id_run_rows)";
        let closed = stage
            .json_rows(&closed_sql(rows)?)?
            .iter()
            .map(|row| Ok(serde_json::from_str::<ClosedRow>(row)?.into()))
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
