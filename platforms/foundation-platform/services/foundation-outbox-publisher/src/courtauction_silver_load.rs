//! `load-courtauction-go-kr-silver`: the 법원경매정보 Silver load.
//!
//! the AWS lane's `run-court-auction-silver` runs it over the plan directories of its tables; the run's objects
//! are one pass. `run-court-auction-silver` is the AWS lane's one command
//! (`silver_load_lane::run_passes` over the same plans). For each object, oldest first, `DuckDB` inside the publisher builds
//! the rows of every table its document writes (`foundation_publisher_silver::courtauction_silver_stage`),
//! each compared with the table's rows the pass shows it (the head the table's pass opened on and the
//! rows the objects before it added), and adds them to the table's pass: a newest-per-key table's
//! changed keys, a read record's every row. Then, on the two search tables, the pass follows the
//! 법정동 code changes since each one's last follow under a follow
//! record. Last, each table commits once (`silver_load_lane::TablePass`), in the stage's
//! `commit_order`, recording every object of the pass even when it holds no row.
//! These were `courtauction_go_kr.py`'s. The last stdout line is
//! `courtauction-go-kr-duckdb-summary-json {json}`.
//!
//! Before it, one Dagster Pipes `report_asset_check` line per table it appended to and result check
//! (orchestration/deploy/load_checks.py; the op that ran the unit logs them): every object's rows
//! were committed whole (`silver_load_rows`), repeat no key of the table's unique gate
//! (`silver_load_key_unique`), and miss no required column (`silver_load_required_present`).

use std::{
    collections::{btree_map::Entry, BTreeMap},
    path::Path,
    sync::Mutex,
    time::Instant,
};

use anyhow::Context;
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    courtauction_silver_stage::{
        appended, appended_search, commit_order, follow_search, place_search, planned_objects,
        read_object, search_complete, CourtAuctionSource, Keep, PlannedObject, Role, StagedTable,
    },
    data_go_kr_file_data_stage::{follow_record, last_followed, PlaceInputs},
    dataset_folders,
    dataset_object::{LandedObject, ObjectDataset, ROWS},
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead},
    onbid_silver_stage::plan_dirs,
    place_identity_stage::{self, PlacePins, TITLE_TABLE},
    process_memory,
    silver_changes::{result_checks, table_key},
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::gold_versions_support::served_edition;
use crate::parcel_changes::{beyond_the_parcel, PARCEL};
use crate::silver_load_lane::{contract, locked, LanePlan, PlanSource, TableChecks, TablePass};
use foundation_shared_kernel::settings;

const PLAN_ROOT_ENV: &str = "FOUNDATION_PLATFORM_COURT_AUCTION_PLAN_ROOT";
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_COURT_AUCTION_SILVER_OUTPUT_DIR";

/// Each table whose records decide what is owed, with the roles whose objects it records: the plans of
/// the AWS lane's `run-court-auction-silver`. The 사건 문서 share one read record; the item detail is owed to its read
/// record and to the appraisal points.
const PLANS: [(&str, &[Role]); 10] = [
    ("silver.court_auction_code", &[Role::CommonCodes]),
    (
        "silver.court_auction_appraisal_report_fetch_attempt",
        &[Role::AppraisalReports],
    ),
    (
        "silver.court_auction_sale_specification_fetch_attempt",
        &[Role::SaleSpecifications],
    ),
    (
        "silver.court_auction_dividend_property",
        &[Role::DividendNotices],
    ),
    (
        "silver.court_auction_sale_notice_item",
        &[Role::SaleNotices],
    ),
    (
        "silver.court_auction_case_document_fetch_attempt",
        &[
            Role::CaseDetail,
            Role::CaseSurvey,
            Role::CaseAppraisal,
            Role::CaseFilings,
            Role::CaseSurveyReport,
        ],
    ),
    ("silver.court_auction_item_detail", &[Role::ItemDetail]),
    ("silver.court_auction_appraisal_point", &[Role::ItemDetail]),
    ("silver.court_auction_item", &[Role::ItemSearch]),
    (
        "silver.court_auction_sale_result",
        &[Role::SaleResultSearch],
    ),
];

