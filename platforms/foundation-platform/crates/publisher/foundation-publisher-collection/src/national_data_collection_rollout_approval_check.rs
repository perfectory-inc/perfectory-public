use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context};
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use foundation_publisher_core::public_data_control_support::RepoRoot;
use foundation_shared_kernel::settings::{self, non_blank, switch};
use serde::Serialize;
use serde_json::Value as JsonValue;

use crate::public_data_control_support::{
    git_head, read_json, repo_relative_path, resolve_repo_path, utc_now, write_json_file,
};

pub const SCHEMA_VERSION: &str = "foundation-platform.national_data_collection_rollout_approval.v1";
const DEFAULT_APPROVAL_PATH: &str = "target/audit/national-data-collection-rollout-approval.json";
// The checker's report MUST NOT default to the approval artifact path: writing the report there
// would overwrite (fabricate/destroy) the operator's recorded approval. Keep them distinct.
const DEFAULT_CHECK_OUTPUT_PATH: &str =
    "target/audit/national-data-collection-rollout-approval-check.json";
const PRIOR_EVIDENCE: &[PriorEvidenceSpec] = &[
    PriorEvidenceSpec {
        id: "tiny-live-readonly-proof",
        path: "target/audit/data-collection-proof-evidence.json",
        schema_version: "foundation-platform.data_collection_proof_evidence.v1",
    },
    PriorEvidenceSpec {
        id: "bounded-live-ingestion",
        path: "target/audit/bounded-live-ingestion-evidence.json",
        schema_version: "foundation-platform.bounded_live_ingestion_evidence.v1",
    },
    PriorEvidenceSpec {
        id: "bronze-raw-preservation",
        path: "target/audit/bronze-public-data-ingestion-evidence.json",
        schema_version: "foundation-platform.bronze_public_data_ingestion_evidence.v1",
    },
    PriorEvidenceSpec {
        id: "silver-gold-quality",
        path: "target/audit/silver-gold-data-collection-quality-evidence.json",
        schema_version: "foundation-platform.silver_gold_data_collection_quality_evidence.v1",
    },
];

pub fn run() -> anyhow::Result<()> {
    let config = CheckConfig::from_env()?;
    let approval_exists = config.approval_path.is_file();
    let existing_prior_count = PRIOR_EVIDENCE
        .iter()
        .map(|spec| resolve_repo_path(&config.root, &PathBuf::from(spec.path), spec.id))
        .collect::<anyhow::Result<Vec<_>>>()?
        .into_iter()
        .filter(|path| path.is_file())
        .count();

    if !approval_exists && existing_prior_count == 0 {
        let report = ApprovalReport::skipped(&config.root);
        write_json_file(&config.output_path, &report)?;
        println!(
            "national-data-collection-rollout-approval-ok status=skipped report={}",
            repo_relative_path(&config.root, &config.output_path)
        );
        return Ok(());
    }

    let mut blockers = Vec::new();
    let prior_reports = validate_prior_evidence(&config.root, &mut blockers)?;
    let approval = if approval_exists {
        Some(read_json(
            &config.approval_path,
            "national data collection rollout approval",
        )?)
    } else {
        blockers.push("national rollout approval artifact missing".to_owned());
        None
    };
    if let Some(approval) = &approval {
        validate_approval(approval, &mut blockers);
    }

    let national_allowed = blockers.is_empty();
    let report = ApprovalReport::from_parts(
        &config.root,
        approval.as_ref(),
        prior_reports,
        blockers,
        national_allowed,
    );
    write_json_file(&config.output_path, &report)?;

    if report.status != "ready" {
        println!(
            "national-data-collection-rollout-approval-blocked status={} blockers={} report={}",
            report.status,
            report.blockers.len(),
            repo_relative_path(&config.root, &config.output_path)
        );
        for blocker in &report.blockers {
            println!("blocker={blocker}");
        }
        if config.fail_on_blocked {
            bail!("national data collection rollout approval blocked");
        }
        return Ok(());
    }

    println!(
        "national-data-collection-rollout-approval-ok status=ready approved_scope=national prior_evidence={} report={}",
        report.prior_evidence.len(),
        repo_relative_path(&config.root, &config.output_path)
    );
    Ok(())
}

