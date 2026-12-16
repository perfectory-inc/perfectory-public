use std::{collections::BTreeMap, fs, path::PathBuf};

use anyhow::{bail, Context, Result};
use chrono::{SecondsFormat, Utc};
use collection_application::{
    plan_vworld_dataset_collection, VWorldDatasetCollectionEndpoint, VWorldDatasetInventoryDataset,
    VWorldDatasetInventorySelector,
};
use foundation_shared_kernel::settings::{self, non_blank};
use serde::{Deserialize, Serialize};

const REPORT_SCHEMA_VERSION: &str = "foundation-platform.vworld_dataset_collection_plan.v1";
const DEFAULT_ENDPOINT_CATALOG_PATH: &str = "docs/catalog/public-source-endpoint-catalog.v1.json";
const DEFAULT_INVENTORY_SUMMARY_PATH: &str = "target/vworld-core-live-inventory-summary.csv";
const DEFAULT_OUTPUT_PATH: &str = "target/audit/vworld-dataset-collection-plan.json";
const DEFAULT_BASE_URI: &str = "https://www.vworld.kr";
const DEFAULT_TERMS_URL: &str = "https://www.vworld.kr/dtmk/dtmk_ntads_s001.do";
const VWORLD_DATASET_GROUP: &str = "vworld_dataset";

pub async fn run() -> Result<()> {
    let config = VWorldDatasetCollectionPlanConfig::from_env()?;
    let catalog_json = fs::read_to_string(&config.endpoint_catalog_path).with_context(|| {
        format!(
            "failed to read endpoint catalog: {}",
            config.endpoint_catalog_path.display()
        )
    })?;
    let inventory_csv = config
        .inventory_summary_path
        .as_ref()
        .map(|path| {
            fs::read_to_string(path).with_context(|| {
                format!(
                    "failed to read VWorld inventory summary: {}",
                    path.display()
                )
            })
        })
        .transpose()?;
    let report = compile_vworld_dataset_collection_plan(
        &catalog_json,
        inventory_csv.as_deref(),
        config.daily_collection.as_deref(),
        &config.base_uri,
        config.terms_url.as_deref(),
    )?;

    if let Some(parent) = config.output_path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create VWorld dataset plan output directory: {}",
                parent.display()
            )
        })?;
    }
    fs::write(&config.output_path, serde_json::to_vec_pretty(&report)?).with_context(|| {
        format!(
            "failed to write VWorld dataset collection plan: {}",
            config.output_path.display()
        )
    })?;
    tracing::info!(
        status = report.status,
        jobs = report.job_count,
        blockers = report.blockers.len(),
        report = %config.output_path.display(),
        "VWorld dataset collection plan written"
    );
    Ok(())
}

