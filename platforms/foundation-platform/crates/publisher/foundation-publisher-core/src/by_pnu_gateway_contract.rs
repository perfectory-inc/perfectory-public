//! Typed access to the by-PNU gateway sections of the R2 connection contract.
//!
//! The contract JSON is the SSOT:
//! the exports, the manifest publisher, and the by-PNU gateway Worker
//! (`services/foundation-by-pnu-gateway`, both lanes) all read the same blocks, so the key grammar the uploader
//! writes under and the grammar the Workers resolve are one fact. Every lane shares one shape.
//!
//! Besides the parcel and building lanes, the contract's `by_pnu_lanes` names lanes that serve
//! from section packs only, each a Gold panel of one kind of data. Nothing of such
//! a lane is written in code: its manifest unit, environment prefix and commands follow from its
//! name. A lane that names a `host` and a `kind` writes only what differs per
//! lane; its gateway block is the host lane's, with the kind in its paths (`resolve_lane_entry`).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, versions_of, LakehouseTableContract,
    GOLD_BUILDING_PANEL, GOLD_PARCEL_PANEL,
};
use serde::Deserialize;

const R2_CONNECTION_CONTRACT: &str =
    include_str!("../../../../config/r2-connections.contract.json");
const CDN_FRONT_DOOR_CONTRACT: &str =
    include_str!("../../../../config/cdn-front-door.contract.json");

/// The by-PNU serving lanes. Everything a lane differs by is named here once: the parcel and
/// building lanes in code, every other lane in the contract's `by_pnu_lanes`.
#[derive(Clone, Copy, Debug)]
pub enum ByPnuLane {
    Parcel,
    Building,
    /// A lane the contract's `by_pnu_lanes` names, served from section packs only.
    Pack(&'static PackLane),
}

impl PartialEq for ByPnuLane {
    fn eq(&self, other: &Self) -> bool {
        self.unit() == other.unit()
    }
}

impl Eq for ByPnuLane {}

impl ByPnuLane {
    /// Every lane: the parcel and building lanes, then the contract's in name order.
    ///
    /// # Errors
    /// Returns an error when the contract cannot be read.
    pub fn all() -> anyhow::Result<Vec<Self>> {
        let mut lanes = vec![Self::Parcel, Self::Building];
        lanes.extend(contract()?.by_pnu_lanes.values().map(Self::Pack));
        Ok(lanes)
    }

    /// The lane a name (`parcel`, `building`, or a `by_pnu_lanes` key) names.
    ///
    /// # Errors
    /// Returns an error when the contract cannot be read.
    pub fn named(name: &str) -> anyhow::Result<Option<Self>> {
        Ok(Self::all()?.into_iter().find(|lane| lane.name() == name))
    }

    /// The lane's name: the word in its commands and its bake script's argument.
    pub fn name(self) -> &'static str {
        match self {
            Self::Parcel => "parcel",
            Self::Building => "building",
            Self::Pack(lane) => &lane.name,
        }
    }

    /// The manifest's `unit` and the state's lane name.
    pub fn unit(self) -> &'static str {
        match self {
            Self::Parcel => "parcel-by-pnu",
            Self::Building => "building-by-pnu",
            Self::Pack(lane) => &lane.unit,
        }
    }

    /// The lane a manifest `unit` names.
    pub fn from_unit(unit: &str) -> Option<Self> {
        Self::all()
            .ok()?
            .into_iter()
            .find(|lane| lane.unit() == unit)
    }

    /// The word error messages use for one object of the lane.
    pub fn noun(self) -> &'static str {
        match self {
            Self::Parcel => "parcel",
            Self::Building => "building",
            Self::Pack(lane) => &lane.noun,
        }
    }

    /// The prefix of every environment variable the lane's commands read.
    pub fn env_prefix(self) -> &'static str {
        match self {
            Self::Parcel => "FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING",
            Self::Building => "FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING",
            Self::Pack(lane) => &lane.env_prefix,
        }
    }

    /// The Gold table the lane bakes: a contract lane's `gold_table`; for the parcel and building
    /// lanes, their panel's table of appended row versions, the profiles built on AWS. A panel without one is named itself, and the bake refuses a table
    /// that is not a versions table before anything is read.
    pub fn gold(self) -> &'static LakehouseTableContract {
        match self {
            Self::Parcel => versions_or_itself(&GOLD_PARCEL_PANEL),
            Self::Building => versions_or_itself(&GOLD_BUILDING_PANEL),
            Self::Pack(lane) => lane.gold,
        }
    }

    /// The contract lane, when this is one: it serves from section packs only.
    pub const fn pack_lane(self) -> Option<&'static PackLane> {
        match self {
            Self::Pack(lane) => Some(lane),
            Self::Parcel | Self::Building => None,
        }
    }

    /// One environment variable of the lane.
    pub fn env(self, name: &str) -> String {
        format!("{}_{name}", self.env_prefix())
    }

    /// The lane's gateway block.
    pub fn policy(self) -> anyhow::Result<&'static ByPnuGatewayPolicy> {
        let contract = contract()?;
        Ok(match self {
            Self::Parcel => &contract.parcel_by_pnu_gateway,
            Self::Building => &contract.building_by_pnu_gateway,
            Self::Pack(lane) => &lane.gateway,
        })
    }

    /// The hostname that reaches the lane's Worker itself: the origin hostname of the front
    /// door whose gateway is that Worker, keyed by Worker because every door shares one public
    /// hostname (a kind lane is its host's Worker). A publish's capabilities check goes
    /// here, because CloudFront answers the public name from its cache.
    ///
    /// # Errors
    /// Returns an error when a contract cannot be read or no door fronts the lane's Worker.
    pub fn worker_hostname(self) -> anyhow::Result<&'static str> {
        let worker = self.policy()?.worker_name.as_str();
        front_door_origins()?
            .get(worker)
            .map(String::as_str)
            .ok_or_else(|| anyhow::anyhow!("no front door fronts the {worker} Worker"))
    }

    /// The lane's section packs block.
    pub fn section_packs(self) -> anyhow::Result<&'static LaneSectionPacks> {
        use anyhow::Context as _;
        self.policy()?
            .section_packs
            .as_ref()
            .with_context(|| format!("the {} lane serves no section packs", self.noun()))
    }
}

