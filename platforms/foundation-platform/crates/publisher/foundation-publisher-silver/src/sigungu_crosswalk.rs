//! The 시군구 crosswalk the hub exports compose PNUs through (root ADR-0103, ADR-0142, ADR-0143,
//! ADR-0145, ADR-0635).
//!
//! The HUB building-register feed carries the authority-current merged 시군구 code (12xxx,
//! 전남광주통합특별시) while the cadastral map still keys parcels by the superseded codes (29xxx 광주
//! / 46xxx 전남).
//!
//! **The crosswalk is a view of the code change table, not a record of its own (root ADR-0145).**
//! `silver.legal_dong_code_change` is the one record of region code changes; the legal-dong
//! pairing lane (`run-lineage-stewardship`) appends to it and writes the 시군구 view of it to
//! [`CROSSWALK_TABLE`], one build per pairing, old → new: the pairs, the merged 시도 they govern, the
//! full-table snapshot the build was made from and the change table snapshot it was read at (root
//! ADR-0635: the view's rows, where the host wrote it as a projection file). [`hub_sigungu_crosswalk`]
//! pins the tables it reads once ([`CrosswalkPins`]), reads the crosswalk at its head, takes the
//! newest build by the table contract's edition order, and refuses
//!
//! - a table with no build, or a build whose rows disagree on what it was made from;
//! - a stale build: the newest code.go.kr full table [`SNAPSHOT_TABLE`] holds is not the one the
//!   build was made from, so the pairing has not run on it yet;
//! - a build the change table has moved past: a snapshot of [`CHANGE_TABLE`] after the one the build
//!   names that is not a compaction. Only the pairing lane writes rows to that table, as appends; the
//!   maintenance lane compacts it into `replace` snapshots that change no row, so a newer snapshot
//!   alone is not enough ([`confirm_change_table`]);
//! - while `projection.baseline_comparison.required` holds, a build that disagrees with the 27
//!   hand pairs of `sigungu-crosswalk-baseline.json` in a 시도 they govern. Those pairs are
//!   a test fixture; the comparison stays until a live pairing run reproduces them, and that run's
//!   evidence in the contract turns it off ([`BaselineComparison`]).
//!
//! Whether the collector still confirms the code.go.kr table is not this reader's question: it is
//! the freshness of the collector's own asset (the AWS location's `FreshnessPolicy` on
//! `collect/legal_dong_code_changes`, failing after `projection.max_age_days`; coordinator
//! 2026-12-02, root ADR-0635).
//!
//! The hub's placeholder codes and the absent-시도 row bound are facts about the HUB feed, not about
//! code changes; they live in `hub-register-feed.contract.json`.
//!
//! The kernel stays pure: it never reads infra files; every export layer loads the crosswalk here
//! and passes it in. A 시도 the crosswalk governs is not commentary: every hub 시군구 code under it
//! must have a mapping and an unmapped one stops the export by name (ADR-0142). Codes outside the
//! governed 시도 pass through composition unchanged (identity), except the declared placeholder
//! codes, which compose no PNU.
//!
//! An ungoverned code whose 시도 the cadastral parcel set does not carry composes a PNU no parcel
//! has — an orphan, invisible to every NULL-share check. The [`SidoTally`] counts rows by 시도
//! against the cadastral set the parcel source contract (`vworld-parcel-source-objects.json`)
//! records, and refuses an export whose rows under one such 시도 exceed the hub feed contract's
//! `absent_sido_row_bound` (ADR-0142).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{bail, ensure, Context};
use chrono::NaiveDate;
use foundation_publisher_core::lakehouse_catalog::CatalogSettings;
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use lakehouse_domain::SILVER_SIGUNGU_CROSSWALK;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotRegistry};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::duckdb_parquet_stage::{
    scan_shaped_select, table_at, DuckDbParquetStage, LakehouseRead,
};

const BASELINE_JSON: &str =
    include_str!("../../../../infra/lakehouse/contracts/sigungu-crosswalk-baseline.json");
const HUB_FEED_JSON: &str =
    include_str!("../../../../infra/lakehouse/contracts/hub-register-feed.contract.json");
const PARCEL_SOURCE_JSON: &str =
    include_str!("../../../../infra/lakehouse/contracts/vworld-parcel-source-objects.json");
const BASELINE_FILE: &str = "sigungu-crosswalk-baseline.json";
const HUB_FEED_FILE: &str = "hub-register-feed.contract.json";

use crate::code_go_kr_legal_dong_contract::CONTRACT_JSON;

/// The 27 hand pairs, the comparison baseline while it is required. Old → new in the view's
/// shape, so the repository holds code pairs in one direction (root ADR-0145).
#[derive(Deserialize)]
struct Baseline {
    sido: Vec<ProjectionSido>,
    sigungu: Vec<ProjectionPair>,
}

/// A merged 시도 and the 시도 it supersedes, internal direction (current → superseded).
struct Governed {
    current_code: String,
    supersedes: Vec<String>,
}

/// One 시군구 pair, internal direction (current → superseded).
struct Pair {
    current_code: String,
    superseded_code: String,
}

#[derive(Deserialize)]
struct HubFeed {
    placeholder_sigungu: HubPlaceholders,
    absent_sido_row_bound: HubBound,
}

#[derive(Deserialize)]
struct HubPlaceholders {
    codes: Vec<String>,
}

#[derive(Deserialize)]
struct HubBound {
    rows: u64,
}

#[derive(Deserialize)]
struct ParcelSource {
    objects: Vec<ParcelSourceObject>,
}

#[derive(Deserialize)]
struct ParcelSourceObject {
    region_code: String,
    granularity: String,
}

/// The declared table the pairing lane writes each build of the crosswalk to (root ADR-0635).
pub const CROSSWALK_TABLE: lakehouse_domain::TableName = SILVER_SIGUNGU_CROSSWALK.table_name;
/// The code.go.kr full tables, the newest of which a current build was made from.
pub const SNAPSHOT_TABLE: lakehouse_domain::TableName =
    crate::legal_dong_pairing_stage::SNAPSHOT_TABLE;
/// The Iceberg table the crosswalk is a view of, and whose snapshot a build names (root ADR-0145).
pub const CHANGE_TABLE: lakehouse_domain::TableName = crate::legal_dong_pairing_stage::CHANGE_TABLE;
const RUNBOOK: &str = "docs/runbooks/legal-dong-code-changes.md";
use lakehouse_infrastructure::COMPACTION_OPERATION as COMPACTION;

/// The change table's 시도 level and 시군구 level, as a build's `level` column names them.
const SIDO_LEVEL: &str = "sido";
const SIGUNGU_LEVEL: &str = "sigungu";

/// The view's 시도: a merged code and the codes it supersedes, old → new like the table.
#[derive(Deserialize)]
struct ProjectionSido {
    new_code: String,
    old_codes: Vec<String>,
}

/// The view's 시군구 pair, old → new like the table.
#[derive(Deserialize)]
struct ProjectionPair {
    old_code: String,
    new_code: String,
}

/// The crosswalk's rows at its pinned head, and the snapshot table's newest full table (its date and record).
type CrosswalkRead = (Vec<Map<String, Value>>, Option<(NaiveDate, String)>);

/// The newest build of [`CROSSWALK_TABLE`]: what it was made from and its view.
struct Build {
    id: String,
    legal_dong_snapshot_date: String,
    legal_dong_snapshot_record: String,
    change_table_snapshot_id: String,
    sido: Vec<ProjectionSido>,
    sigungu: Vec<ProjectionPair>,
}

#[derive(Deserialize)]
struct SourceContract {
    projection: ProjectionPolicy,
}