/// Compiles the plan from the endpoint catalog.
///
/// `daily_collection` narrows the plan to the endpoints whose `daily_collection` field names it
/// (root ADR-0168): the catalog is the one list of what a daily collection sweeps. Every value an
/// endpoint gives must be declared in the catalog's `daily_collections`, which also carries the
/// collection's landed-bytes notice threshold (root ADR-0172: informational, never a refusal).
///
/// `inventory_csv` is the provider summary whose counts become each job's expected file counts.
/// Without it the jobs carry no expectation (`expected_counts_known: false`): the listing the
/// inventory step scrapes is then the only count, and nothing is compared against a stale file.
fn compile_vworld_dataset_collection_plan(
    catalog_json: &str,
    inventory_csv: Option<&str>,
    daily_collection: Option<&str>,
    base_uri: &str,
    terms_url: Option<&str>,
) -> Result<VWorldDatasetCollectionPlanReport> {
    let catalog =
        serde_json::from_str::<EndpointCatalog>(catalog_json.trim_start_matches('\u{feff}'))
            .context("failed to parse endpoint catalog")?;
    let summary = inventory_csv.map(parse_inventory_summary_csv).transpose()?;
    let inventory_dataset_count = summary.as_ref().map_or(0, Vec::len) as u64;
    let mut blockers = Vec::new();
    let landed_bytes_notice = match daily_collection {
        None => None,
        Some(name) => match catalog.daily_collections.get(name) {
            Some(declared) => Some(declared.landed_bytes_notice),
            None => bail!(
                "daily collection {name:?} is not declared in the endpoint catalog's daily_collections"
            ),
        },
    };
    let mut endpoint_count = 0_u64;
    let mut jobs = Vec::new();

    for endpoint in catalog
        .endpoints
        .into_iter()
        .filter(|endpoint| endpoint.group == VWORLD_DATASET_GROUP)
    {
        if let Some(named) = endpoint.daily_collection.as_deref() {
            if !catalog.daily_collections.contains_key(named) {
                blockers.push(format!(
                    "endpoint {} names daily_collection {named:?}, which daily_collections does not declare",
                    endpoint.endpoint_slug
                ));
                continue;
            }
        }
        if daily_collection.is_some() && endpoint.daily_collection.as_deref() != daily_collection {
            continue;
        }
        endpoint_count += 1;
        let Some(selector) = endpoint.provider_dataset_selector.clone() else {
            blockers.push(format!(
                "endpoint {} provider_dataset_selector is required",
                endpoint.endpoint_slug
            ));
            continue;
        };
        let operation = endpoint.operation.clone();
        let listed_from = selector.listed_from.clone();
        let plan_endpoint = endpoint.into_plan_endpoint(selector, base_uri, terms_url);
        let inventory = match &summary {
            Some(summary) => summary.clone(),
            None => vec![unexpected_counts_dataset(&operation, &plan_endpoint)],
        };
        match plan_vworld_dataset_collection(&[plan_endpoint], &inventory) {
            Ok(plan) => jobs.extend(
                plan.jobs
                    .into_iter()
                    .map(|job| job_report(job, summary.is_some(), listed_from.clone())),
            ),
            Err(error) => blockers.push(error.to_string()),
        }
    }
    if let Some(name) = daily_collection {
        if endpoint_count == 0 {
            blockers.push(format!(
                "no {VWORLD_DATASET_GROUP} endpoint declares daily_collection {name:?}"
            ));
        }
    }

    jobs.sort_by(|left, right| {
        left.source_slug
            .cmp(&right.source_slug)
            .then_with(|| left.svc_cde.cmp(&right.svc_cde))
            .then_with(|| left.ds_id.cmp(&right.ds_id))
    });
    let status = if blockers.is_empty() {
        "ready"
    } else {
        "blocked"
    };

    Ok(VWorldDatasetCollectionPlanReport {
        schema_version: REPORT_SCHEMA_VERSION.to_owned(),
        generated_at_utc: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        status: status.to_owned(),
        endpoint_count,
        daily_collection: daily_collection.map(str::to_owned),
        landed_bytes_notice,
        inventory_dataset_count,
        job_count: jobs.len() as u64,
        listed_gib_total: listed_gib_total(&jobs),
        completion_claim_allowed: false,
        production_cutover_allowed: false,
        national_rollout_allowed: false,
        blockers,
        jobs,
    })
}

#[derive(Debug)]
struct VWorldDatasetCollectionPlanConfig {
    endpoint_catalog_path: PathBuf,
    inventory_summary_path: Option<PathBuf>,
    daily_collection: Option<String>,
    output_path: PathBuf,
    base_uri: String,
    terms_url: Option<String>,
}

const DAILY_COLLECTION_ENV: &str = "FOUNDATION_PLATFORM_VWORLD_DATASET_DAILY_COLLECTION";
const INVENTORY_SUMMARY_PATH_ENV: &str =
    "FOUNDATION_PLATFORM_VWORLD_DATASET_INVENTORY_SUMMARY_PATH";

/// The settings of a V-World dataset collection plan (root ADR-0410 R1).
#[derive(clap::Args, Clone, Debug)]
pub struct VWorldDatasetCollectionPlanSettings {
    #[arg(long = "vworld-dataset-daily-collection", env = DAILY_COLLECTION_ENV, value_parser = non_blank)]
    daily_collection: Option<String>,
    #[arg(long = "vworld-dataset-inventory-summary-path", env = INVENTORY_SUMMARY_PATH_ENV, value_parser = non_blank)]
    inventory_summary_path: Option<String>,
    #[arg(long = "vworld-dataset-endpoint-catalog-path", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_ENDPOINT_CATALOG_PATH", value_parser = non_blank, default_value = DEFAULT_ENDPOINT_CATALOG_PATH)]
    endpoint_catalog_path: String,
    #[arg(long = "vworld-dataset-collection-plan-path", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_COLLECTION_PLAN_PATH, value_parser = non_blank, default_value = DEFAULT_OUTPUT_PATH)]
    output_path: String,
    #[arg(long = "vworld-dataset-base-uri", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_BASE_URI, value_parser = non_blank, default_value = DEFAULT_BASE_URI)]
    base_uri: String,
    #[arg(long = "vworld-dataset-terms-url", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_TERMS_URL", value_parser = non_blank, default_value = DEFAULT_TERMS_URL)]
    terms_url: String,
}

