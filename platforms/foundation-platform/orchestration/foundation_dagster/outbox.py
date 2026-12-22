"""The catalog outbox's relay on AWS, in this code location.

- one asset, `outbox/catalog`, downstream of every collector here and of every load whose node emits outbox events
  in the pipeline graph (collect_lane.emits_events: the industrial-complex canonical load, W130): a collector's Bronze
  write adds its orphan_candidate.displaced rows to catalog.outbox_event in the same transaction (bronze_repository), so the relay
  starts when a collector's data version changes (definitions.inputs_changed()), never by a schedule,
  and the code server, whose role reads no job's secret (infra/aws dagster.tf), never polls the database; the listing
  service's outbox is not this asset's: foundation-api relays it as a background task (listing_relay.rs) within seconds;
- its run, under the contract's outbox role and a collect size class, runs the publisher's publish-outbox-once through
  Dagster Pipes (PipesSubprocessClient, as a lane's command) with the database role and no object storage: it writes no
  object, the tile release writes the runtime manifest (§3, addendum 2026-12-16); the lease, the retries and the
  quarantine stay foundation-outbox's;
- one automation sensor at the platform contract's interval, whose runs carry that role and size;
- the command reports what its tick delivered, retried and quarantined and what it left pending, into the
  materialization, and the check `outbox_drains` warns when a row was quarantined or pending grew since the run
  before (coordinator 2026-12-03, W123f);
- the same command reads the Bronze ledger, which every collector writes, so this one run after each collector judges
  every source: `sources_delivered` warns, naming them, when a source the endpoint catalog says is collected never
  delivered or has delivered nothing new for longer than its published release allows. A collector whose provider keeps
  answering "no file" or the same old file ends well every day (2026-12-22: five juso areas never came, four data.go.kr
  files stood still), so neither its run nor its freshness says it. Its age is counted in days on which some
  source delivered, so a paused platform ages nothing.

The host's job outbox_publish relayed the host's database, a different one, until its last producer moved: the host's
foundation-api (W130e) and the host's Bronze collectors; bronze_epoch, the host's last job, writes no outbox row
(removed W136 2026-12-16).
"""

import json
import os

from foundation_dagster import collect_lane

COMMAND = "publish-outbox-once"
KIND = "outbox"
CHECK = "outbox_drains"
DELIVERED = "sources_delivered"
ENDPOINTS = collect_lane.PLATFORM_ROOT / "contracts" / "public-source-endpoint-catalog.v1.json"
# How many collecting days a source may deliver nothing new, by its catalog release (expected_cadence): the release's
# own length and a provider's late publication; an irregular one is only asked whether it ever delivered.
SILENT_DAYS = {"continuous": 10, "daily": 10, "monthly": 45, "bimonthly": 75, "quarterly": 120, "yearly": 400,
               "irregular": None}


def drains(summary, before):
    """Whether a run left the outbox no worse: (passed, why).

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


def silent_sources(days_since, endpoints=None):
    """The collected sources that never delivered or are past their release's bound, sorted. `days_since`: the
    command's {source slug: collecting days since its newest Bronze object}."""
    endpoints = endpoints or json.loads(ENDPOINTS.read_text(encoding="utf-8"))["endpoints"]
    silent = set()
    for endpoint in endpoints:
        cadence, slug = endpoint.get("expected_cadence"), endpoint["bronze"]["source_slug"]
        if cadence is None:
            continue
        bound, since = SILENT_DAYS[cadence["release"]], days_since.get(slug)
        if since is None or (bound is not None and since > bound):
            silent.add(slug)
    return sorted(silent)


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
    """The publisher's environment: the database role and no object storage."""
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

    from foundation_dagster import alerts, instigators

    platform = platform or collect_lane.contract()
    key = AssetKey(["outbox", "catalog"])

    @asset(key=key, deps=collectors, group_name=KIND, kinds={"postgres"}, automation_condition=condition,
           check_specs=[AssetCheckSpec(CHECK, asset=key, description="No row quarantined and pending not grown "
                                       "since the run before; a warning."),
                        AssetCheckSpec(DELIVERED, asset=key, description="Every collected source has delivered, and "
                                       "within its published release; a warning.")],
           description="The catalog outbox delivered: publish-outbox-once after a collector wrote.")
    def catalog_outbox(context):
        before = pending_before(context.instance, key)
        program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
        result = PipesSubprocessClient().run(context=context, command=[program, COMMAND],
                                             env=environment(database_url(platform))).get_materialize_result()
        summary = reported_summary(result.metadata)
        passed, why = drains(summary, before)
        silent = silent_sources((summary or {}).get("days_since_delivery") or {})
        return MaterializeResult(metadata=result.metadata, data_version=result.data_version, check_results=[
            AssetCheckResult(check_name=CHECK, passed=passed, severity=AssetCheckSeverity.WARN,
                             metadata={"why": why}),
            AssetCheckResult(check_name=DELIVERED, passed=not silent, severity=AssetCheckSeverity.WARN,
                             metadata={alerts.NAMES: ", ".join(silent) or "none"})])

    sensor = AutomationConditionSensorDefinition(
        "outbox_automation", target=[key], run_tags=run_tags(platform), default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the outbox relay when a collector's data version changes with its run's tags.")
    return Definitions(assets=[catalog_outbox], sensors=[sensor])