#[derive(Deserialize)]
struct ProjectionPolicy {
    baseline_comparison: BaselineComparison,
}

/// `projection.baseline_comparison` of `code-go-kr-legal-dong.contract.json` (root ADR-0145 §3).
///
/// `required: true, retired_by: null` holds the derived crosswalk to the 27 hand pairs. A live
/// pairing run that reproduces them retires the comparison: `required: false` and `retired_by`
/// naming that run. Either half without the other is refused, so the comparison cannot be switched
/// off without saying which run earned it.
#[derive(Debug, Deserialize)]
pub struct BaselineComparison {
    required: bool,
    retired_by: Option<RetirementEvidence>,
}

/// The live run whose projection reproduced the baseline pairs.
#[derive(Debug, Deserialize)]
pub struct RetirementEvidence {
    change_table_snapshot_id: String,
    legal_dong_snapshot_record: String,
    projection_sha256: String,
}

impl BaselineComparison {
    fn from_contract(contract_json: &str) -> anyhow::Result<Self> {
        let comparison = serde_json::from_str::<SourceContract>(contract_json)
            .context(
                "code-go-kr-legal-dong.contract.json has no readable projection.baseline_comparison",
            )?
            .projection
            .baseline_comparison;
        match (comparison.required, comparison.retired_by.as_ref()) {
            (true, None) => {}
            (true, Some(_)) => bail!(
                "code-go-kr-legal-dong.contract.json: projection.baseline_comparison names the run \
                 that retired it but is still required; set required to false or drop retired_by"
            ),
            (false, None) => bail!(
                "code-go-kr-legal-dong.contract.json: projection.baseline_comparison is off without \
                 retired_by; name the live pairing run that reproduced {BASELINE_FILE} \
                 ({RUNBOOK}, 'Retiring the baseline comparison')"
            ),
            (false, Some(evidence)) => ensure!(
                !evidence.change_table_snapshot_id.trim().is_empty()
                    && !evidence.legal_dong_snapshot_record.trim().is_empty()
                    && evidence.projection_sha256.len() == 64
                    && evidence
                        .projection_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit()),
                "code-go-kr-legal-dong.contract.json: projection.baseline_comparison.retired_by must \
                 name the change table snapshot, the full-table record and the projection's sha256"
            ),
        }
        Ok(comparison)
    }
}

fn five_digits(code: &str) -> bool {
    code.len() == 5 && code.bytes().all(|b| b.is_ascii_digit())
}

/// Loads the 시군구 crosswalk the hub exports compose through.
///
/// Root ADR-0143 §5, ADR-0145, ADR-0635. The newest build of [`CROSSWALK_TABLE`] at its head, checked against the baseline while the
/// contract requires it, and shown current against the newest code.go.kr full table and the change
/// table's history. The catalog is the run's (`CatalogSettings`: the lane's client on Lakekeeper).
///
/// # Errors
/// Refuses when the catalog is not configured or cannot be read, the table holds no build, the
/// build is stale or the change table moved past it, it is not a consistent crosswalk, or it
/// disagrees with a required baseline. Every refusal names the runbook step that fixes it.
pub async fn hub_sigungu_crosswalk() -> anyhow::Result<SigunguCrosswalk> {
    let settings = CatalogSettings::reader_from_env().with_context(|| {
        format!(
            "Refusing the export: the lakehouse catalog is not configured, so {CROSSWALK_TABLE} \
             cannot be read ({RUNBOOK}, 'Before a hub export')"
        )
    })?;
    let pins = CrosswalkPins::pin(&settings.rest_catalog().await?).await?;
    // The stage holds a few hundred rows; its directory goes with the read.
    let parent = tempfile::tempdir().context("cannot make the crosswalk read's directory")?;
    let stage =
        DuckDbParquetStage::open_reading_lakehouse(parent.path(), &LakehouseRead::from_env()?)?;
    let (rows, newest_snapshot) = pins.read(&stage)?;
    crosswalk_from_build(
        &rows,
        newest_snapshot.as_ref(),
        pins.change.as_ref(),
        CONTRACT_JSON,
        BASELINE_JSON,
    )
}

/// The tables the crosswalk is read from, pinned once per run.
///
/// The crosswalk's head, the code snapshot table's head, and the change table's history. Every catalog read of the crosswalk,
/// and so an edge of every job whose export composes PNUs through it (root ADR-0624 A1: the run's
/// list refuses any other table).
pub struct CrosswalkPins {
    crosswalk: Option<i64>,
    snapshot: Option<i64>,
    change: Option<IcebergSnapshotRegistry>,
}

impl CrosswalkPins {
    /// Asks the catalog for the three tables, each once.
    ///
    /// # Errors
    /// A catalog that cannot be asked, or a table outside the run's list.
    pub async fn pin(catalog: &IcebergRestCatalog) -> anyhow::Result<Self> {
        let registry = |table: lakehouse_domain::TableName| async move {
            catalog
                .load_snapshot_registry(table)
                .await
                .with_context(|| format!("failed to read the {table} snapshots"))
        };
        Ok(Self {
            crosswalk: registry(CROSSWALK_TABLE)
                .await?
                .and_then(|table| table.head),
            snapshot: registry(SNAPSHOT_TABLE).await?.and_then(|table| table.head),
            change: registry(CHANGE_TABLE).await?,
        })
    }

    /// The crosswalk's rows at its pinned head, and the snapshot table's newest full table.
    ///
    /// `None` for the full table when the snapshot table holds none.
    ///
    /// # Errors
    /// The crosswalk has no snapshot, or `DuckDB` fails a read.
    fn read(&self, stage: &DuckDbParquetStage) -> anyhow::Result<CrosswalkRead> {
        let head = self.crosswalk.with_context(|| {
            format!(
                "Refusing the export: {CROSSWALK_TABLE} holds no build. The legal-dong pairing lane \
                 writes one each time it pairs; let it run ({RUNBOOK}, 'Before a hub export')."
            )
        })?;
        let mut rows: Vec<Map<String, Value>> = Vec::new();
        stage.each_json_row(
            &scan_shaped_select(
                &SILVER_SIGUNGU_CROSSWALK,
                &table_at(
                    CROSSWALK_TABLE.as_str(),
                    lakehouse_infrastructure::SnapshotPin::head(head),
                )?,
            )?,
            |row| {
                rows.push(serde_json::from_str(&row)?);
                Ok(())
            },
        )?;
        let newest = match self.snapshot {
            Some(head) => crate::legal_dong_pairing_stage::newest_snapshot(
                stage,
                &table_at(
                    SNAPSHOT_TABLE.as_str(),
                    lakehouse_infrastructure::SnapshotPin::head(head),
                )?,
            )?,
            None => None,
        };
        Ok((rows, newest))
    }
}

/// The crosswalk of the newest build among `rows`, shown current.
///
/// Current against `newest_snapshot` and the change table's history `change`.
fn crosswalk_from_build(
    rows: &[Map<String, Value>],
    newest_snapshot: Option<&(NaiveDate, String)>,
    change: Option<&IcebergSnapshotRegistry>,
    contract_json: &str,
    baseline_json: &str,
) -> anyhow::Result<SigunguCrosswalk> {
    let build = newest_build(rows)?;
    confirm_snapshot(&build, newest_snapshot)?;
    confirm_change_table(&build, change)?;
    crosswalk_of(build, contract_json, baseline_json)
}