impl VWorldDatasetCollectionPlanConfig {
    fn from_env() -> Result<Self> {
        let given: VWorldDatasetCollectionPlanSettings = settings::load()?;
        Ok(Self {
            endpoint_catalog_path: PathBuf::from(given.endpoint_catalog_path),
            inventory_summary_path: inventory_summary_path(
                given.inventory_summary_path,
                given.daily_collection.as_deref(),
            ),
            daily_collection: given.daily_collection,
            output_path: PathBuf::from(given.output_path),
            base_uri: given.base_uri,
            terms_url: Some(given.terms_url),
        })
    }
}

/// The summary is read when its path is given. A daily collection plans without one unless it is
/// given (its listing is scraped the same day); every other caller keeps the old default file.
fn inventory_summary_path(
    configured: Option<String>,
    daily_collection: Option<&str>,
) -> Option<PathBuf> {
    match (configured, daily_collection) {
        (Some(path), _) => Some(PathBuf::from(path)),
        (None, Some(_)) => None,
        (None, None) => Some(PathBuf::from(DEFAULT_INVENTORY_SUMMARY_PATH)),
    }
}

/// A provider dataset entry that states no expectation: the planner needs one to match, and the
/// job it produces is marked so the inventory step does not report drift against zero.
fn unexpected_counts_dataset(
    operation: &str,
    endpoint: &VWorldDatasetCollectionEndpoint,
) -> VWorldDatasetInventoryDataset {
    VWorldDatasetInventoryDataset {
        module: operation.to_owned(),
        svc_cde: endpoint.selector.svc_cde.clone(),
        ds_id: endpoint.selector.ds_id.clone(),
        file_pages: 0,
        file_count: 0,
        large_file_count: 0,
        listed_gib: "0.00".to_owned(),
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct VWorldDatasetCollectionPlanReport {
    pub schema_version: String,
    pub generated_at_utc: String,
    pub status: String,
    pub endpoint_count: u64,
    /// The daily collection this plan was narrowed to (root ADR-0168), if any.
    pub daily_collection: Option<String>,
    /// Landed bytes above which a run says so once (root ADR-0172); never a limit.
    pub landed_bytes_notice: Option<u64>,
    pub inventory_dataset_count: u64,
    pub job_count: u64,
    pub listed_gib_total: String,
    pub completion_claim_allowed: bool,
    pub production_cutover_allowed: bool,
    pub national_rollout_allowed: bool,
    pub blockers: Vec<String>,
    pub jobs: Vec<VWorldDatasetCollectionJobReport>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct VWorldDatasetCollectionJobReport {
    pub endpoint_slug: String,
    pub source_slug: String,
    pub source_name: String,
    pub dataset_name: String,
    pub base_uri: String,
    pub terms_url: Option<String>,
    pub operation: String,
    pub provider_module: String,
    pub svc_cde: String,
    pub ds_id: String,
    pub file_pages: u64,
    pub file_count: u64,
    pub large_file_count: u64,
    pub listed_gib: String,
    /// Whether `file_count`/`large_file_count` come from a provider summary; when false they are
    /// zero and say nothing.
    pub expected_counts_known: bool,
    /// The first 기준일 the inventory asks the provider for; `None` is the page's own window.
    pub listed_from: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EndpointCatalog {
    #[serde(default)]
    daily_collections: BTreeMap<String, DailyCollection>,
    endpoints: Vec<EndpointCatalogEntry>,
}

/// One daily collection the catalog declares (root ADR-0168, ADR-0172).
#[derive(Debug, Deserialize)]
struct DailyCollection {
    /// Bytes landed in one run above which the run posts one informational line. It never stops a
    /// download: everything Bronze does not hold is fetched (root ADR-0172).
    landed_bytes_notice: u64,
}

#[derive(Debug, Deserialize)]
struct EndpointCatalogEntry {
    endpoint_slug: String,
    group: String,
    display_name_ko: String,
    operation: String,
    source_acquisition_lane: String,
    national_collection_allowed: bool,
    provider_dataset_selector: Option<EndpointCatalogDatasetSelector>,
    #[serde(default)]
    daily_collection: Option<String>,
    bronze: EndpointCatalogBronze,
}

impl EndpointCatalogEntry {
    fn into_plan_endpoint(
        self,
        selector: EndpointCatalogDatasetSelector,
        base_uri: &str,
        terms_url: Option<&str>,
    ) -> VWorldDatasetCollectionEndpoint {
        VWorldDatasetCollectionEndpoint {
            endpoint_slug: self.endpoint_slug,
            source_slug: self.bronze.source_slug,
            source_name: self.display_name_ko,
            dataset_name: self.operation.clone(),
            base_uri: base_uri.to_owned(),
            terms_url: terms_url.map(str::to_owned),
            operation: self.operation,
            source_acquisition_lane: self.source_acquisition_lane,
            national_collection_allowed: self.national_collection_allowed,
            selector: VWorldDatasetInventorySelector {
                svc_cde: selector.svc_cde,
                ds_id: selector.ds_id,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct EndpointCatalogDatasetSelector {
    svc_cde: String,
    ds_id: String,
    /// The first 기준일 the provider listing is asked for (the catalog's `listed_from`).
    #[serde(default)]
    listed_from: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EndpointCatalogBronze {
    source_slug: String,
}

fn job_report(
    job: collection_application::VWorldDatasetCollectionJob,
    expected_counts_known: bool,
    listed_from: Option<String>,
) -> VWorldDatasetCollectionJobReport {
    VWorldDatasetCollectionJobReport {
        endpoint_slug: job.endpoint_slug,
        source_slug: job.source_slug,
        source_name: job.source_name,
        dataset_name: job.dataset_name,
        base_uri: job.base_uri,
        terms_url: job.terms_url,
        operation: job.operation,
        provider_module: job.provider_module,
        svc_cde: job.svc_cde,
        ds_id: job.ds_id,
        file_pages: job.file_pages,
        file_count: job.file_count,
        large_file_count: job.large_file_count,
        listed_gib: job.listed_gib,
        expected_counts_known,
        listed_from,
    }
}

/// The inventory summary the Spark job writes (`vworld_parcel_editions.py --summary-output`), read
/// by the `csv` crate: its header must be the seven columns below in order, and every row their
/// width.
fn parse_inventory_summary_csv(summary: &str) -> Result<Vec<VWorldDatasetInventoryDataset>> {
    const HEADER: [&str; 7] = [
        "module",
        "svc_cde",
        "ds_id",
        "file_pages",
        "file_count",
        "large_file_count",
        "listed_gib",
    ];
    let mut reader = csv::Reader::from_reader(summary.as_bytes());
    let header = reader
        .headers()
        .context("VWorld inventory summary CSV header is required")?;
    if !header.iter().eq(HEADER) {
        anyhow::bail!("VWorld inventory summary CSV header mismatch");
    }
    reader
        .records()
        .map(|record| -> Result<VWorldDatasetInventoryDataset> {
            let record = record.context("VWorld inventory summary CSV row")?;
            let line = record.position().map_or(0, csv::Position::line);
            let count = |field: usize| {
                record[field].parse::<u64>().with_context(|| {
                    format!(
                        "VWorld inventory summary CSV line {line} field {} must be u64",
                        HEADER[field]
                    )
                })
            };
            Ok(VWorldDatasetInventoryDataset {
                module: record[0].to_owned(),
                svc_cde: record[1].to_owned(),
                ds_id: record[2].to_owned(),
                file_pages: count(3)?,
                file_count: count(4)?,
                large_file_count: count(5)?,
                listed_gib: record[6].to_owned(),
            })
        })
        .collect()
}

fn listed_gib_total(jobs: &[VWorldDatasetCollectionJobReport]) -> String {
    let total = jobs
        .iter()
        .filter_map(|job| job.listed_gib.parse::<f64>().ok())
        .sum::<f64>();
    format!("{total:.2}")
}

#[cfg(test)]
mod tests;