#[derive(Debug, Deserialize)]
struct R2ConnectionContract {
    schema_version: u64,
    parcel_by_pnu_gateway: ByPnuGatewayPolicy,
    building_by_pnu_gateway: ByPnuGatewayPolicy,
    by_pnu_serving_patches: ByPnuServingPatchPolicy,
    by_pnu_section_packs: SectionPackPolicy,
    /// The `by_pnu_lanes` entries as written; `contract()` resolves them into `by_pnu_lanes`.
    #[serde(default, rename = "by_pnu_lanes")]
    lane_entries: BTreeMap<String, serde_json::Value>,
    #[serde(skip)]
    by_pnu_lanes: BTreeMap<String, PackLane>,
}

/// The gateway blocks a derived lane may name as its `host`.
pub const LANE_HOSTS: [&str; 2] = ["parcel_by_pnu_gateway", "building_by_pnu_gateway"];

/// The only fields a lane with a `host` writes by hand: the kind line. A kind
/// built from its own Silver names its Spark `producer`; the bake serves it alike.
const DERIVED_LANE_HAND_FIELDS: [&str; 14] = [
    "decision",
    "host",
    "kind",
    "section",
    "columns",
    "producer",
    "document_key_suffix",
    "documents_follow_lane",
    "documents_follow_lane_reason",
    "spark_held_test",
    // The Gold join columns: the lakehouse contract's, not the gateway's.
    "place_identity",
    // The kind has a table of appended row versions beside the replaced one
    // (`versions_table`), and the lane bakes it once `gold_table` names it.
    "versions_table",
    "gold_table",
    // The versions table's name once the kind's component switched to the
    // Lakekeeper catalog (`lakehouse_domain::versions_table_name`).
    "versions_twin",
];

/// The Gold a kind lane bakes and serves: `gold.<lane with - as _>`, the
/// table a `MERGE` replaces rows of, or the table of appended row versions beside it once the line
/// declares it (`versions_table: true`) and names it (`gold_table`). No other place builds a
/// lane's table from its name; `by_pnu_kinds.py` `line_tables` resolves the same.
///
/// # Errors
/// Refuses a `versions_table` that is not `true`, and a `gold_table` that is not the declared
/// versions table.
pub fn kind_lane_gold_table(
    name: &str,
    fields: &serde_json::Map<String, serde_json::Value>,
) -> Result<String, String> {
    let replaced = format!("gold.{}", name.replace('-', "_"));
    let declared = match fields.get("versions_table") {
        None => false,
        Some(serde_json::Value::Bool(true)) => true,
        Some(_) => {
            return Err(format!(
                "by_pnu_lanes.{name}.versions_table says only true, or is left out"
            ))
        }
    };
    let versions = lakehouse_domain::versions_table_name(
        &replaced,
        fields
            .get("versions_twin")
            .and_then(serde_json::Value::as_str),
    );
    match fields.get("gold_table") {
        None => Ok(replaced),
        Some(stated) if declared && stated.as_str() == Some(versions.as_str()) => Ok(versions),
        Some(_) => Err(format!(
            "by_pnu_lanes.{name}.gold_table names only {versions}, beside versions_table: a kind              that bakes {replaced} leaves the field out"
        )),
    }
}