/// The newest build of `rows` by the table contract's edition order, with its rows' view.
fn newest_build(rows: &[Map<String, Value>]) -> anyhow::Result<Build> {
    let newest = SILVER_SIGUNGU_CROSSWALK
        .newest_edition_rows(rows)
        .with_context(|| format!("Refusing the export: {CROSSWALK_TABLE} names no newest build"))?;
    let text = |row: &Map<String, Value>, column: &str| {
        row.get(column)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .with_context(|| {
                format!("Refusing the export: a row of {CROSSWALK_TABLE} has no {column}")
            })
    };
    let first = newest.first().copied().with_context(|| {
        format!(
            "Refusing the export: {CROSSWALK_TABLE} holds no build. The legal-dong pairing lane \
             writes one each time it pairs; let it run ({RUNBOOK}, 'Before a hub export')."
        )
    })?;
    let mut build = Build {
        id: text(first, "build_id")?,
        legal_dong_snapshot_date: text(first, "legal_dong_snapshot_date")?,
        legal_dong_snapshot_record: text(first, "legal_dong_snapshot_record")?,
        change_table_snapshot_id: text(first, "change_table_snapshot_id")?,
        sido: Vec::new(),
        sigungu: Vec::new(),
    };
    let mut sido: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in newest {
        let made_from = [
            text(row, "legal_dong_snapshot_date")?,
            text(row, "legal_dong_snapshot_record")?,
            text(row, "change_table_snapshot_id")?,
        ];
        ensure!(
            made_from
                == [
                    build.legal_dong_snapshot_date.as_str(),
                    build.legal_dong_snapshot_record.as_str(),
                    build.change_table_snapshot_id.as_str(),
                ],
            "Refusing the export: the rows of build {} of {CROSSWALK_TABLE} disagree on what it \
             was made from (one build names one full table and one change table snapshot)",
            build.id
        );
        let (old_code, new_code) = (text(row, "old_code")?, text(row, "new_code")?);
        match text(row, "level")?.as_str() {
            SIDO_LEVEL => sido.entry(new_code).or_default().push(old_code),
            SIGUNGU_LEVEL => build.sigungu.push(ProjectionPair { old_code, new_code }),
            other => bail!(
                "Refusing the export: build {} of {CROSSWALK_TABLE} has a row of level {other:?}, \
                 not {SIDO_LEVEL} or {SIGUNGU_LEVEL}",
                build.id
            ),
        }
    }
    build.sido = sido
        .into_iter()
        .map(|(new_code, old_codes)| ProjectionSido {
            new_code,
            old_codes,
        })
        .collect();
    Ok(build)
}

/// Refuses a build made from another full table than the newest the snapshot table holds.
fn confirm_snapshot(
    build: &Build,
    newest_snapshot: Option<&(NaiveDate, String)>,
) -> anyhow::Result<()> {
    let built_from = NaiveDate::parse_from_str(&build.legal_dong_snapshot_date, "%Y-%m-%d")
        .with_context(|| {
            format!(
                "Refusing the export: build {} of {CROSSWALK_TABLE} has no readable \
                 legal_dong_snapshot_date: {:?}",
                build.id, build.legal_dong_snapshot_date
            )
        })?;
    let (date, record) = newest_snapshot.with_context(|| {
        format!(
            "Refusing the export: {SNAPSHOT_TABLE} holds no full table, so build {} of \
             {CROSSWALK_TABLE} cannot be shown current ({RUNBOOK}, 'Before a hub export')",
            build.id
        )
    })?;
    ensure!(
        *date == built_from && *record == build.legal_dong_snapshot_record,
        "Refusing the export: build {} of {CROSSWALK_TABLE} is stale. It was made from the \
         code.go.kr snapshot {} ({}), but the newest loaded snapshot is {date} ({record}). Let the \
         legal-dong pairing lane run on it ({RUNBOOK}, 'Before a hub export').",
        build.id,
        build.legal_dong_snapshot_date,
        build.legal_dong_snapshot_record
    );
    Ok(())
}

/// Refuses a build the change table has moved past.
///
/// Walking `main` from its head back to the snapshot the build names, every snapshot on the way
/// must be a compaction (root ADR-0635, W121). The build may name a snapshot that expiry has since removed (30 days of compactions and no
/// append): the walk accepts a retained compaction whose parent is the named one. A walk that
/// ends anywhere else cannot show the build current, and is refused. A build that names no
/// snapshot (`""`) was made while the table held none, and is current while it still holds none.
fn confirm_change_table(
    build: &Build,
    change: Option<&IcebergSnapshotRegistry>,
) -> anyhow::Result<()> {
    let id = &build.id;
    let head = change.and_then(|registry| registry.head);
    let named = build.change_table_snapshot_id.trim();
    if named.is_empty() {
        ensure!(
            head.is_none(),
            "Refusing the export: build {id} of {CROSSWALK_TABLE} was made while {CHANGE_TABLE} \
             held no snapshot, and it now holds {head:?}. Let the legal-dong pairing lane run \
             ({RUNBOOK}, 'Before a hub export')."
        );
        return Ok(());
    }
    let named: i64 = named.parse().with_context(|| {
        format!(
            "Refusing the export: build {id} names {CHANGE_TABLE} snapshot {named:?}, not an id"
        )
    })?;
    let (Some(registry), Some(head)) = (change, head) else {
        bail!(
            "Refusing the export: build {id} of {CROSSWALK_TABLE} names {CHANGE_TABLE} snapshot \
             {named}, but the table holds no snapshot"
        );
    };
    let by_id: HashMap<i64, _> = registry
        .snapshots
        .iter()
        .map(|snapshot| (snapshot.snapshot_id, snapshot))
        .collect();
    let mut walked = BTreeSet::new();
    let mut at = head;
    while at != named {
        let Some(snapshot) = by_id.get(&at).filter(|_| walked.insert(at)) else {
            bail!(
                "Refusing the export: {CHANGE_TABLE}'s history from its head no longer reaches \
                 snapshot {named}, which build {id} of {CROSSWALK_TABLE} names, so the build cannot \
                 be shown current. Let the legal-dong pairing lane run ({RUNBOOK}, 'Before a hub \
                 export')."
            );
        };
        ensure!(
            snapshot.operation() == Some(COMPACTION),
            "Refusing the export: {CHANGE_TABLE} has moved past build {id} of {CROSSWALK_TABLE}: \
             its snapshot {at}, after {named} which the build names, is {:?}, not a compaction. Let \
             the legal-dong pairing lane run ({RUNBOOK}, 'Before a hub export').",
            snapshot.operation().unwrap_or("unknown")
        );
        at = snapshot.parent_snapshot_id.with_context(|| {
            format!(
                "Refusing the export: {CHANGE_TABLE} does not descend from snapshot {named}, which \
                 build {id} of {CROSSWALK_TABLE} names"
            )
        })?;
    }
    Ok(())
}

/// The baseline fixture: the 27 hand pairs (embedded), for tests that compose through them.
#[must_use]
pub const fn baseline_fixture_json() -> &'static str {
    BASELINE_JSON
}

/// [`hub_sigungu_crosswalk`] over rows of [`CROSSWALK_TABLE`] already read.
///
/// Under its checks of the newest build itself; whether it is current (the snapshot table, the
/// change table) is not asked.
///
/// # Errors
/// As [`hub_sigungu_crosswalk`], minus the reads and the currency checks.
pub fn hub_sigungu_crosswalk_from_rows(
    rows: &[Map<String, Value>],
) -> anyhow::Result<SigunguCrosswalk> {
    crosswalk_of(newest_build(rows)?, CONTRACT_JSON, BASELINE_JSON)
}