pub fn write() -> anyhow::Result<()> {
    let config = WriteConfig::from_env()?;
    if !config.confirm {
        bail!(
            "ConfirmNationalRolloutApproval is required before writing national rollout approval"
        );
    }
    if config.approved_by.trim().is_empty() {
        bail!("ApprovedBy is required");
    }
    if config.operator_instruction.trim().is_empty() {
        bail!("OperatorInstruction is required");
    }
    if !config.quota_plan_reviewed {
        bail!("QuotaPlanReviewed is required");
    }
    if !config.rollback_plan_reviewed {
        bail!("RollbackPlanReviewed is required");
    }
    if config.output_path.is_file() {
        bail!(
            "national rollout approval artifact already exists: {}",
            repo_relative_path(&config.root, &config.output_path)
        );
    }

    let now = utc_now();
    let report = serde_json::json!({
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": now.clone(),
        "git_head": git_head(&config.root),
        "approved": true,
        "approved_at_utc": now,
        "approved_by": config.approved_by,
        "approved_scope": "national",
        "operator_instruction": config.operator_instruction,
        "quota_plan_reviewed": config.quota_plan_reviewed,
        "rollback_plan_reviewed": config.rollback_plan_reviewed,
        "completion_claim_allowed": false,
        "national_rollout_allowed": true,
        "national_rollout_allowed_reason": "all_local_pre_national_gates_ready_and_operator_approval_recorded",
        "evidence_limitations": [
            "approval_only",
            "does_not_execute_national_collection",
            "does_not_approve_production_cutover",
            "does_not_prove_aws_runtime",
        ],
        "next_gates": [
            "national-data-collection-run-evidence",
            "production-cutover-artifacts",
        ],
    });
    write_json_file(&config.output_path, &report)?;
    println!(
        "national-data-collection-rollout-approval-written path={}",
        repo_relative_path(&config.root, &config.output_path)
    );
    Ok(())
}

struct CheckConfig {
    root: PathBuf,
    approval_path: PathBuf,
    output_path: PathBuf,
    fail_on_blocked: bool,
}

struct WriteConfig {
    root: PathBuf,
    output_path: PathBuf,
    approved_by: String,
    operator_instruction: String,
    quota_plan_reviewed: bool,
    rollback_plan_reviewed: bool,
    confirm: bool,
}

/// The settings of a national rollout approval write (root ADR-0410 R1).
#[derive(clap::Args, Clone, Debug)]
pub struct WriteSettings {
    #[command(flatten)]
    root: RepoRoot,
    #[arg(long = "national-data-collection-rollout-approval-write-output-path", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_WRITE_OUTPUT_PATH", value_parser = non_blank, default_value = DEFAULT_APPROVAL_PATH)]
    output_path: String,
    #[arg(long = "national-data-collection-rollout-approval-approved-by", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_APPROVED_BY", value_parser = non_blank)]
    approved_by: Option<String>,
    #[arg(long = "national-data-collection-rollout-approval-operator-instruction", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_OPERATOR_INSTRUCTION", value_parser = non_blank)]
    operator_instruction: Option<String>,
    #[arg(long = "national-data-collection-rollout-approval-quota-plan-reviewed", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_QUOTA_PLAN_REVIEWED", value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    quota_plan_reviewed: bool,
    #[arg(long = "national-data-collection-rollout-approval-rollback-plan-reviewed", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_ROLLBACK_PLAN_REVIEWED", value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    rollback_plan_reviewed: bool,
    #[arg(long = "national-data-collection-rollout-approval-confirm", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_CONFIRM", value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    confirm: bool,
}

/// The settings of a national rollout approval check (root ADR-0410 R1).
#[derive(clap::Args, Clone, Debug)]
pub struct CheckSettings {
    #[command(flatten)]
    root: RepoRoot,
    #[arg(long = "national-data-collection-rollout-approval-path", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_PATH", value_parser = non_blank, default_value = DEFAULT_APPROVAL_PATH)]
    approval_path: String,
    #[arg(long = "national-data-collection-rollout-approval-output-path", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_OUTPUT_PATH", value_parser = non_blank, default_value = DEFAULT_CHECK_OUTPUT_PATH)]
    output_path: String,
    #[arg(long = "national-data-collection-rollout-approval-fail-on-blocked", env = "FOUNDATION_PLATFORM_NATIONAL_DATA_COLLECTION_ROLLOUT_APPROVAL_FAIL_ON_BLOCKED", value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    fail_on_blocked: bool,
}