/// A lane entry as the pack-only machinery reads it. An entry without a `host` is written whole.
/// An entry with one (a kind line) is its host's gateway block with `{kind}/` inserted before the
/// `by-pnu` segment of its request path and object keys and before the `packs` segment of its
/// pack root, one `documents` section, the kind lanes' bake capability, its document schema by
/// name, its Gold table ([`kind_lane_gold_table`]), the host lane as its latency baseline and the
/// documents it follows (unless the line names another), and the rule's latency bound. The Worker
/// (`lane.ts`) applies the same paths; the contract's `by_pnu_lane_rule.test_vectors` hold both
/// to them.
pub fn resolve_lane_entry(
    name: &str,
    entry: &serde_json::Value,
    contract: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    use serde_json::{json, Value};
    let Some(fields) = entry.as_object() else {
        return Err(format!("by_pnu_lanes.{name} is not an object"));
    };
    let Some(host) = fields.get("host") else {
        // A lane written whole states its own gateway block, but not its document
        // schema: that is its subject in the schema registry, as a kind line's is.
        let mut whole = entry.clone();
        let whole_fields = whole
            .as_object_mut()
            .ok_or_else(|| format!("by_pnu_lanes.{name} is not an object"))?;
        if let Some(field) = REGISTRY_SCHEMA_FIELDS
            .iter()
            .find(|field| whole_fields.contains_key(**field))
        {
            return Err(format!(
                "by_pnu_lanes.{name}.{field}: a lane's document schema is its subject in the schema \
                 registry, declared in the lane's definition (published_schemas)"
            ));
        }
        insert_registry_schema(name, whole_fields)?;
        return Ok(whole);
    };
    if let Some(field) = fields
        .keys()
        .find(|field| !DERIVED_LANE_HAND_FIELDS.contains(&field.as_str()))
    {
        return Err(format!(
            "by_pnu_lanes.{name}.{field} follows from its host and kind; a \
             lane with a host writes only {DERIVED_LANE_HAND_FIELDS:?}"
        ));
    }
    let host = host
        .as_str()
        .filter(|host| LANE_HOSTS.contains(host))
        .ok_or_else(|| format!("by_pnu_lanes.{name}.host must be one of {LANE_HOSTS:?}"))?;
    let kind = fields
        .get("kind")
        .and_then(Value::as_str)
        .filter(|kind| lane_grammar(kind))
        .ok_or_else(|| format!("by_pnu_lanes.{name}.kind must be lowercase words joined by -"))?;
    let mut block = contract
        .get(host)
        .cloned()
        .ok_or_else(|| format!("the contract has no {host}"))?;
    let host_lane = host.trim_end_matches("_by_pnu_gateway");
    for (pointer, segment) in [
        ("/request_path/prefix", "by-pnu"),
        ("/request_path/capabilities", "by-pnu"),
        ("/object_key/root", "by-pnu"),
        ("/object_key/manifest_object", "by-pnu"),
        ("/object_key/manifest_history_dir", "by-pnu"),
        ("/section_packs/root", "packs"),
    ] {
        let path = block
            .pointer_mut(pointer)
            .ok_or_else(|| format!("{host}{pointer} is missing"))?;
        let derived = path
            .as_str()
            .and_then(|path| with_kind(path, segment, kind))
            .ok_or_else(|| {
                format!("{host}{pointer} has no {segment} segment to put a kind before")
            })?;
        *path = Value::String(derived);
    }
    // The `places` index is the parcel lane's own: a lane derived from its
    // block packs its documents and finds PNUs through the parcel lane's index.
    if let Some(packs) = block
        .pointer_mut("/section_packs")
        .and_then(Value::as_object_mut)
    {
        packs.remove("index_sections_reason");
        if let Some(Value::Array(index)) = packs.remove("index_sections") {
            if let Some(Value::Array(sections)) = packs.get_mut("sections") {
                sections.retain(|section| !index.contains(section));
            }
        }
    }
    let derived = block
        .as_object_mut()
        .ok_or_else(|| format!("{host} is not an object"))?;
    derived.insert("pack_only".to_owned(), json!(true));
    insert_registry_schema(name, derived)?;
    derived.insert(
        "gold_table".to_owned(),
        json!(kind_lane_gold_table(name, fields)?),
    );
    derived.insert("documents_follow_lane".to_owned(), json!(host_lane));
    if let Some(Value::Object(request_path)) = derived.get_mut("request_path") {
        request_path.insert("accepted_queries".to_owned(), json!([]));
        request_path.remove("accepted_queries_reason");
    }
    if let Some(Value::Object(packs)) = derived.get_mut("section_packs") {
        packs.insert("sections".to_owned(), json!(["documents"]));
        packs.insert("anchor_section".to_owned(), json!("documents"));
        packs.remove("sections_reason");
    }
    for (field, value) in fields {
        if !["host", "kind", "section", "columns"].contains(&field.as_str()) {
            derived.insert(field.clone(), value.clone());
        }
    }
    Ok(block)
}

/// The fields a lane's document schema resolves to, which no lane line states.
const REGISTRY_SCHEMA_FIELDS: [&str; 4] = [
    "document_schema_version",
    "document_schema_version_reason",
    "document_schema_expands",
    "document_schema_revision",
];

/// A pack lane's document schema is its subject in the schema registry, declared in
/// the lane's definition: the version it bakes is the current revision's string, and every other
/// string of the same major is one it expands (FULL compatible by the registry's check). A lane the
/// registry does not list resolves without one, which `PackLane` refuses.
fn insert_registry_schema(
    name: &str,
    fields: &mut serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    use serde_json::json;
    let Some(subject) =
        crate::schema_registry::subject_of_lane(name).map_err(|error| error.to_string())?
    else {
        return Ok(());
    };
    let current = &subject.current().schema_version;
    let expands = subject
        .wire_versions()
        .into_iter()
        .filter(|version| version != current)
        .collect::<Vec<_>>();
    fields.insert("document_schema_version".to_owned(), json!(current));
    fields.insert("document_schema_expands".to_owned(), json!(expands));
    if let Some(revision) = subject.written_revision() {
        fields.insert("document_schema_revision".to_owned(), json!(revision));
    }
    Ok(())
}

/// `path` with `{kind}/` inserted before its last `segment` segment.
fn with_kind(path: &str, segment: &str, kind: &str) -> Option<String> {
    let mut segments = path.split('/').collect::<Vec<_>>();
    let at = segments.iter().rposition(|part| *part == segment)?;
    segments.insert(at, kind);
    Some(segments.join("/"))
}