/// The crosswalk of `build`, its pairs consistent.
///
/// While the contract requires it, they are the baseline's in every 시도 the baseline governs.
fn crosswalk_of(
    build: Build,
    contract_json: &str,
    baseline_json: &str,
) -> anyhow::Result<SigunguCrosswalk> {
    let origin = format!("build {} of {CROSSWALK_TABLE}", build.id);
    let (governed, pairs) = composing_direction(&build.sido, &build.sigungu);
    let derived = crosswalk_pairs(&governed, &pairs, &origin)?;
    let comparison = BaselineComparison::from_contract(contract_json)?;
    if comparison.required {
        compare_with_baseline(
            &governed,
            &derived,
            &parse_baseline(baseline_json)?,
            &origin,
        )?;
    }
    let hub_feed = parse_hub_feed(HUB_FEED_JSON)?;
    let provenance = BTreeMap::from([
        ("crosswalk_table".to_owned(), CROSSWALK_TABLE.to_string()),
        ("build_id".to_owned(), build.id),
        (
            "legal_dong_snapshot_date".to_owned(),
            build.legal_dong_snapshot_date,
        ),
        (
            "legal_dong_snapshot_record".to_owned(),
            build.legal_dong_snapshot_record,
        ),
        (
            "change_table_snapshot_id".to_owned(),
            build.change_table_snapshot_id,
        ),
        (
            "baseline_comparison".to_owned(),
            if comparison.required {
                "required".to_owned()
            } else {
                "retired".to_owned()
            },
        ),
    ]);
    SigunguCrosswalk::new(derived, governed.into_iter().map(|sido| sido.current_code))
        .and_then(|crosswalk| crosswalk.with_placeholders(hub_feed.placeholder_sigungu.codes))
        .map(|crosswalk| crosswalk.with_provenance(provenance))
        .with_context(|| format!("Refusing the export: {origin} is not a consistent crosswalk"))
}

/// The table, its builds and the baseline run old → new; the kernel composes current →
/// superseded. This is the one place the direction turns.
fn composing_direction(
    sido: &[ProjectionSido],
    sigungu: &[ProjectionPair],
) -> (Vec<Governed>, Vec<Pair>) {
    let governed = sido
        .iter()
        .map(|sido| Governed {
            current_code: sido.new_code.clone(),
            supersedes: sido.old_codes.clone(),
        })
        .collect();
    let pairs = sigungu
        .iter()
        .map(|pair| Pair {
            current_code: pair.new_code.clone(),
            superseded_code: pair.old_code.clone(),
        })
        .collect();
    (governed, pairs)
}

/// `current → superseded` from one set of 시도 declarations and 시군구 pairs, refusing a non-5-digit
/// code, a repeated current code, and a pair no 시도 declaration's `supersedes` allows.
fn crosswalk_pairs(
    sido: &[Governed],
    sigungu: &[Pair],
    origin: &str,
) -> anyhow::Result<HashMap<String, String>> {
    let supersedes = sido
        .iter()
        .map(|sido| {
            (
                sido.current_code.as_str(),
                sido.supersedes
                    .iter()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>(),
            )
        })
        .collect::<HashMap<_, _>>();
    let mut crosswalk = HashMap::with_capacity(sigungu.len());
    for entry in sigungu {
        ensure!(
            five_digits(&entry.current_code) && five_digits(&entry.superseded_code),
            "{origin}: sigungu crosswalk codes must be 5 digits: {} -> {}",
            entry.superseded_code,
            entry.current_code
        );
        ensure!(
            supersedes
                .get(&entry.current_code[..2])
                .is_some_and(|targets| targets.contains(&entry.superseded_code[..2])),
            "{origin}: sigungu crosswalk maps {} -> {}, which no sido entry's old codes allow",
            entry.superseded_code,
            entry.current_code
        );
        let previous = crosswalk.insert(entry.current_code.clone(), entry.superseded_code.clone());
        ensure!(
            previous.is_none(),
            "{origin}: sigungu crosswalk repeats the new code {}",
            entry.current_code
        );
    }
    Ok(crosswalk)
}

/// Refuses a derived crosswalk that differs from the baseline's hand pairs in a 시도 the baseline
/// governs: the same governed 시도 with the same superseded 시도, and exactly the baseline's pairs
/// under it. A 시도 the baseline does not govern is the derivation's alone (a later merger).
fn compare_with_baseline(
    derived_sido: &[Governed],
    derived: &HashMap<String, String>,
    baseline: &Baseline,
    origin: &str,
) -> anyhow::Result<()> {
    let (baseline_sido, baseline_sigungu) = composing_direction(&baseline.sido, &baseline.sigungu);
    let mut differences = Vec::new();
    for sido in &baseline_sido {
        let expected = sido.supersedes.iter().collect::<BTreeSet<_>>();
        match derived_sido
            .iter()
            .find(|candidate| candidate.current_code == sido.current_code)
        {
            Some(found) if found.supersedes.iter().collect::<BTreeSet<_>>() == expected => {}
            Some(found) => differences.push(format!(
                "sido {} supersedes {:?} in the build but {:?} in the baseline",
                sido.current_code, found.supersedes, sido.supersedes
            )),
            None => differences.push(format!(
                "the build does not govern sido {}",
                sido.current_code
            )),
        }
    }
    let baseline_pairs = baseline_sigungu
        .iter()
        .map(|entry| (entry.current_code.as_str(), entry.superseded_code.as_str()))
        .collect::<BTreeMap<_, _>>();
    for (current, superseded) in &baseline_pairs {
        match derived.get(*current) {
            Some(found) if found == superseded => {}
            Some(found) => differences.push(format!(
                "{found} -> {current} in the build but {superseded} -> {current} in the baseline"
            )),
            None => differences.push(format!(
                "{superseded} -> {current} is in the baseline but not in the build"
            )),
        }
    }
    let governed = baseline_sido
        .iter()
        .map(|sido| sido.current_code.as_str())
        .collect::<BTreeSet<_>>();
    let mut extra = derived
        .iter()
        .filter(|(current, _)| {
            governed.contains(&current[..2]) && !baseline_pairs.contains_key(current.as_str())
        })
        .map(|(current, superseded)| format!("{superseded} -> {current} is not in the baseline"))
        .collect::<Vec<_>>();
    extra.sort();
    differences.extend(extra);
    if differences.is_empty() {
        return Ok(());
    }
    bail!(
        "Refusing the export: the code.go.kr crosswalk {origin} disagrees with the hand pairs of \
         {BASELINE_FILE} in a 시도 they govern (root ADR-0143 §5, ADR-0145 §3): {}. A steward \
         decides which is wrong ({RUNBOOK}, 'When the crosswalk disagrees with the baseline').",
        differences.join("; ")
    )
}

/// The per-export 시도 tally for `crosswalk` over the hub feed's placeholders and bound and the
/// cadastral parcel set.
///
/// # Errors
/// Fails when either contract is unreadable, the cadastral set is empty or inconsistent, or the
/// crosswalk maps onto a 시도 the cadastral set does not carry.
pub fn hub_sido_tally(crosswalk: &SigunguCrosswalk) -> anyhow::Result<SidoTally> {
    SidoTally::from_contracts(crosswalk, HUB_FEED_JSON, PARCEL_SOURCE_JSON)
}

fn parse_baseline(raw: &str) -> anyhow::Result<Baseline> {
    serde_json::from_str(raw).with_context(|| format!("{BASELINE_FILE} is not valid baseline JSON"))
}

fn parse_hub_feed(raw: &str) -> anyhow::Result<HubFeed> {
    serde_json::from_str(raw).with_context(|| format!("{HUB_FEED_FILE} is not valid JSON"))
}

/// The baseline's own hand pairs as a crosswalk, with the hub feed's placeholders. Only tests read
/// it: the exports read the change table's view, and the baseline is at most its comparison.
#[cfg(test)]
pub(crate) fn baseline_crosswalk() -> anyhow::Result<SigunguCrosswalk> {
    parse_crosswalk(BASELINE_JSON, HUB_FEED_JSON)
}