/// The dataset folders of the lane's tables, which take the stage's place once no object differs
/// ([`beside_the_folders`]). The read records have none.
const FOLDERS: [&str; 23] = [
    "silver/court-auction-code",
    "silver/court-auction-dividend-notice",
    "silver/court-auction-dividend-property",
    "silver/court-auction-sale-notice",
    "silver/court-auction-sale-notice-item",
    "silver/court-auction-case",
    "silver/court-auction-related-case",
    "silver/court-auction-case-property",
    "silver/court-auction-case-party",
    "silver/court-auction-survey",
    "silver/court-auction-survey-property",
    "silver/court-auction-survey-tenant",
    "silver/court-auction-appraisal",
    "silver/court-auction-case-filing",
    "silver/court-auction-case-delivery",
    "silver/court-auction-item-photo",
    "silver/court-auction-item-spec",
    "silver/court-auction-item-schedule",
    "silver/court-auction-item-property",
    "silver/court-auction-item-annex",
    "silver/court-auction-appraisal-point",
    "silver/court-auction-item",
    "silver/court-auction-sale-result",
];

/// Seconds since `started`, to a tenth.
fn seconds(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 10.0).round() / 10.0
}

/// The rows `folder` reads from `object` beside `own`, the stage's rows of its table, which are the ones loaded: how many
/// only one of them holds, and of a table put on parcels, how many items stand on the same parcel, lost theirs, moved or
/// found one, by how each was found or why not.
fn beside_folder(
    stage: &DuckDbParquetStage,
    pins: &PlacePins,
    folder: &ObjectDataset,
    own: &str,
    object: LandedObject<'_>,
) -> anyhow::Result<Value> {
    let table = folder.contract();
    let placed = folder.names_a_parcel();
    if placed {
        ObjectDataset::ask(stage, &[(folder, object)])?;
        place_identity_stage::read_served(stage, pins, contract(TITLE_TABLE.as_str())?)?;
    }
    let read = folder.read(stage, &object)?;
    let columns = table
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !(placed && PARCEL.contains(name)))
        .collect::<Vec<_>>()
        .join(", ");
    let only = |of: &str, not_of: &str| -> anyhow::Result<i64> {
        Ok(stage.connection().query_row(
            &format!(
                "SELECT count(*) FROM (SELECT {columns} FROM {of} EXCEPT ALL SELECT {columns} FROM {not_of})"
            ),
            [],
            |row| row.get(0),
        )?)
    };
    let mut found = json!({
        "lines": read.lines, "lines_with_rows": read.lines_with_rows, "rows": read.rows, "whole": read.whole,
        "only_folder": only(ROWS, own)?, "only_stage": only(own, ROWS)?,
    });
    if placed {
        let parcels = stage
            .connection()
            .prepare(&format!(
                "SELECT CASE WHEN s.pnu IS NOT DISTINCT FROM f.pnu THEN 'same' WHEN f.pnu IS NULL THEN 'lost' \
                             WHEN s.pnu IS NULL THEN 'found' ELSE 'moved' END, \
                        coalesce(s.pnu_basis, s.pnu_unresolved_reason, '-'), \
                        coalesce(f.pnu_basis, f.pnu_unresolved_reason, '-'), \
                        s.legal_dong_code IS NOT DISTINCT FROM f.legal_dong_code, count(*) \
                 FROM {own} s JOIN {ROWS} f USING ({}) GROUP BY ALL ORDER BY ALL",
                table_key(table)?.join(", ")
            ))?
            .query_map([], |row| {
                Ok(json!({
                    "parcel": row.get::<_, String>(0)?, "stage": row.get::<_, String>(1)?,
                    "folder": row.get::<_, String>(2)?, "same_dong": row.get::<_, bool>(3)?,
                    "items": row.get::<_, i64>(4)?,
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        found["parcels"] = json!(parcels);
    }
    Ok(found)
}

/// The current cases whose row a 물건상세 gave, and of them those no 사건상세 ever answered for: the folder reads a case
/// from its 사건상세 alone.
// `{name}` is a placeholder of the SQL text, not a format argument.
#[allow(clippy::literal_string_with_formatting_args)]
fn cases_by_document(stage: &DuckDbParquetStage, passes: &Passes) -> anyhow::Result<Value> {
    let head = |table: &str| passes.get(table).and_then(TablePass::head_rows);
    let (Some(cases), Some(reads)) = (
        head("silver.court_auction_case"),
        head("silver.court_auction_case_document_fetch_attempt"),
    ) else {
        return Ok(Value::Null);
    };
    let current = contract("silver.court_auction_case")?
        .current_rows_sql_template()
        .context("a case keeps no versions")?
        .replace(
            "{columns}",
            "court_office_code, case_no, starts_with(source_record_id, 'bronze/source=courtauctiongokr__item_detail/') AS of_item",
        )
        .replace("{source}", cases)
        .replace("{filter}", "TRUE");
    let (rows, of_item, unanswered): (i64, i64, i64) = stage.connection().query_row(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE of_item), count(*) FILTER (WHERE of_item AND a.case_no IS NULL) \
             FROM ({current}) c LEFT JOIN (SELECT DISTINCT court_office_code, case_no FROM {reads} \
                                           WHERE document = 'case_detail' AND read_outcome = 'read') a \
               USING (court_office_code, case_no)"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(json!({"cases": rows, "of_item_detail": of_item, "never_of_case_detail": unanswered}))
}

/// The run's pass of each table it writes, opened by the first unit that writes it.
type Passes = BTreeMap<&'static str, TablePass>;

struct Run {
    source: CourtAuctionSource,
    /// The place-identity inputs' pins, read once a run.
    pins: PlacePins,
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    ingested_at: chrono::DateTime<chrono::Utc>,
}

impl Run {
    /// `table`'s pass, opened by the first unit that writes it. A table is born on its first
    /// commit: the deploy's lakehouse migration leaves an absent table to the
    /// load that makes it, as the Spark job made it. A read record keeps every row, so its pass
    /// compares nothing and reads no head.
    async fn pass<'p>(
        &self,
        passes: &'p mut Passes,
        stage: &Mutex<DuckDbParquetStage>,
        table: &'static str,
        keep: Keep,
    ) -> anyhow::Result<&'p mut TablePass> {
        Ok(match passes.entry(table) {
            Entry::Occupied(open) => open.into_mut(),
            Entry::Vacant(absent) => {
                let table_contract = contract(table)?;
                self.committer
                    .create_table_if_absent(table_contract)
                    .await?;
                absent.insert(
                    TablePass::open(
                        &self.catalog,
                        Some(&self.committer),
                        stage,
                        table_contract,
                        keep != Keep::Every,
                    )
                    .await?,
                )
            }
        })
    }

    /// [`beside_folder`] of each folder that reads the object's source, by its table. A folder that fails is counted, not
    /// loaded, so it stops nothing.
    fn beside_the_folders(
        &self,
        stage: &DuckDbParquetStage,
        object: &PlannedObject,
        staged: &[StagedTable],
    ) -> anyhow::Result<Value> {
        let slug = self.source.source_slug(object.role)?;
        let landed = LandedObject {
            path: &object.path,
            object_key: &object.object_key,
            source_snapshot_id: &object.source_snapshot_id,
            ingested_at: self.ingested_at,
        };
        let mut found = serde_json::Map::new();
        for path in FOLDERS {
            let folder = dataset_folders::object(path)?;
            if folder.source() != slug {
                continue;
            }
            let table = folder.contract().table_name.as_str();
            let own = staged
                .iter()
                .find(|own| own.table == table)
                .with_context(|| format!("{slug} loads no {table}"))?;
            found.insert(
                table.to_owned(),
                beside_folder(stage, &self.pins, folder, &own.staged, landed)
                    .unwrap_or_else(|error| json!({"refused": format!("{error:#}")})),
            );
        }
        Ok(Value::Object(found))
    }

    /// Adds one object's rows to the pass of each table its document writes; the summary line of it.
    async fn load(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        object: &PlannedObject,
        passes: &mut Passes,
        checks: &mut BTreeMap<&'static str, TableChecks>,
    ) -> anyhow::Result<Value> {
        let started = Instant::now();
        let mut line = serde_json::Map::new();
        let (staged, complete) = {
            let stage = &*locked(stage)?;
            let staged = read_object(stage, &self.source, object, self.ingested_at)?;
            let mut complete = false;
            if matches!(object.role, Role::ItemSearch | Role::SaleResultSearch) {
                complete = search_complete(stage, &self.source, object.role)?;
                let table = object.role.tables()[0].0;
                let grades = place_search(
                    stage,
                    object.role,
                    contract(table)?,
                    PlaceInputs {
                        pins: &self.pins,
                        title_contract: contract(TITLE_TABLE.as_str())?,
                    },
                )?;
                line.insert("complete".to_owned(), json!(complete));
                line.insert("resolved_by_grade".to_owned(), json!(grades));
            }
            // After the load's own rows are placed: the folders' go through the same tables of the resolver.
            line.insert(
                "folders".to_owned(),
                self.beside_the_folders(stage, object, &staged)?,
            );
            (staged, complete)
        };
        let mut tables = serde_json::Map::new();
        for table in &staged {
            let table_contract = contract(table.table)?;
            let pass = self.pass(passes, stage, table.table, table.keep).await?;
            let (rows_table, rows, beyond, result) = {
                let stage = &*locked(stage)?;
                let (rows_table, rows) = if table.keep == Keep::Removals {
                    let (out, rows, _) = appended_search(
                        stage,
                        table_contract,
                        pass.current(),
                        table,
                        object,
                        complete,
                        self.ingested_at,
                    )?;
                    (out, rows)
                } else {
                    appended(
                        stage,
                        table_contract,
                        pass.current(),
                        table,
                        pass.rederives(),
                    )?
                };
                let placed = table_contract
                    .columns
                    .iter()
                    .any(|column| column.name == "pnu");
                let beyond = if placed {
                    Some(beyond_the_parcel(stage, table_contract, &rows_table)?)
                } else {
                    None
                };
                let result = result_checks(stage, table_contract, &rows_table)?;
                (rows_table, rows, beyond, result)
            };
            let taken = pass.add(
                stage,
                std::slice::from_ref(&object.object_key),
                Some(&rows_table),
            )?;
            checks
                .entry(table.table)
                .or_default()
                .staged(&object.object_key, result, taken);
            let short = table.table.rsplit('.').next().unwrap_or(table.table);
            tables.insert(
                short.to_owned(),
                json!({"staged": table.rows, "appended_rows": rows, "beyond_the_parcel": beyond, "appended": taken}),
            );
        }
        line.insert("object".to_owned(), json!(object.object_key));
        line.insert("role".to_owned(), json!(object.role.name()));
        line.insert("tables".to_owned(), Value::Object(tables));
        line.insert("seconds".to_owned(), json!(seconds(started)));
        Ok(Value::Object(line))
    }

    /// Places again the rows of a search table that the 법정동 code changes since its last follow can
    /// move, and adds those whose placement moved to the table's pass; the summary line, or `None`
    /// when the table was never loaded or its links are as of the pin. The follow reads the head and
    /// every object of the pass, the rows it read after their commits when each object committed
    /// alone. The pass records the follow even with no row moved, so the next follow starts from
    /// this snapshot.
    async fn follow(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        role: Role,
        passes: &mut Passes,
        checks: &mut BTreeMap<&'static str, TableChecks>,
    ) -> anyhow::Result<Option<Value>> {
        let started = Instant::now();
        let (table, keep) = role.tables()[0];
        let Some(recorded) = self
            .catalog
            .load_ingested_batch_objects(
                foundation_publisher_core::lakehouse_catalog::contract_table(table)?,
            )
            .await?
        else {
            return Ok(None);
        };
        let after = self.pins.code_changes;
        let before = last_followed(recorded.iter().map(String::as_str));
        if before == Some(after) {
            return Ok(None);
        }
        let loaded = checks.get(table).is_some_and(TableChecks::took_any);
        let pass = self.pass(passes, stage, table, keep).await?;
        if pass.head().is_none() && !loaded {
            return Ok(None);
        }
        let table_contract = contract(table)?;
        let record = follow_record(after, self.ingested_at);
        let (followed, result) = {
            let stage = &*locked(stage)?;
            let followed = follow_search(
                stage,
                role,
                table_contract,
                pass.current(),
                PlaceInputs {
                    pins: &self.pins,
                    title_contract: contract(TITLE_TABLE.as_str())?,
                },
                before,
                &record,
                self.ingested_at,
            )?;
            let result = result_checks(stage, table_contract, &followed.out)?;
            (followed, result)
        };
        let taken = pass.add(stage, std::slice::from_ref(&record), Some(&followed.out))?;
        checks
            .entry(table)
            .or_default()
            .staged(&record, result, taken);
        Ok(Some(json!({
            "table": table,
            "from_snapshot": before,
            "to_snapshot": after,
            "prefixes": followed.prefixes,
            "checked": followed.checked,
            "appended": followed.appended,
            "seconds": seconds(started),
        })))
    }

    /// Each table's one commit of the pass, in the stage's `commit_order`: a role's read record,
    /// whose records decide the next plan, after the tables it records the object for.
    async fn commit(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        passes: Passes,
        checks: &mut BTreeMap<&'static str, TableChecks>,
    ) -> anyhow::Result<bool> {
        let order = commit_order();
        let mut ordered = passes
            .into_iter()
            .map(|(table, pass)| {
                let at = order
                    .iter()
                    .position(|named| *named == table)
                    .with_context(|| format!("the commit order names no place for {table}"))?;
                Ok((at, table, pass))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        ordered.sort_unstable_by_key(|(at, _, _)| *at);
        let mut changed = false;
        for (_, table, pass) in ordered {
            let committed = pass.commit(&self.committer, stage).await?;
            checks.entry(table).or_default().committed(committed.rows);
            changed |= committed.appended;
        }
        Ok(changed)
    }
}

/// Loads the plans under `PLAN_ROOT` (the host's run) and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    load(Path::new(&settings::required(PLAN_ROOT_ENV)?))
        .await
        .map(|_| ())
}

/// The lane's command (`silver_load_lane::run_passes`): the host script's plans, load, late check, outcome line.
///
/// It loads when nothing is owed too: the search tables follow the 법정동 code changes, which start the lane as
/// its new Bronze does.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let lane = LanePlan {
        name: "court-auction-silver",
        sources: plan_sources(&CourtAuctionSource::compiled()?)?,
        work: Path::new(&settings::required(LANE_OUTPUT_ENV)?).join("plans"),
        always_load: true,
    };
    crate::silver_load_lane::run_passes(&lane, |plan_root, _| async move {
        load(&plan_root).await.map(Into::into)
    })
    .await
}

/// `datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json`, as compiled in.
const CONTRACT_JSON: &str =
    include_str!("../../../datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json");

/// `PLANS` with the contract's sources and `silver_load` window and bound.
fn plan_sources(source: &CourtAuctionSource) -> anyhow::Result<Vec<PlanSource>> {
    let (window_days, max_objects) = crate::silver_load_lane::silver_load_settings(
        CONTRACT_JSON,
        "courtauction-go-kr.contract.json",
    )?;
    PLANS
        .iter()
        .map(|(table, roles)| {
            Ok(PlanSource {
                table: (*table).to_owned(),
                slugs: roles
                    .iter()
                    .map(|role| source.source_slug(*role))
                    .collect::<anyhow::Result<_>>()?,
                window_days,
                max_objects,
            })
        })
        .collect()
}

/// Loads every object the plans under `plan_root` fetched, commits each table once, and prints the summary
/// line; whether a table changed.
async fn load(plan_root: &Path) -> anyhow::Result<bool> {
    let started = Instant::now();
    let source = CourtAuctionSource::compiled()?;
    let objects = planned_objects(&plan_dirs(plan_root)?, &source)?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_root,
        &LakehouseRead::from_env()?,
    )?);
    // The stage holds a share of what the task holds (`duckdb_parquet_stage::open_engine`): a
    // larger class is a larger task, and the read's refusal is measured against this limit.
    let memory_limit = locked(&stage)?.memory_limit_bytes()?;
    locked(&stage)?
        .connection()
        .execute_batch(&CourtAuctionSource::values_sql())
        .context("DuckDB refused the court auction value readers")?;
    // One instant for the run, as the Spark job took one.
    let ingested_at = chrono::Utc::now();
    // A 물건 is placed by the one resolver, on a search load and on a follow;
    // its inputs are pinned once a run.
    let pins = PlacePins::pin(&catalog, served_edition(&catalog).await?).await?;
    place_identity_stage::load_reference(&*locked(&stage)?, &pins)?;
    let run = Run {
        source,
        pins,
        committer,
        catalog,
        ingested_at,
    };
    let mut passes = Passes::new();
    let mut loaded = Vec::with_capacity(objects.len());
    let mut checks = BTreeMap::new();
    for object in &objects {
        loaded.push(run.load(&stage, object, &mut passes, &mut checks).await?);
    }
    let mut follows = Vec::new();
    for role in [Role::ItemSearch, Role::SaleResultSearch] {
        follows.extend(run.follow(&stage, role, &mut passes, &mut checks).await?);
    }
    let cases = cases_by_document(&*locked(&stage)?, &passes)?;
    let changed = run.commit(&stage, passes, &mut checks).await?;
    drop(stage);
    for (table, table_checks) in &checks {
        for line in table_checks.pipes_lines(table) {
            println!("{line}");
        }
    }
    let summary = json!({
        "job": "load-courtauction-go-kr-silver",
        "engine": "duckdb",
        "status": "loaded",
        "objects": loaded,
        "follows": follows,
        "cases": cases,
        "seconds": seconds(started),
        // The unit's limit is set from this: the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
        // The stage's DuckDB limit this run (none: the engine contract's half, no cgroup to read).
        "duckdb_memory_limit_bytes": memory_limit,
    });
    println!("courtauction-go-kr-duckdb-summary-json {summary}");
    Ok(changed)
}

#[cfg(test)]
mod tests;