/// Lowercase words of letters and digits, each starting with a letter, joined by `-`.
fn lane_grammar(name: &str) -> bool {
    name.split('-').all(|word| {
        word.bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase())
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

/// One `by_pnu_lanes` entry as the contract writes it: a gateway block like the parcel and
/// building lanes', and what makes it a lane of its own Gold panel.
#[derive(Debug, Deserialize)]
struct PackLaneEntry {
    /// Always true: a contract lane has no object lane.
    pack_only: bool,
    gold_table: String,
    /// From the lane's subject in the schema registry, never from the line.
    #[serde(default)]
    document_schema_version: String,
    /// The earlier document versions `document_schema_version` only adds optional fields to;
    /// empty when a bump is a whole new generation.
    #[serde(default)]
    document_schema_expands: Vec<String>,
    /// The `schema_revision` a registered subject's documents carry.
    #[serde(default)]
    document_schema_revision: Option<u32>,
    /// The host whose document carries this lane's sections.
    documents_follow_lane: String,
    /// A lane whose document is narrower than a PNU: the Gold column whose value
    /// follows the PNU in the document key.
    #[serde(default)]
    document_key_suffix: Option<KeySuffixEntry>,
    /// A lane whose document content a Spark job writes, not a Rust type: the Spark test that holds
    /// that job's output to the document's record (it was a hand list in the
    /// publisher, `SPARK_HELD`).
    #[serde(default)]
    spark_held_test: Option<String>,
    #[serde(flatten)]
    gateway: ByPnuGatewayPolicy,
}

#[derive(Debug, Deserialize)]
struct KeySuffixEntry {
    column: String,
    pattern: String,
    reason: String,
}

/// What follows the PNU in a lane's document key: a Gold column's value, of the
/// contract's pattern. The key is `<pnu><suffix>`; the request path names it `<pnu>/<suffix>`.
#[derive(Debug)]
pub struct KeySuffix {
    pub column: &'static str,
    pub pattern: regex::Regex,
}

impl KeySuffix {
    /// Whether `suffix` is one of this lane's suffixes.
    #[must_use]
    pub fn admits(&self, suffix: &str) -> bool {
        !suffix.contains('/') && self.pattern.is_match(suffix)
    }
}

/// A lane the contract names, with what follows from its name resolved once.
#[derive(Debug)]
pub struct PackLane {
    name: String,
    unit: String,
    noun: String,
    env_prefix: String,
    /// The Gold panel the lane bakes: one row per PNU, every content column a `*_json` field.
    pub gold: &'static LakehouseTableContract,
    pub document_schema_version: String,
    /// The earlier versions this one expands: documents of them stay served beside
    /// it until the next whole generation.
    pub document_schema_expands: Vec<String>,
    /// The `schema_revision` the lane's documents carry: its registered subject's current revision,
    /// once the registry made one; `None` for every other lane.
    pub document_schema_revision: Option<u32>,
    /// Whether a document too large for one request is served as pages: the lane's schema declares
    /// `page`, so its readers know a page from a whole document.
    pub document_pages: bool,
    pub documents_follow_lane: String,
    /// The document key's suffix, for a lane keyed narrower than a PNU.
    pub key_suffix: Option<KeySuffix>,
    /// The Spark test that holds a Spark-written document's content to its record, when a Spark job
    /// and not a Rust type writes it.
    pub spark_held_test: Option<String>,
    gateway: ByPnuGatewayPolicy,
}

/// The settings naming the served Basin table a takeover across catalogs explains its differences
/// by, after a prefix: the AWS run gets them under the bake
/// lane's (`collect_lane.basin_environment`), which passes them to its full bake under the lane's own
/// ([`ByPnuLane::env`]).
pub const BASIN_SETTINGS: [&str; 3] = [
    "BASIN_TABLE",
    "BASIN_SNAPSHOT_ID",
    "BASIN_METADATA_LOCATION",
];

/// The Gold columns a pack lane's document does not carry: its key and its lineage.
pub const PACK_LANE_NON_CONTENT_COLUMNS: [&str; 4] = [
    "pnu",
    "row_digest",
    "source_snapshot_id",
    "published_at_utc",
];

/// The Gold join columns a kind may carry and its document does not: the parcel's
/// stable place id and what the resolver adds beside it, for the joins made by place
/// id. The lakehouse contract's `by_pnu_kind::PLACE_IDENTITY_COLUMNS` names the id.
pub const PACK_LANE_JOIN_COLUMNS: [&str; 3] = [
    "place_id",
    lakehouse_domain::PLACE_RESOLVER_COLUMNS[0],
    lakehouse_domain::PLACE_RESOLVER_COLUMNS[1],
];

/// The columns a table of appended row versions adds to its replaced table's: its
/// commit number and its removal marker. They order a key's versions and are no part of a document; a
/// lane that bakes such a table (`gold_table`) serves the same documents the replaced table's would.
pub const PACK_LANE_VERSION_COLUMNS: [&str; 2] = [
    lakehouse_domain::GOLD_VERSION_SEQ_COLUMN,
    lakehouse_domain::GOLD_VERSIONS_REMOVAL_COLUMN,
];

/// Whether a Gold column is part of a pack lane's document.
#[must_use]
pub fn pack_lane_content_column(column: &str) -> bool {
    !PACK_LANE_NON_CONTENT_COLUMNS.contains(&column)
        && !PACK_LANE_JOIN_COLUMNS.contains(&column)
        && !PACK_LANE_VERSION_COLUMNS.contains(&column)
}

/// `replaced`'s table of appended row versions, or `replaced` itself when it has none.
fn versions_or_itself(
    replaced: &'static LakehouseTableContract,
) -> &'static LakehouseTableContract {
    versions_of(replaced.table_name.as_str())
        .and_then(industrial_complex_lakehouse_contract_by_table_name)
        .unwrap_or(replaced)
}

/// Resolves one entry, refusing a name, a baseline, a Gold table or a document the pack-only
/// machinery cannot serve.
fn pack_lane(name: &str, entry: PackLaneEntry) -> Result<PackLane, String> {
    if !lane_grammar(name) || ["parcel", "building"].contains(&name) {
        return Err(format!(
            "by_pnu_lanes names a lane {name:?} outside the lane grammar"
        ));
    }
    if !entry.pack_only {
        return Err(format!(
            "by_pnu_lanes.{name} must be pack_only: it has no object lane"
        ));
    }
    if !["parcel", "building"].contains(&entry.documents_follow_lane.as_str()) {
        return Err(format!(
            "by_pnu_lanes.{name}.documents_follow_lane must be parcel or building, not {:?}",
            entry.documents_follow_lane
        ));
    }
    let gold = industrial_complex_lakehouse_contract_by_table_name(&entry.gold_table).ok_or_else(
        || {
            format!(
                "by_pnu_lanes.{name}.gold_table {} is no lakehouse contract",
                entry.gold_table
            )
        },
    )?;
    let columns = gold
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>();
    let content = columns
        .iter()
        .filter(|column| pack_lane_content_column(column))
        .collect::<Vec<_>>();
    if !PACK_LANE_NON_CONTENT_COLUMNS
        .iter()
        .all(|column| columns.contains(column))
        || content.is_empty()
        || !content.iter().any(|column| column.ends_with("_json"))
    {
        return Err(format!(
            "{} is not a by-PNU panel: a pack-only document carries every column but \
             {PACK_LANE_NON_CONTENT_COLUMNS:?}, at least one a *_json field",
            entry.gold_table
        ));
    }
    if entry.document_schema_version.trim().is_empty() || entry.gateway.section_packs.is_none() {
        return Err(format!(
            "by_pnu_lanes.{name} names no document schema or no section packs: a pack lane's \
             document schema is its subject in the schema registry, declared in the lane's \
             definition (published_schemas)"
        ));
    }
    let key_suffix = match entry.document_key_suffix {
        None => None,
        Some(suffix) => {
            let column = gold
                .columns
                .iter()
                .map(|column| column.name)
                .find(|column| *column == suffix.column)
                .filter(|column| !column.ends_with("_json") && pack_lane_content_column(column))
                .ok_or_else(|| {
                    format!(
                        "by_pnu_lanes.{name}.document_key_suffix.column {:?} is no plain content \
                         column of {}",
                        suffix.column, entry.gold_table
                    )
                })?;
            if suffix.reason.trim().is_empty() {
                return Err(format!(
                    "by_pnu_lanes.{name}.document_key_suffix names no reason"
                ));
            }
            let pattern =
                regex::Regex::new(&format!("^(?:{})$", suffix.pattern)).map_err(|error| {
                    format!("by_pnu_lanes.{name}.document_key_suffix.pattern: {error}")
                })?;
            Some(KeySuffix { column, pattern })
        }
    };
    Ok(PackLane {
        name: name.to_owned(),
        unit: format!("{name}-by-pnu"),
        noun: name.replace('-', " "),
        env_prefix: format!(
            "FOUNDATION_PLATFORM_{}_BY_PNU_SERVING",
            name.replace('-', "_").to_ascii_uppercase()
        ),
        gold,
        document_schema_version: entry.document_schema_version,
        document_schema_expands: entry.document_schema_expands,
        document_schema_revision: entry.document_schema_revision,
        document_pages: crate::schema_registry::lane_document_declares(name, "page")
            .map_err(|error| format!("{error:#}"))?,
        documents_follow_lane: entry.documents_follow_lane,
        key_suffix,
        spark_held_test: entry.spark_held_test,
        gateway: entry.gateway,
    })
}

#[derive(Debug, Deserialize)]
pub struct ByPnuGatewayPolicy {
    /// The live Worker's script name.
    pub worker_name: String,
    pub public_hostname: String,
    pub object_key: ByPnuObjectKeyPolicy,
    pub request_path: ByPnuRequestPath,
    pub content_type: String,
    pub cache_control: String,
    pub manifest_cache_control: String,
    /// The lane's section packs; only the lanes that serve from packs name one.
    #[serde(default)]
    pub section_packs: Option<LaneSectionPacks>,
    /// The lane answers from section packs or not at all: its Worker
    /// has no object path, so no publish may leave its manifest without packs.
    #[serde(default)]
    pub pack_only: bool,
}

/// One lane's section packs: where they live and which sections a document is split into.
#[derive(Debug, Deserialize)]
pub struct LaneSectionPacks {
    pub root: String,
    /// Every section a document is split into, in the order the manifest lists them.
    pub sections: Vec<String>,
    /// The section whose entry decides whether a PNU answers at all (document, tombstone, absent).
    pub anchor_section: String,
    /// Sections keyed by a PNU and never joined into a document (PR 6).
    ///
    /// The parcel lane's [`PLACES_SECTION`], the alias door every lane's Worker reads first.
    #[serde(default)]
    pub index_sections: Vec<String>,
}

/// The parcel lane's index section: each served PNU's `{place_id, place_unit}`.
pub const PLACES_SECTION: &str = "places";

impl LaneSectionPacks {
    /// The sections a document is cut into and joined from: every section but the index sections.
    pub fn document_sections(&self) -> impl Iterator<Item = &String> {
        self.sections
            .iter()
            .filter(|section| !self.index_sections.contains(section))
    }

    /// Whether `section` is an index section, keyed by a PNU.
    pub fn is_index(&self, section: &str) -> bool {
        self.index_sections.iter().any(|index| index == section)
    }
}

/// The pack format shared by every lane.
#[derive(Debug, Deserialize)]
pub struct SectionPackPolicy {
    pub magic: String,
    /// The one pack format: its header states `key_length`.
    pub format_version: u16,
    /// The longest key a pack index holds.
    pub max_key_bytes: usize,
    /// The `schema_version` of the manifest's `section_packs` block.
    pub manifest_section_packs_schema_version: u32,
    /// The block's `schema_version` when a section names a parts index.
    pub manifest_section_packs_parted_schema_version: u32,
    /// How a large dong is cut into parts read whole.
    pub parts: PackPartsPolicy,
    /// What the gateway reads in one GET.
    pub read_path: PackReadPathPolicy,
    /// Digits of the PNU one pack covers: the legal dong.
    pub unit_prefix_length: usize,
    pub compression: String,
    pub suffix: String,
    pub generation_dir_pattern: String,
    pub patch_dir_pattern: String,
    pub content_type: String,
    pub cache_control: String,
    pub max_index_entries: usize,
    /// Days a superseded generation is kept after its successor went live.
    pub superseded_generation_keep_days: i64,
    pub gate_sample: GateSamplePolicy,
}

/// Parts of a large dong.
///
/// A dong of total size S is cut into `ceil(S / part_target_bytes)` parts, a key into part
/// `fnv1a32(anchor) mod K` (its place id, or an index section's PNU: `by_pnu_packs::anchor_of`).
#[derive(Debug, Deserialize)]
pub struct PackPartsPolicy {
    pub part_target_bytes: u64,
    pub hash: String,
    pub hash_test_vectors: Vec<HashTestVector>,
    pub unit_pattern: String,
    pub index_file_name: String,
    pub index_schema_version: String,
}

/// One input and its `fnv1a32`, which the publisher and the Worker are both held to.
#[derive(Debug, Deserialize)]
pub struct HashTestVector {
    pub input: String,
    pub fnv1a32: u32,
}

/// The gateway's read bounds the bake must respect.
#[derive(Debug, Deserialize)]
pub struct PackReadPathPolicy {
    /// The bound a part of a dong cut into parts is held to; now
    /// only a patch over a generation baked in parts is.
    pub whole_pack_max_bytes: u64,
    pub request_cpu_budget: RequestCpuBudget,
    /// The response header in which every 503 names its class (manifest-unavailable,
    /// r2-unavailable, ...): a monitor or canary failure records it beside the status.
    pub outage_header: String,
}

/// The bytes one request copies, bounded so its Worker CPU does not grow with the data:
/// every pack writer refuses a document or a head past them.
#[derive(Debug, Deserialize)]
pub struct RequestCpuBudget {
    /// One document's gzip member, the most one answer copies.
    pub document_max_bytes: u64,
    /// A pack's prefix, header and index, what the Worker reads and keeps of every pack.
    pub pack_head_max_bytes: u64,
    /// How a document past `document_max_bytes` is served instead of refused.
    pub pages: DocumentPagesPolicy,
}

/// A document too large for one request, served as pages: each page's member is
/// at most `page_target_bytes`, and a document is at most `max_pages` pages.
#[derive(Debug, Deserialize)]
pub struct DocumentPagesPolicy {
    pub page_target_bytes: u64,
    /// Past this many bytes unzipped a registered pack lane's document is cut into pages too.
    pub inflated_max_bytes: u64,
    pub max_pages: u32,
}

/// The documents a whole generation names for the checks of its live hostname.
#[derive(Debug, Deserialize)]
pub struct GateSamplePolicy {
    pub size: usize,
    /// Seeds the draw, so every shard and every run draws alike.
    pub seed: String,
    /// How many documents per million a bake records as candidates; above the sample size.
    pub candidates_per_million: u64,
}

#[derive(Debug, Deserialize)]
pub struct ByPnuObjectKeyPolicy {
    pub root: String,
    pub generation_dir_pattern: String,
    pub patch_dir_pattern: String,
    pub pnu_pattern: String,
    pub suffix: String,
    pub manifest_object: String,
    pub manifest_history_dir: String,
}

#[derive(Debug, Deserialize)]
pub struct ByPnuRequestPath {
    pub prefix: String,
    pub capabilities: String,
}

/// How patch generations are bounded. `max_patches` and
/// `max_cumulative_change_ratio` choose between a patch and a full bake; the bake script reads
/// the same block.
///
/// `max_patches` and `pnu_prefix_length` bind only a manifest being **written**. A reader (the
/// gateway Workers, the publisher reading the live manifest, the state report) accepts up to
/// `manifest_patch_ceiling` patches and the prefix length the manifest itself declares, so
/// tuning either value never takes a live lane down or blocks the full bake that repairs it.
#[derive(Debug, Deserialize)]
pub struct ByPnuServingPatchPolicy {
    pub manifest_schema_version: u32,
    pub max_patches: usize,
    /// The most patches any reader accepts. Not a tuning knob: it only ever rises.
    pub manifest_patch_ceiling: usize,
    pub max_cumulative_change_ratio: f64,
    /// Where a patch stops being cheaper than a full bake, measured; the bound
    /// may not exceed it.
    pub cumulative_change_break_even_ratio: f64,
    /// The measurement behind both numbers.
    pub max_cumulative_change_ratio_reason: String,
    pub max_delta_fraction: f64,
    pub pnu_prefix_length: usize,
    pub tombstone_schema_version: String,
    pub tombstone_max_bytes: usize,
    /// The 시도 a lane's takeover bakes alone first (W129, owner 2026-12-16).
    pub takeover_first_sido: TakeoverFirstSido,
}

/// The 시도 a by-PNU lane's takeover bakes alone first; the run bakes the rest and publishes only
/// when `first_sido_held` holds.
#[derive(Debug, Deserialize)]
pub struct TakeoverFirstSido {
    /// Its PNU prefix.
    pub prefix: String,
    /// Why this one.
    pub reason: String,
}

/// Refuses patch bounds that cannot all hold, a cumulative bound above the measured break-even, and a
/// lane of more than one section while the break-even is the one-section measurement.
/// `section_counts` is each lane's (name, number of document sections): an index section (the parcel
/// lane's `places`) holds a few bytes a key beside its documents and does not move the break-even.
fn check_patch_bounds(
    patches: &ByPnuServingPatchPolicy,
    section_counts: &[(&str, usize)],
) -> Result<(), String> {
    if patches.max_patches == 0
        || patches.max_patches > patches.manifest_patch_ceiling
        || !(patches.max_cumulative_change_ratio > 0.0
            && patches.max_cumulative_change_ratio <= patches.max_delta_fraction
            && patches.max_delta_fraction <= 1.0)
        || !PNU_PREFIX_LENGTHS.contains(&patches.pnu_prefix_length)
    {
        return Err("by_pnu_serving_patches holds bounds that cannot all hold".to_owned());
    }
    if patches.max_cumulative_change_ratio_reason.trim().is_empty() {
        return Err(
            "by_pnu_serving_patches.max_cumulative_change_ratio needs its reason".to_owned(),
        );
    }
    if !(patches.max_cumulative_change_ratio <= patches.cumulative_change_break_even_ratio
        && patches.cumulative_change_break_even_ratio <= 1.0)
    {
        return Err(format!(
            "by_pnu_serving_patches.max_cumulative_change_ratio {} is above the measured break-even {}: \
             past it a patch costs more than the full bake it avoids",
            patches.max_cumulative_change_ratio, patches.cumulative_change_break_even_ratio
        ));
    }
    if let Some((lane, sections)) = section_counts.iter().find(|(_, sections)| *sections > 1) {
        return Err(format!(
            "lane {lane} serves {sections} sections, but the patch break-even was measured on lanes \
             of one section; measure it before such a lane bakes"
        ));
    }
    Ok(())
}

/// Bytes of a section pack before its header: magic, format version, reserved,
/// header length, index length. The pack module lays them out; the contract check needs the size.
pub const PACK_PREFIX_BYTES: usize = 20;

/// The prefix lengths a PNU (19 digits) can have.
pub const PNU_PREFIX_LENGTHS: std::ops::RangeInclusive<usize> = 1..=19;

fn contract() -> anyhow::Result<&'static R2ConnectionContract> {
    static CONTRACT: OnceLock<Result<R2ConnectionContract, String>> = OnceLock::new();
    CONTRACT
        .get_or_init(|| {
            let mut contract: R2ConnectionContract =
                serde_json::from_str(R2_CONNECTION_CONTRACT)
                    .map_err(|error| format!("invalid R2 connection contract: {error}"))?;
            let written: serde_json::Value = serde_json::from_str(R2_CONNECTION_CONTRACT)
                .map_err(|error| format!("invalid R2 connection contract: {error}"))?;
            for (name, entry) in std::mem::take(&mut contract.lane_entries) {
                let entry: PackLaneEntry =
                    serde_json::from_value(resolve_lane_entry(&name, &entry, &written)?)
                        .map_err(|error| format!("by_pnu_lanes.{name}: {error}"))?;
                let lane = pack_lane(&name, entry)?;
                contract.by_pnu_lanes.insert(name, lane);
            }
            if contract.schema_version != 2 {
                return Err(format!(
                    "R2 connection contract schema must be 2, got {}",
                    contract.schema_version
                ));
            }
            let mut sections = Vec::new();
            for (name, gateway) in [
                ("parcel", &contract.parcel_by_pnu_gateway),
                ("building", &contract.building_by_pnu_gateway),
            ] {
                if let Some(packs) = &gateway.section_packs {
                    sections.push((name, packs.document_sections().count()));
                }
            }
            for (name, lane) in &contract.by_pnu_lanes {
                if let Some(packs) = &lane.gateway.section_packs {
                    sections.push((name.as_str(), packs.document_sections().count()));
                }
            }
            check_patch_bounds(&contract.by_pnu_serving_patches, &sections)?;
            check_section_packs(&contract)?;
            Ok(contract)
        })
        .as_ref()
        .map_err(|message| anyhow::anyhow!(message.clone()))
}