fn canonical_root(given: &RepoRoot) -> anyhow::Result<PathBuf> {
    let root = given.path();
    fs::canonicalize(&root)
        .with_context(|| format!("failed to resolve repo root {}", root.display()))
}

impl WriteConfig {
    fn from_env() -> anyhow::Result<Self> {
        let given: WriteSettings = settings::load()?;
        let root = canonical_root(&given.root)?;
        Ok(Self {
            output_path: resolve_repo_path(&root, Path::new(&given.output_path), "OutputPath")?,
            approved_by: given.approved_by.unwrap_or_default(),
            operator_instruction: given.operator_instruction.unwrap_or_default(),
            quota_plan_reviewed: given.quota_plan_reviewed,
            rollback_plan_reviewed: given.rollback_plan_reviewed,
            confirm: given.confirm,
            root,
        })
    }
}

impl CheckConfig {
    fn from_env() -> anyhow::Result<Self> {
        let given: CheckSettings = settings::load()?;
        let root = canonical_root(&given.root)?;
        let config = Self {
            approval_path: resolve_repo_path(
                &root,
                Path::new(&given.approval_path),
                "ApprovalPath",
            )?,
            output_path: resolve_repo_path(&root, Path::new(&given.output_path), "OutputPath")?,
            fail_on_blocked: given.fail_on_blocked,
            root,
        };
        // Guard against an env override that re-collides the two: the checker reads the
        // approval artifact and must never write its report over it.
        if config.approval_path == config.output_path {
            bail!(
                "rollout approval check output path must differ from the approval artifact path \
                 ({}); writing the report there would overwrite the operator approval",
                repo_relative_path(&config.root, &config.approval_path)
            );
        }
        Ok(config)
    }
}

fn validate_prior_evidence(
    root: &Path,
    blockers: &mut Vec<String>,
) -> anyhow::Result<Vec<PriorEvidenceReport>> {
    let mut reports = Vec::new();
    for spec in PRIOR_EVIDENCE {
        let path = resolve_repo_path(root, &PathBuf::from(spec.path), spec.id)?;
        if !path.is_file() {
            blockers.push(format!("prior evidence missing: {}", spec.path));
            reports.push(PriorEvidenceReport {
                id: spec.id.to_owned(),
                path: repo_relative_path(root, &path),
                status: "missing".to_owned(),
                national_rollout_allowed: None,
            });
            continue;
        }

        let json = read_json(&path, "prior national rollout evidence")?;
        add_if(
            blockers,
            string_property(&json, "schema_version") != spec.schema_version,
            &format!("prior evidence schema mismatch: {}", spec.id),
        );
        add_if(
            blockers,
            string_property(&json, "status") != "ready",
            &format!("prior evidence status must be ready: {}", spec.id),
        );
        add_if(
            blockers,
            bool_property(&json, "completion_claim_allowed", false),
            &format!(
                "prior evidence must not allow completion claims: {}",
                spec.id
            ),
        );
        add_if(
            blockers,
            bool_property(&json, "national_rollout_allowed", false),
            &format!(
                "prior evidence must not already allow national rollout: {}",
                spec.id
            ),
        );
        reports.push(PriorEvidenceReport {
            id: spec.id.to_owned(),
            path: repo_relative_path(root, &path),
            status: string_property(&json, "status"),
            national_rollout_allowed: Some(bool_property(&json, "national_rollout_allowed", false)),
        });
    }
    Ok(reports)
}

fn validate_approval(approval: &JsonValue, blockers: &mut Vec<String>) {
    add_if(
        blockers,
        string_property(approval, "schema_version") != SCHEMA_VERSION,
        "approval schema mismatch",
    );
    add_if(
        blockers,
        !bool_property(approval, "approved", false),
        "approved must be true",
    );
    add_if(
        blockers,
        string_property(approval, "approved_scope") != "national",
        "approved_scope must be national",
    );
    add_if(
        blockers,
        !bool_property(approval, "quota_plan_reviewed", false),
        "quota_plan_reviewed must be true",
    );
    add_if(
        blockers,
        !bool_property(approval, "rollback_plan_reviewed", false),
        "rollback_plan_reviewed must be true",
    );
    add_if(
        blockers,
        string_property(approval, "approved_by").trim().is_empty(),
        "approved_by must be nonblank",
    );
    add_if(
        blockers,
        string_property(approval, "operator_instruction")
            .trim()
            .is_empty(),
        "operator_instruction must be nonblank",
    );
    add_if(
        blockers,
        !utc_timestamp_not_future(&string_property(approval, "approved_at_utc")),
        "approved_at_utc must be a non-future UTC timestamp",
    );
}