#[cfg(test)]
fn parse_crosswalk(baseline: &str, hub_feed: &str) -> anyhow::Result<SigunguCrosswalk> {
    let baseline = parse_baseline(baseline)?;
    ensure!(
        !baseline.sigungu.is_empty(),
        "{BASELINE_FILE} has no sigungu entries"
    );
    let (sido, sigungu) = composing_direction(&baseline.sido, &baseline.sigungu);
    let crosswalk = crosswalk_pairs(&sido, &sigungu, BASELINE_FILE)?;
    let placeholders = parse_hub_feed(hub_feed)?.placeholder_sigungu.codes;
    SigunguCrosswalk::new(crosswalk, sido.into_iter().map(|sido| sido.current_code))
        .and_then(|crosswalk| crosswalk.with_placeholders(placeholders))
        .with_context(|| format!("{BASELINE_FILE} is not a consistent crosswalk"))
}

/// Hub rows counted by the 시도 of their raw 시군구 code, judged against the cadastral parcel set.
///
/// Feed it each row's `register_parcel_key` (whose first five characters are the raw hub 시군구
/// code, zero-padded) and call [`SidoTally::finish`] before the export counts as done.
#[derive(Debug)]
pub struct SidoTally {
    cadastral_sido: BTreeSet<String>,
    governed_sido: BTreeSet<String>,
    placeholders: BTreeSet<String>,
    absent_sido_row_bound: u64,
    crosswalk_provenance: BTreeMap<String, String>,
    rows_by_sido: BTreeMap<String, u64>,
    placeholder_rows: BTreeMap<String, u64>,
}

impl SidoTally {
    fn from_contracts(
        crosswalk: &SigunguCrosswalk,
        hub_feed: &str,
        parcel_source: &str,
    ) -> anyhow::Result<Self> {
        let hub_feed = parse_hub_feed(hub_feed)?;
        // The served edition's coverage: the 시도 the map carries (root ADR-0148).
        let parcel_source: ParcelSource = serde_json::from_value(
            crate::vworld_parcel_source_contract::served_edition_view(parcel_source)?,
        )
        .context("vworld-parcel-source-objects.json does not list its served edition's objects")?;
        let region_prefixes = |granularity: &str| {
            parcel_source
                .objects
                .iter()
                .filter(|object| object.granularity == granularity)
                .map(|object| object.region_code.get(..2).unwrap_or_default().to_owned())
                .collect::<BTreeSet<_>>()
        };
        let cadastral_sido = region_prefixes("sido");
        ensure!(
            !cadastral_sido.is_empty() && cadastral_sido == region_prefixes("sigungu"),
            "vworld-parcel-source-objects.json must list its sido objects and cover the same \
             sido with its sigungu objects"
        );
        for superseded in crosswalk.superseded_codes() {
            let sido = superseded.get(..2).unwrap_or(superseded);
            ensure!(
                cadastral_sido.contains(sido),
                "the sigungu crosswalk maps a code onto {superseded}, whose sido {sido} the \
                 cadastral parcel set no longer carries"
            );
        }
        Ok(Self {
            cadastral_sido,
            governed_sido: crosswalk.governed_sido().map(str::to_owned).collect(),
            placeholders: hub_feed
                .placeholder_sigungu
                .codes
                .iter()
                .map(|code| format!("{:0>5}", code.trim()))
                .collect(),
            absent_sido_row_bound: hub_feed.absent_sido_row_bound.rows,
            crosswalk_provenance: crosswalk.provenance().clone(),
            rows_by_sido: BTreeMap::new(),
            placeholder_rows: BTreeMap::new(),
        })
    }

    /// Counts one row by the raw 시군구 code at the head of its register parcel key.
    pub fn observe(&mut self, register_parcel_key: &str) {
        let code = register_parcel_key.get(..5).unwrap_or(register_parcel_key);
        if self.placeholders.contains(code) {
            *self.placeholder_rows.entry(code.to_owned()).or_insert(0) += 1;
            return;
        }
        let sido = code.get(..2).unwrap_or(code).to_owned();
        *self.rows_by_sido.entry(sido).or_insert(0) += 1;
    }

    /// Refuses when one 시도 the cadastral parcel set does not carry, and the crosswalk does not
    /// govern, holds more rows than the bound; otherwise returns the counts for the summary.
    ///
    /// # Errors
    /// Fails naming the 시도, its row count, and the bound.
    pub fn finish(&self) -> anyhow::Result<Value> {
        let absent = self
            .rows_by_sido
            .iter()
            .filter(|(sido, _)| {
                !self.cadastral_sido.contains(*sido) && !self.governed_sido.contains(*sido)
            })
            .map(|(sido, rows)| (sido.clone(), *rows))
            .collect::<BTreeMap<_, _>>();
        if let Some((sido, rows)) = absent
            .iter()
            .find(|(_, rows)| **rows > self.absent_sido_row_bound)
        {
            bail!(
                "Refusing the export: {rows} hub rows carry 시도 {sido}, which the cadastral parcel \
                 set does not carry and no merged 시도 governs (bound {}). Their PNUs would be \
                 orphans. If a merger created it, the code.go.kr pairing (root ADR-0143) must \
                 derive its pairs; if the hub uses it for no 시군구, declare it a placeholder in \
                 {HUB_FEED_FILE}.",
                self.absent_sido_row_bound
            );
        }
        Ok(json!({
            "rows_by_sido": self.rows_by_sido,
            "placeholder_rows": self.placeholder_rows,
            "absent_from_cadastre_rows": absent,
            "absent_sido_row_bound": self.absent_sido_row_bound,
            "crosswalk": self.crosswalk_provenance,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        confirm_change_table, crosswalk_from_build, crosswalk_of, newest_build, parse_crosswalk,
        BaselineComparison, SidoTally, BASELINE_JSON, CONTRACT_JSON, HUB_FEED_JSON,
        PARCEL_SOURCE_JSON,
    };
    use chrono::NaiveDate;
    use foundation_shared_kernel::pnu::{
        standard_pnu_from_hub_register_codes_via, SigunguCrosswalkError,
    };
    use lakehouse_infrastructure::{IcebergRegisteredSnapshot, IcebergSnapshotRegistry};
    use serde_json::{json, Map, Value};

    /// A synthetic cadastral parcel set over 시도 97 and 98.
    const PARCEL_SOURCE: &str = r#"{"schema_version":2,"load_granularity":"sigungu",
        "handoff_suffix":".jsonl.gz","served_edition":"209906","editions":{"209906":{
        "handoff_prefix":"h","granularity_counts":{"sido":2,"sigungu":2},"objects":[
        {"region_code":"97","granularity":"sido"},{"region_code":"98","granularity":"sido"},
        {"region_code":"97110","granularity":"sigungu"},{"region_code":"98110","granularity":"sigungu"}]}}}"#;

    /// A register parcel key headed by the raw hub 시군구 `code`, zero-padded like the real one.
    fn key(code: &str) -> String {
        format!("{code:0>5}{}", "00101000010000")
    }

    /// Merged 시도 99 superseding 98.
    const BASELINE: &str = r#"{"sido":[{"new_code":"99","old_codes":["98"]}],
        "sigungu":[{"old_code":"98110","new_code":"99110"}]}"#;
    /// Placeholders 99999 and the malformed `0`; bound 2 rows.
    const HUB_FEED: &str = r#"{"placeholder_sigungu":{"codes":["99999","0"]},
        "absent_sido_row_bound":{"rows":2}}"#;

