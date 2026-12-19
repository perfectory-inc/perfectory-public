"""The catalog outbox's relay on AWS (root ADR-0636), in this code location.

- one asset, `outbox/catalog`, downstream of every collector here and of every load whose node emits outbox events
  in the pipeline graph (collect_lane.emits_events: the industrial-complex canonical load, W130): a collector's Bronze
  write adds its orphan_candidate.displaced rows to catalog.outbox_event in the same transaction (bronze_repository), so the relay
  starts when a collector's data version changes (definitions.inputs_changed(), ADR-0623 §1-2), never by a schedule,
  and the code server, whose role reads no job's secret (infra/aws dagster.tf), never polls the database;
- its run, under the contract's outbox role and a collect size class, runs the publisher's publish-outbox-once through
  Dagster Pipes (PipesSubprocessClient, as a lane's command) with the database role and no object storage: it writes no
  object, the tile release writes the runtime manifest (§3, addendum 2026-12-16); the lease, the retries and the
  quarantine stay foundation-outbox's;
- one automation sensor at the platform contract's interval (root ADR-0630 §2), whose runs carry that role and size;
- the command reports what its tick delivered, retried and quarantined and what it left pending, into the
  materialization, and the check `outbox_drains` warns when a row was quarantined or pending grew since the run
  before (coordinator 2026-12-03, W123f).

The host's job outbox_publish relayed the host's database, a different one, until its last producer moved: the host's
foundation-api (W130e) and the host's Bronze collectors; bronze_epoch, the host's last job, writes no outbox row
(ADR-0636 §2; removed W136 2026-12-16).
"""

import json
import os

from foundation_dagster import collect_lane

COMMAND = "publish-outbox-once"
KIND = "outbox"
CHECK = "outbox_drains"


def drains(summary, before):
    """Whether a run left the outbox no worse (ADR-0636 §2, coordinator 2026-12-03): (passed, why).

    It fails, as a warning, when the run quarantined a row (its last retry failed), when pending grew past what the
    run before it left (`before`, None for the first run), or when the command reported no count.
    """
    summary = summary if isinstance(summary, dict) else {}
    quarantined, pending = summary.get("quarantined") or 0, summary.get("pending")
    if quarantined:
        return False, f"{quarantined} event(s) quarantined after their last retry"
    if pending is None:
        return False, "the command reported no pending count"
    if before is not None and pending > before:
        return False, f"pending grew from {before} to {pending}"
    return True, f"pending {pending}" + ("" if before is None else f", was {before}")


def reported_summary(metadata):
    """The summary a materialization's metadata carries (foundation_publisher_core::pipes::outcome), or None."""
    entry = (metadata or {}).get("summary")
    value = getattr(entry, "value", None)
    return value if isinstance(value, dict) else None


def pending_before(instance, key):
    """The pending count the asset's last materialization reported, or None."""
    event = instance.get_latest_materialization_event(key)
    materialization = event.asset_materialization if event is not None else None
    summary = reported_summary(materialization.metadata) if materialization is not None else None
    return None if summary is None else summary.get("pending")


def role_arn(platform):
    """The relay runs' role, under the run path Dagster may pass (infra/aws outbox.tf), as a lane's is."""
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{platform['outbox']['role']}")


def run_tags(platform):
    size = platform["collect"]["size_classes"][platform["outbox"]["size"]]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def database_url(platform):
    """The foundation database as its runtime role, read by the run's own role (collect_lane.database_url)."""
    import boto3

    return collect_lane.database_url(boto3.client("secretsmanager", region_name=platform["region"]), platform)


def environment(url):
    """The publisher's environment: the database role and no object storage (ADR-0636 §2-3)."""
    return {
        collect_lane.env_name("RUNTIME_ENV"): "production",
        collect_lane.env_name("EXECUTION_CONTEXT"): "service",
        "DATABASE_URL": url,
    }


def definitions(collectors, condition, platform=None):
    """The relay asset downstream of `collectors` (asset keys), started by `condition`, and its automation sensor."""
    from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AssetKey,
                         AutomationConditionSensorDefinition, Definitions, MaterializeResult,
                         PipesSubprocessClient, asset)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    key = AssetKey(["outbox", "catalog"])

    @asset(key=key, deps=collectors, group_name=KIND, kinds={"postgres"}, automation_condition=condition,
           check_specs=[AssetCheckSpec(CHECK, asset=key, description="No row quarantined and pending not grown "
                                       "since the run before (root ADR-0636 §2); a warning.")],
           description="The catalog outbox delivered (root ADR-0636): publish-outbox-once after a collector wrote.")
    def catalog_outbox(context):
        before = pending_before(context.instance, key)
        program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
        result = PipesSubprocessClient().run(context=context, command=[program, COMMAND],
                                             env=environment(database_url(platform))).get_materialize_result()
        passed, why = drains(reported_summary(result.metadata), before)
        return MaterializeResult(metadata=result.metadata, data_version=result.data_version, check_results=[
            AssetCheckResult(check_name=CHECK, passed=passed, severity=AssetCheckSeverity.WARN,
                             metadata={"why": why})])

    sensor = AutomationConditionSensorDefinition(
        "outbox_automation", target=[key], run_tags=run_tags(platform), default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the outbox relay when a collector's data version changes (ADR-0636) with its run's tags.")
    return Definitions(assets=[catalog_outbox], sensors=[sensor])