/// Each front door's origin hostname by the Worker its gateway block names
/// (`config/cdn-front-door.contract.json` `doors.<name>.gateway`).
fn front_door_origins() -> anyhow::Result<&'static BTreeMap<String, String>> {
    static ORIGINS: OnceLock<Result<BTreeMap<String, String>, String>> = OnceLock::new();
    ORIGINS
        .get_or_init(|| {
            let doors: serde_json::Value = serde_json::from_str(CDN_FRONT_DOOR_CONTRACT)
                .map_err(|error| format!("invalid front door contract: {error}"))?;
            let written: serde_json::Value = serde_json::from_str(R2_CONNECTION_CONTRACT)
                .map_err(|error| format!("invalid R2 connection contract: {error}"))?;
            let mut origins = BTreeMap::new();
            for (name, door) in doors["doors"].as_object().into_iter().flatten() {
                let Some(gateway) = door.get("gateway").and_then(serde_json::Value::as_str) else {
                    continue;
                };
                // A top-level gateway block, or a dotted path into one (`by_pnu_lanes.<lane>`).
                let block = gateway.split('.').fold(&written, |block, part| &block[part]);
                let worker = block["worker_name"].as_str();
                let origin = door["origin_hostname"].as_str();
                let (Some(worker), Some(origin)) = (worker, origin) else {
                    return Err(format!(
                        "front door {name}: {gateway} names no worker_name, or the door no origin_hostname"
                    ));
                };
                origins.insert(worker.to_owned(), origin.to_owned());
            }
            Ok(origins)
        })
        .as_ref()
        .map_err(|message| anyhow::anyhow!(message.clone()))
}