    const SNAPSHOT_DATE: &str = "2099-01-01";
    const SNAPSHOT_RECORD: &str =
        "bronze/source=codegokr__legal_dong_code/regcode_20990101t000000z.html";
    const BUILT_AT: &str = "2099-01-02T00:00:00Z";

    /// The view a pairing run that reproduced the real baseline would write: the change table's
    /// 시군구 view, old → new like the fixture, whose 시도 and pairs it carries as they are.
    fn view_from_baseline() -> anyhow::Result<Value> {
        let baseline: Value = serde_json::from_str(BASELINE_JSON)?;
        Ok(json!({
            "legal_dong_snapshot_date": SNAPSHOT_DATE,
            "legal_dong_snapshot_record": SNAPSHOT_RECORD,
            "change_table_snapshot_id": "1",
            "sido": baseline["sido"],
            "sigungu": baseline["sigungu"],
        }))
    }

    /// The rows of `silver.sigungu_crosswalk` the pairing lane writes for one build of `view`.
    fn rows_at(view: &Value, built_at: &str) -> Vec<Map<String, Value>> {
        let row = |level: &str, old_code: &Value, new_code: &Value| {
            json!({
                "build_id": format!("build-{built_at}"),
                "level": level,
                "old_code": old_code,
                "new_code": new_code,
                "effective_date": null,
                "source": null,
                "legal_dong_snapshot_date": view["legal_dong_snapshot_date"],
                "legal_dong_snapshot_record": view["legal_dong_snapshot_record"],
                "change_table_snapshot_id": view["change_table_snapshot_id"],
                "built_at_utc": built_at,
            })
            .as_object()
            .cloned()
            .unwrap_or_default()
        };
        let mut rows = Vec::new();
        for sido in view["sido"].as_array().into_iter().flatten() {
            for old in sido["old_codes"].as_array().into_iter().flatten() {
                rows.push(row("sido", old, &sido["new_code"]));
            }
        }
        for pair in view["sigungu"].as_array().into_iter().flatten() {
            rows.push(row("sigungu", &pair["old_code"], &pair["new_code"]));
        }
        rows
    }

    fn rows_of(view: &Value) -> Vec<Map<String, Value>> {
        rows_at(view, BUILT_AT)
    }

    fn newest_snapshot(date: &str) -> (NaiveDate, String) {
        (
            NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap_or_default(),
            SNAPSHOT_RECORD.to_owned(),
        )
    }

    /// The change table's history: `(id, parent, operation)`, `main` at `head`.
    fn history(
        head: Option<i64>,
        snapshots: &[(i64, Option<i64>, &str)],
    ) -> IcebergSnapshotRegistry {
        IcebergSnapshotRegistry {
            table_uuid: uuid::Uuid::nil(),
            head,
            snapshots: snapshots
                .iter()
                .map(|(id, parent, operation)| IcebergRegisteredSnapshot {
                    snapshot_id: *id,
                    parent_snapshot_id: *parent,
                    summary: BTreeMap::from([("operation".to_owned(), (*operation).to_owned())]),
                })
                .collect(),
        }
    }

    /// The crosswalk of `view`'s build, current: the newest full table is the one it was made
    /// from and the change table's head is the snapshot it names.
    fn load(view: &Value) -> anyhow::Result<super::SigunguCrosswalk> {
        crosswalk_from_build(
            &rows_of(view),
            Some(&newest_snapshot(SNAPSHOT_DATE)),
            Some(&history(Some(1), &[(1, None, "append")])),
            CONTRACT_JSON,
            BASELINE_JSON,
        )
    }

    /// `view`'s build under `contract` and the baseline, its currency not asked.
    fn checked(view: &Value, contract: &str) -> anyhow::Result<super::SigunguCrosswalk> {
        crosswalk_of(newest_build(&rows_of(view))?, contract, BASELINE_JSON)
    }

    /// The source contract with `projection.baseline_comparison` replaced.
    fn contract_with(comparison: &Value) -> anyhow::Result<String> {
        let mut contract: Value = serde_json::from_str(CONTRACT_JSON)?;
        contract["projection"]["baseline_comparison"] = comparison.clone();
        Ok(contract.to_string())
    }

    fn refused_with<T: std::fmt::Debug>(result: &anyhow::Result<T>, words: &[&str]) -> bool {
        result.as_ref().is_err_and(|error| {
            let message = format!("{error:#}");
            words.iter().all(|word| message.contains(word))
        })
    }