/// Verifies the raw operator approval artifact for the shapefile-lane parcel publication.
///
/// The check-report boundary above binds the approval to the API collection lane's six
/// prelaunch proofs. The shapefile lane's equivalents are enforced downstream by its own
/// machinery — contract completeness, the current-snapshot gate, the sealed quality report's
/// zero-defect requirement, and the CAS manifest gate — so its evidence writer validates the
/// operator artifact directly (root ADR-0082, superseding that one indirection of ADR-0030 §1
/// for this lane). This module still owns the contract: the field rules here are the writer's.
pub fn validate_parcel_publication_national_approval_artifact(
    approval: &JsonValue,
) -> anyhow::Result<()> {
    let mut blockers = Vec::new();
    validate_approval(approval, &mut blockers);
    if !bool_property(approval, "national_rollout_allowed", false) {
        blockers.push("national_rollout_allowed must be true".to_owned());
    }
    if let Some(first) = blockers.first() {
        bail!(
            "national rollout approval artifact is not usable: {first} ({} blocker(s) total)",
            blockers.len()
        );
    }
    Ok(())
}

fn utc_timestamp_not_future(value: &str) -> bool {
    let Ok(parsed) = DateTime::parse_from_rfc3339(value.trim()) else {
        return false;
    };
    parsed.offset().local_minus_utc() == 0
        && parsed.with_timezone(&Utc) <= Utc::now() + Duration::minutes(1)
}

fn normalize_utc_timestamp(value: &str) -> String {
    DateTime::parse_from_rfc3339(value.trim())
        .ok()
        .map(|parsed| {
            parsed
                .with_timezone(&Utc)
                .to_rfc3339_opts(SecondsFormat::Nanos, true)
        })
        .unwrap_or_else(|| value.to_owned())
}

fn add_if(blockers: &mut Vec<String>, condition: bool, message: &str) {
    if condition {
        blockers.push(message.to_owned());
    }
}