/// Refuses a pack block whose parts cannot all hold: the format is read by two languages, so a
/// value either side cannot honour is a contract error, not a runtime surprise.
fn check_section_packs(contract: &R2ConnectionContract) -> Result<(), String> {
    let packs = &contract.by_pnu_section_packs;
    let sample = &packs.gate_sample;
    if packs.magic.len() != 8
        || packs.format_version == 0
        || !(20..=255).contains(&packs.max_key_bytes)
        || packs.compression != "gzip"
        || !(1..=19).contains(&packs.unit_prefix_length)
        || packs.max_index_entries == 0
        || sample.size == 0
        || sample.seed.is_empty()
        || !(1..=1_000_000).contains(&sample.candidates_per_million)
    {
        return Err("by_pnu_section_packs holds values the pack format cannot honour".to_owned());
    }
    // The parts are computed by two languages: the hash must be the one both
    // implement, and the test vectors must hold for the publisher's, here, at every start.
    let parts = &packs.parts;
    if parts.hash != "fnv1a32"
        || parts.hash_test_vectors.is_empty()
        || parts
            .hash_test_vectors
            .iter()
            .any(|vector| crate::r2_layout::by_pnu_packs::fnv1a32(&vector.input) != vector.fnv1a32)
        || parts.part_target_bytes == 0
        || packs.read_path.request_cpu_budget.document_max_bytes == 0
        || packs.read_path.request_cpu_budget.pack_head_max_bytes == 0
        || packs.read_path.request_cpu_budget.pages.page_target_bytes == 0
        || packs.read_path.request_cpu_budget.pages.page_target_bytes
            > packs.read_path.request_cpu_budget.document_max_bytes
        || packs.read_path.request_cpu_budget.pages.inflated_max_bytes == 0
        || !(2..=99).contains(&packs.read_path.request_cpu_budget.pages.max_pages)
        || parts.part_target_bytes > packs.read_path.whole_pack_max_bytes
        || parts.index_file_name.is_empty()
        || parts.index_schema_version.is_empty()
        || packs.manifest_section_packs_parted_schema_version
            <= packs.manifest_section_packs_schema_version
        || regex::Regex::new(&format!("^(?:{})$", parts.unit_pattern)).is_err()
    {
        return Err(
            "by_pnu_section_packs.parts holds values the publisher and the Worker cannot both \
             honour"
                .to_owned(),
        );
    }
    for gateway in [
        &contract.parcel_by_pnu_gateway,
        &contract.building_by_pnu_gateway,
    ]
    .into_iter()
    .chain(contract.by_pnu_lanes.values().map(|lane| &lane.gateway))
    {
        let Some(lane) = &gateway.section_packs else {
            continue;
        };
        let mut seen = std::collections::BTreeSet::new();
        let named = lane.sections.iter().all(|section| {
            !section.is_empty()
                && section
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                && seen.insert(section.as_str())
        });
        if !named
            || !seen.contains(lane.anchor_section.as_str())
            || lane.is_index(&lane.anchor_section)
            || lane
                .index_sections
                .iter()
                .any(|index| index != PLACES_SECTION || !seen.contains(index.as_str()))
            || lane.root.ends_with('/')
        {
            return Err(format!(
                "section_packs under {} must name distinct lowercase sections including its anchor",
                lane.root
            ));
        }
    }
    Ok(())
}

/// The pack format every lane shares.
pub fn section_pack_policy() -> anyhow::Result<&'static SectionPackPolicy> {
    Ok(&contract()?.by_pnu_section_packs)
}

/// The patch bounds shared by both lanes.
pub fn by_pnu_serving_patch_policy() -> anyhow::Result<&'static ByPnuServingPatchPolicy> {
    Ok(&contract()?.by_pnu_serving_patches)
}

#[cfg(test)]
mod tests;