    #[test]
    fn a_build_that_reproduces_the_baseline_pairs_is_the_crosswalk() -> anyhow::Result<()> {
        let crosswalk = load(&view_from_baseline()?)?;
        let baseline: Value = serde_json::from_str(BASELINE_JSON)?;
        let pairs = baseline["sigungu"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        assert_eq!(pairs.len(), 27);
        assert_eq!(crosswalk.len(), pairs.len());
        for pair in pairs {
            let current = pair["new_code"].as_str().unwrap_or_default();
            assert_eq!(
                crosswalk.superseded_code(current),
                pair["old_code"].as_str(),
                "{current}"
            );
        }
        assert!(crosswalk.governs_sido("12"));
        let provenance = crosswalk.provenance();
        assert_eq!(
            provenance
                .get("legal_dong_snapshot_date")
                .map(String::as_str),
            Some(SNAPSHOT_DATE)
        );
        assert_eq!(
            provenance.get("build_id").map(String::as_str),
            Some(format!("build-{BUILT_AT}").as_str())
        );
        assert_eq!(
            provenance.get("crosswalk_table").map(String::as_str),
            Some("silver.sigungu_crosswalk")
        );
        // ADR-0142 의 거부는 그대로다: 다스리는 시도의 짝 없는 코드, 자리표시자.
        assert_eq!(
            crosswalk.resolve("12999"),
            Err(SigunguCrosswalkError::UnmappedGovernedSigungu(
                "12999".to_owned()
            ))
        );
        for code in ["99999", "99990", "0"] {
            assert_eq!(
                standard_pnu_from_hub_register_codes_via(
                    &crosswalk, code, "00101", "0", "0001", "0000"
                )?,
                None,
                "a placeholder must compose no PNU: {code}"
            );
        }
        // 실물 계약 둘과 함께 시도 집계도 일관되고, 요약에 크로스워크 출처가 실린다.
        let mut tally = SidoTally::from_contracts(&crosswalk, HUB_FEED_JSON, PARCEL_SOURCE_JSON)?;
        tally.observe(&key("12210"));
        let summary = tally.finish()?;
        assert_eq!(summary["crosswalk"]["change_table_snapshot_id"], "1");
        assert!(summary["crosswalk"]["baseline_comparison"].is_string());
        Ok(())
    }

    #[test]
    fn the_newest_build_is_read_and_a_table_without_one_is_refused() -> anyhow::Result<()> {
        let view = view_from_baseline()?;
        // An older build of another view: only the newest is the crosswalk.
        let mut older = view.clone();
        older["sigungu"] = json!([]);
        older["sido"] = json!([{"new_code": "98", "old_codes": ["97"]}]);
        let mut rows = rows_at(&older, "2099-01-01T00:00:00Z");
        rows.extend(rows_of(&view));
        let build = newest_build(&rows)?;
        assert_eq!(build.id, format!("build-{BUILT_AT}"));
        assert_eq!(build.sigungu.len(), 27);
        // 심은 위반: 빌드가 없는 표.
        assert!(refused_with(
            &newest_build(&[]).map(drop),
            &["holds no build"]
        ));
        Ok(())
    }

    #[test]
    fn a_build_whose_rows_disagree_or_name_another_level_is_refused() -> anyhow::Result<()> {
        // 심은 위반: 한 빌드의 줄이 다른 변경 표 스냅숏을 말한다.
        let mut rows = rows_of(&view_from_baseline()?);
        rows[1].insert("change_table_snapshot_id".to_owned(), json!("2"));
        assert!(refused_with(&newest_build(&rows).map(drop), &["disagree"]));
        // 심은 위반: 시도도 시군구도 아닌 수준.
        let mut rows = rows_of(&view_from_baseline()?);
        rows[0].insert("level".to_owned(), json!("dong"));
        assert!(refused_with(&newest_build(&rows).map(drop), &["dong"]));
        Ok(())
    }

    #[test]
    fn a_build_made_from_an_older_full_table_is_refused() -> anyhow::Result<()> {
        let rows = rows_of(&view_from_baseline()?);
        let changes = history(Some(1), &[(1, None, "append")]);
        // 심은 위반: 더 새 전체 표가 적재됐는데 짝짓기는 옛 표로 만든 빌드다.
        let stale = crosswalk_from_build(
            &rows,
            Some(&newest_snapshot("2099-01-02")),
            Some(&changes),
            CONTRACT_JSON,
            BASELINE_JSON,
        );
        assert!(
            refused_with(&stale, &["stale", "2099-01-02"]),
            "got {stale:?}"
        );
        let other_record = (
            newest_snapshot(SNAPSHOT_DATE).0,
            "bronze/source=codegokr__legal_dong_code/regcode-newer.html".to_owned(),
        );
        let stale = crosswalk_from_build(
            &rows,
            Some(&other_record),
            Some(&changes),
            CONTRACT_JSON,
            BASELINE_JSON,
        );
        assert!(
            refused_with(&stale, &["stale", "regcode-newer"]),
            "got {stale:?}"
        );
        let none = crosswalk_from_build(&rows, None, Some(&changes), CONTRACT_JSON, BASELINE_JSON);
        assert!(
            refused_with(&none, &["holds no full table"]),
            "got {none:?}"
        );
        Ok(())
    }

    #[test]
    fn only_compactions_may_follow_the_change_table_snapshot_a_build_names() -> anyhow::Result<()> {
        // The build names snapshot 1 (view_from_baseline).
        let build = newest_build(&rows_of(&view_from_baseline()?))?;
        let current = [
            // The head is the named snapshot.
            history(Some(1), &[(1, None, "append")]),
            // Compactions (W121: the AWS maintenance lane) after it.
            history(
                Some(3),
                &[
                    (1, None, "append"),
                    (2, Some(1), "replace"),
                    (3, Some(2), "replace"),
                ],
            ),
            // The named snapshot expired after 30 days of compactions only: its child names it.
            history(Some(3), &[(2, Some(1), "replace"), (3, Some(2), "replace")]),
        ];
        for changes in &current {
            confirm_change_table(&build, Some(changes))?;
        }
        // 심은 위반: 이름한 스냅숏 뒤에 append(짝짓기가 다시 붙였다), 그 뒤의 압축이 가려도.
        let appended = history(
            Some(3),
            &[
                (1, None, "append"),
                (2, Some(1), "append"),
                (3, Some(2), "replace"),
            ],
        );
        let refused = confirm_change_table(&build, Some(&appended));
        assert!(
            refused_with(&refused, &["moved past", "\"append\""]),
            "got {refused:?}"
        );
        // 심은 위반: 계보가 이름한 스냅숏에 닿지 않는다(그 사이가 만료됐다).
        let gap = history(Some(3), &[(3, Some(2), "replace")]);
        let refused = confirm_change_table(&build, Some(&gap));
        assert!(
            refused_with(&refused, &["no longer reaches"]),
            "got {refused:?}"
        );
        // 심은 위반: 표가 없거나 비었다.
        for changes in [None, Some(history(None, &[]))] {
            let refused = confirm_change_table(&build, changes.as_ref());
            assert!(
                refused_with(&refused, &["holds no snapshot"]),
                "got {refused:?}"
            );
        }
        // A table nothing was written to: the build says "" and the table holds none.
        let mut empty = build;
        empty.change_table_snapshot_id = String::new();
        confirm_change_table(&empty, Some(&history(None, &[])))?;
        confirm_change_table(&empty, None)?;
        let refused = confirm_change_table(&empty, Some(&history(Some(3), &[(3, None, "append")])));
        assert!(
            refused_with(&refused, &["held no snapshot"]),
            "got {refused:?}"
        );
        Ok(())
    }

    /// The four ways a build can disagree with the baseline, each planted on a copy of the view
    /// that reproduces it.
    fn disagreeing_views() -> anyhow::Result<Vec<(&'static str, Value)>> {
        let baseline: Value = serde_json::from_str(BASELINE_JSON)?;
        let new_code = baseline["sigungu"][0]["new_code"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let other_old = baseline["sigungu"][1]["old_code"].clone();
        let old_sido = baseline["sido"][0]["old_codes"][0]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut changed = view_from_baseline()?;
        changed["sigungu"][0]["old_code"] = other_old;
        let mut missing = view_from_baseline()?;
        if let Some(pairs) = missing["sigungu"].as_array_mut() {
            pairs.remove(0);
        }
        let mut extra = view_from_baseline()?;
        if let Some(pairs) = extra["sigungu"].as_array_mut() {
            pairs.push(json!({"old_code": format!("{old_sido}999"),
                              "new_code": format!("{}999", &new_code[..2])}));
        }
        // The baseline's 시도 not governed at all: the build holds only an unrelated merger.
        let mut ungoverned = view_from_baseline()?;
        ungoverned["sido"] = json!([{"new_code": "98", "old_codes": ["97"]}]);
        ungoverned["sigungu"] = json!([{"old_code": "97110", "new_code": "98110"}]);
        Ok(vec![
            ("changed", changed),
            ("missing", missing),
            ("extra", extra),
            ("ungoverned", ungoverned),
        ])
    }

    #[test]
    fn a_build_that_disagrees_with_a_required_baseline_is_refused() -> anyhow::Result<()> {
        let required = contract_with(&json!({"required": true, "retired_by": null}))?;
        for (label, view) in disagreeing_views()? {
            let refused = checked(&view, &required);
            assert!(
                refused.as_ref().is_err_and(|error| {
                    let message = format!("{error:#}");
                    message.contains("sigungu-crosswalk-baseline.json")
                        && (message.contains("disagrees") || message.contains("old codes"))
                }),
                "{label}: got {refused:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_retired_baseline_needs_the_run_that_retired_it() -> anyhow::Result<()> {
        let evidence = json!({"change_table_snapshot_id": "1",
                              "legal_dong_snapshot_record": SNAPSHOT_RECORD,
                              "projection_sha256": "a".repeat(64)});
        // 심은 위반 셋: 증거 없이 끔, 증거를 둔 채 켬, 해시가 아닌 증거.
        for comparison in [
            json!({"required": false, "retired_by": null}),
            json!({"required": true, "retired_by": evidence}),
            json!({"required": false, "retired_by": {"change_table_snapshot_id": "1",
                   "legal_dong_snapshot_record": SNAPSHOT_RECORD, "projection_sha256": "abc"}}),
            json!({"required": false}),
        ] {
            let contract = contract_with(&comparison)?;
            assert!(
                BaselineComparison::from_contract(&contract).is_err(),
                "must refuse: {comparison}"
            );
        }
        // 실물 계약은 어느 쪽이든 받아들여지는 모양이어야 한다(켜짐, 또는 증거를 갖춘 꺼짐).
        BaselineComparison::from_contract(CONTRACT_JSON)?;
        // 증거를 갖춰 끄면 비교는 돌지 않는다: 기준과 다른 짝도 변경표의 몫이다.
        let retired = contract_with(&json!({"required": false, "retired_by": evidence}))?;
        for (label, view) in disagreeing_views()? {
            if label == "ungoverned" {
                continue;
            }
            let crosswalk = checked(&view, &retired);
            assert!(
                crosswalk.as_ref().is_ok_and(|crosswalk| crosswalk
                    .provenance()
                    .get("baseline_comparison")
                    .is_some_and(|value| value == "retired")),
                "{label}: got {crosswalk:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_merger_the_baseline_does_not_know_is_the_derivations_to_govern() -> anyhow::Result<()> {
        let mut view = view_from_baseline()?;
        if let Some(sido) = view["sido"].as_array_mut() {
            sido.push(json!({"new_code": "98", "old_codes": ["97"]}));
        }
        if let Some(pairs) = view["sigungu"].as_array_mut() {
            pairs.push(json!({"old_code": "97110", "new_code": "98110"}));
        }
        let crosswalk = load(&view)?;
        assert!(crosswalk.governs_sido("98"));
        assert_eq!(crosswalk.superseded_code("98110"), Some("97110"));
        Ok(())
    }

    #[test]
    fn the_baseline_fixture_is_itself_a_consistent_crosswalk() -> anyhow::Result<()> {
        let crosswalk = parse_crosswalk(BASELINE_JSON, HUB_FEED_JSON)?;
        assert!(!crosswalk.is_empty());
        assert!(crosswalk.governs_sido("12"));
        SidoTally::from_contracts(&crosswalk, HUB_FEED_JSON, PARCEL_SOURCE_JSON)?.finish()?;
        Ok(())
    }

    #[test]
    fn a_governed_code_missing_from_the_crosswalk_is_refused_by_the_tally_not_by_composition(
    ) -> anyhow::Result<()> {
        // 시도 99 를 통합으로 선언하고 짝은 99110 하나만 둔다. 조립은 원천 코드 그대로(root ADR-0646
        // PR 4a), 대응표의 거부는 시도 집계가 읽는 resolve 에 남아 고칠 파일을 이름으로 댄다.
        let crosswalk = parse_crosswalk(BASELINE, HUB_FEED)?;
        assert_eq!(
            standard_pnu_from_hub_register_codes_via(
                &crosswalk, "99990", "00101", "0", "0001", "0000",
            )?,
            foundation_shared_kernel::pnu::standard_pnu_from_hub_register_codes(
                "99990", "00101", "0", "0001", "0000"
            )
        );
        let refused = crosswalk.resolve("99990");
        assert!(
            refused.as_ref().is_err_and(|error| {
                let message = error.to_string();
                message.contains("99990") && message.contains("silver.legal_dong_code_change")
            }),
            "an unmapped merged code must be refused by name, got {refused:?}"
        );
        Ok(())
    }

    #[test]
    fn a_crosswalk_that_maps_outside_its_declared_sido_is_refused() {
        for raw in [
            // 99 를 다스리는 선언이 없는데 99110 을 매핑
            r#"{"sido":[{"new_code":"97","old_codes":["98"]}],
                "sigungu":[{"old_code":"98110","new_code":"99110"}]}"#,
            // 대상 96110 은 99 가 대체한 시도(98)가 아니다
            r#"{"sido":[{"new_code":"99","old_codes":["98"]}],
                "sigungu":[{"old_code":"96110","new_code":"99110"}]}"#,
        ] {
            assert!(
                parse_crosswalk(raw, HUB_FEED).is_err(),
                "must refuse: {raw}"
            );
        }
        // 짝이 있는 코드를 자리표시자로도 선언
        let hub_feed = HUB_FEED.replace(r#"["99999","0"]"#, r#"["99110"]"#);
        assert!(
            parse_crosswalk(BASELINE, &hub_feed).is_err(),
            "must refuse: {hub_feed}"
        );
    }

    #[test]
    fn a_sido_absent_from_the_cadastre_over_the_bound_is_refused() -> anyhow::Result<()> {
        // 심은 위반: 지적도에도 통합 선언에도 없는 시도 96 이 한계(2행)를 넘는다.
        let mut tally = SidoTally::from_contracts(
            &parse_crosswalk(BASELINE, HUB_FEED)?,
            HUB_FEED,
            PARCEL_SOURCE,
        )?;
        for _ in 0..3 {
            tally.observe(&key("96110"));
        }
        let refused = tally.finish();
        assert!(
            refused.as_ref().is_err_and(|error| {
                let message = error.to_string();
                message.contains("시도 96")
                    && message.contains("3 hub rows")
                    && message.contains("hub-register-feed.contract.json")
            }),
            "got {refused:?}"
        );
        Ok(())
    }

    #[test]
    fn a_small_unknown_sido_passes_and_is_reported() -> anyhow::Result<()> {
        let mut tally = SidoTally::from_contracts(
            &parse_crosswalk(BASELINE, HUB_FEED)?,
            HUB_FEED,
            PARCEL_SOURCE,
        )?;
        for code in [
            "96110", // 지적도에 없는 시도 96, 한계 이하
            "96120", "97110", // 지적도의 시도
            "99110", // 통합 시도: 지적도에 없어도 크로스워크가 다스린다
            "99999", // 자리표시자
            "0",     // 자리표시자 `0` (키에서는 0 채움)
        ] {
            tally.observe(&key(code));
        }
        let summary = tally.finish()?;
        assert_eq!(summary["absent_from_cadastre_rows"]["96"], 2);
        assert!(summary["absent_from_cadastre_rows"].get("99").is_none());
        assert_eq!(summary["rows_by_sido"]["97"], 1);
        assert_eq!(summary["placeholder_rows"]["99999"], 1);
        assert_eq!(summary["placeholder_rows"]["00000"], 1);
        Ok(())
    }

    #[test]
    fn a_crosswalk_onto_a_sido_the_cadastre_dropped_is_refused() -> anyhow::Result<()> {
        // 지적도가 시도 98 을 더 이상 싣지 않으면, 99 → 98 짝은 거짓이 된다.
        // 9월 판에는 98 이 남아 있어도 지도가 싣는 판(served_edition)이 기준이다.
        let parcel_source = r#"{"schema_version":2,"load_granularity":"sigungu",
            "handoff_suffix":".jsonl.gz","served_edition":"209909","editions":{
            "209906":{"handoff_prefix":"a","granularity_counts":{"sido":2,"sigungu":2},"objects":[
              {"region_code":"97","granularity":"sido"},{"region_code":"98","granularity":"sido"},
              {"region_code":"97110","granularity":"sigungu"},{"region_code":"98110","granularity":"sigungu"}]},
            "209909":{"handoff_prefix":"b","granularity_counts":{"sido":1,"sigungu":1},"objects":[
              {"region_code":"97","granularity":"sido"},{"region_code":"97110","granularity":"sigungu"}]}}}"#;
        let error = SidoTally::from_contracts(
            &parse_crosswalk(BASELINE, HUB_FEED)?,
            HUB_FEED,
            parcel_source,
        )
        .err()
        .map(|error| format!("{error:#}"))
        .unwrap_or_default();
        assert!(error.contains("no longer carries"), "{error}");
        assert!(SidoTally::from_contracts(
            &parse_crosswalk(BASELINE, HUB_FEED)?,
            HUB_FEED,
            &parcel_source.replace(
                r#""served_edition":"209909""#,
                r#""served_edition":"209906""#
            ),
        )
        .is_ok());
        assert!(HUB_FEED_JSON.contains("absent_sido_row_bound"));
        assert!(!BASELINE_JSON.contains("placeholder_sigungu"));
        Ok(())
    }
}