fn string_property(value: &JsonValue, name: &str) -> String {
    value
        .get(name)
        .map(|property| match property {
            JsonValue::String(text) => text.clone(),
            JsonValue::Null => String::new(),
            JsonValue::Bool(flag) => flag.to_string(),
            JsonValue::Number(number) => number.to_string(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

fn bool_property(value: &JsonValue, name: &str, default: bool) -> bool {
    value
        .get(name)
        .and_then(|property| match property {
            JsonValue::Bool(flag) => Some(*flag),
            JsonValue::String(text) => text.trim().parse::<bool>().ok(),
            _ => None,
        })
        .unwrap_or(default)
}

struct PriorEvidenceSpec {
    id: &'static str,
    path: &'static str,
    schema_version: &'static str,
}

#[derive(Serialize)]
struct ApprovalReport {
    schema_version: &'static str,
    generated_at_utc: String,
    git_head: String,
    status: &'static str,
    approved: bool,
    approved_at_utc: String,
    approved_by: String,
    approved_scope: String,
    operator_instruction: String,
    quota_plan_reviewed: bool,
    rollback_plan_reviewed: bool,
    completion_claim_allowed: bool,
    national_rollout_allowed: bool,
    national_rollout_blocked_reason: String,
    prior_evidence: Vec<PriorEvidenceReport>,
    blockers: Vec<String>,
    evidence_limitations: Vec<String>,
    next_gates: Vec<String>,
}

impl ApprovalReport {
    fn skipped(root: &Path) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            generated_at_utc: utc_now(),
            git_head: git_head(root),
            status: "skipped",
            approved: false,
            approved_at_utc: String::new(),
            approved_by: String::new(),
            approved_scope: String::new(),
            operator_instruction: String::new(),
            quota_plan_reviewed: false,
            rollback_plan_reviewed: false,
            completion_claim_allowed: false,
            national_rollout_allowed: false,
            national_rollout_blocked_reason: "prior_evidence_and_approval_not_produced".to_owned(),
            prior_evidence: Vec::new(),
            blockers: vec![
                "prior evidence and national rollout approval have not been produced".to_owned(),
            ],
            evidence_limitations: Vec::new(),
            next_gates: vec!["explicit-national-rollout-approval".to_owned()],
        }
    }

    fn from_parts(
        root: &Path,
        approval: Option<&JsonValue>,
        prior_evidence: Vec<PriorEvidenceReport>,
        blockers: Vec<String>,
        national_allowed: bool,
    ) -> Self {
        let approved_at_utc = approval
            .map(|approval| normalize_utc_timestamp(&string_property(approval, "approved_at_utc")))
            .unwrap_or_default();
        let status = if national_allowed { "ready" } else { "blocked" };
        Self {
            schema_version: SCHEMA_VERSION,
            generated_at_utc: utc_now(),
            git_head: git_head(root),
            status,
            approved: national_allowed,
            approved_at_utc,
            approved_by: approval
                .map(|approval| string_property(approval, "approved_by"))
                .unwrap_or_default(),
            approved_scope: approval
                .map(|approval| string_property(approval, "approved_scope"))
                .unwrap_or_default(),
            operator_instruction: approval
                .map(|approval| string_property(approval, "operator_instruction"))
                .unwrap_or_default(),
            quota_plan_reviewed: approval
                .map(|approval| bool_property(approval, "quota_plan_reviewed", false))
                .unwrap_or_default(),
            rollback_plan_reviewed: approval
                .map(|approval| bool_property(approval, "rollback_plan_reviewed", false))
                .unwrap_or_default(),
            completion_claim_allowed: false,
            national_rollout_allowed: national_allowed,
            national_rollout_blocked_reason: if national_allowed {
                String::new()
            } else {
                "approval_or_prior_evidence_blocked".to_owned()
            },
            prior_evidence,
            blockers,
            evidence_limitations: vec![
                "approval_only".to_owned(),
                "does_not_execute_national_collection".to_owned(),
                "does_not_approve_production_cutover".to_owned(),
                "does_not_prove_aws_runtime".to_owned(),
            ],
            next_gates: if national_allowed {
                vec!["national-data-collection-run-evidence".to_owned()]
            } else {
                vec!["explicit-national-rollout-approval".to_owned()]
            },
        }
    }
}

#[derive(Serialize)]
struct PriorEvidenceReport {
    id: String,
    path: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    national_rollout_allowed: Option<bool>,
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;

    use super::validate_parcel_publication_national_approval_artifact;

    fn ready_approval() -> serde_json::Value {
        json!({
            "schema_version": super::SCHEMA_VERSION,
            "approved": true,
            "approved_scope": "national",
            "national_rollout_allowed": true,
            "quota_plan_reviewed": true,
            "rollback_plan_reviewed": true,
            "approved_by": "operator",
            "operator_instruction": "publish the national parcels",
            "approved_at_utc": Utc::now().to_rfc3339()
        })
    }

    #[test]
    fn parcel_publication_accepts_only_a_complete_national_approval_artifact() -> anyhow::Result<()>
    {
        validate_parcel_publication_national_approval_artifact(&ready_approval())?;

        for (pointer, value, expected) in [
            ("/approved", json!(false), "approved must be true"),
            (
                "/approved_scope",
                json!("regional"),
                "approved_scope must be national",
            ),
            (
                "/national_rollout_allowed",
                json!(false),
                "national_rollout_allowed must be true",
            ),
            (
                "/quota_plan_reviewed",
                json!(false),
                "quota_plan_reviewed must be true",
            ),
            (
                "/rollback_plan_reviewed",
                json!(false),
                "rollback_plan_reviewed must be true",
            ),
            ("/approved_by", json!("  "), "approved_by must be nonblank"),
            (
                "/operator_instruction",
                json!(""),
                "operator_instruction must be nonblank",
            ),
            (
                "/approved_at_utc",
                json!("2099-01-01T00:00:00Z"),
                "approved_at_utc",
            ),
        ] {
            let mut approval = ready_approval();
            *approval.pointer_mut(pointer).expect("fixture pointer") = value;
            let error = validate_parcel_publication_national_approval_artifact(&approval)
                .expect_err("ineligible national approval artifact must fail");
            assert!(error.to_string().contains(expected), "{pointer}: {error:#}");
        }
        Ok(())
    }
}
