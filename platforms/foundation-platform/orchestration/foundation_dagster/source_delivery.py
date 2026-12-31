"""Whether every source still delivers, and whether the ledger names what Bronze holds, in this code location.

- one asset, `sources/delivery`, downstream of every collector here: it starts when a collector's data version changes
  (definitions.inputs_changed()), never by a schedule, and the code server, whose role reads no job's secret (infra/aws
  dagster.tf), never polls the database;
- its run, under the contract's source_delivery role and a collect size class, runs the publisher's read-source-delivery
  through Dagster Pipes (PipesSubprocessClient, as a lane's command) with the database role and a read pair on Bronze,
  from the credential vendor's alias of its own. It reads the Bronze ledger, which every collector writes, so this one
  run after each collector judges every source;
- its summary names each source's newest file and the newest day its provider said its data is of: the console's data
  status shows those (alerts.data_facts), and nothing else counts the ledger for them;
- the check `sources_delivered` warns, naming them, when a source the endpoint catalog says is collected never
  delivered or has delivered nothing new for longer than its published release allows. A collector whose provider keeps
  answering "no file" or the same old file ends well every day (2026-12-22: five juso areas never came, four data.go.kr
  files stood still), so neither its run nor its freshness says it. Its age is counted in days on which some
  source delivered, so a paused platform ages nothing;
- the check `bronze_ledgered` warns, naming the sources, when Bronze holds a file the ledger does not name: a load takes
  what the ledger lists, so no lane reads that file.
"""

import json
import os

from foundation_dagster import collect_lane

COMMAND = "read-source-delivery"
KIND = "source_delivery"
JOB = f"{KIND}_job"
ASSET = ("sources", "delivery")
CHECK = "sources_delivered"
LEDGER_CHECK = "bronze_ledgered"
ENDPOINTS = collect_lane.PLATFORM_ROOT / "contracts" / "public-source-endpoint-catalog.v1.json"
# How many collecting days a source may deliver nothing new, by its catalog release (expected_cadence): the release's
# own length and a provider's late publication; an irregular one is only asked whether it ever delivered.
SILENT_DAYS = {"continuous": 10, "daily": 10, "monthly": 45, "bimonthly": 75, "quarterly": 120, "yearly": 400,
               "irregular": None}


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


def role_arn(platform):
    """These runs' role, under the run path Dagster may pass (infra/aws source-delivery.tf), as a lane's is."""
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{platform['source_delivery']['role']}")


def run_tags(platform):
    size = platform["collect"]["size_classes"][platform["source_delivery"]["size"]]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def environment(url, credentials, refresh):
    """The publisher's environment: the database role and the read pair on Bronze, with the command that renews it."""
    return {
        collect_lane.env_name("RUNTIME_ENV"): "production",
        collect_lane.env_name("EXECUTION_CONTEXT"): "service",
        "DATABASE_URL": url,
        **collect_lane.lakehouse_environment(credentials),
        **collect_lane.reader_environment(credentials["reader"], refresh),
    }


def definitions(collectors, condition, platform=None):
    """The asset downstream of `collectors` (asset keys), started by `condition`, and its automation sensor."""
    from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, AssetKey,
                         AutomationConditionSensorDefinition, Definitions, MaterializeResult,
                         PipesSubprocessClient, asset, define_asset_job)

    from foundation_dagster import alerts, instigators

    platform = platform or collect_lane.contract()
    key = AssetKey(ASSET)

    @asset(key=key, deps=collectors, group_name=KIND, kinds={"postgres"}, automation_condition=condition,
           check_specs=[AssetCheckSpec(CHECK, asset=key, description="Every collected source has delivered, and "
                                       "within its published release; a warning."),
                        AssetCheckSpec(LEDGER_CHECK, asset=key, description="The ledger names every file Bronze has held "
                                       "for a day: a lane reads what the ledger lists; a warning.")],
           description="How long each source has delivered nothing new, and the files of Bronze the ledger does not name, "
                       "read after a collector wrote.")
    def source_delivery(context):
        import boto3

        program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
        url = collect_lane.database_url(boto3.client("secretsmanager", region_name=platform["region"]), platform)
        alias = platform["source_delivery"]["vend_alias"]
        credentials = collect_lane.vended(boto3.client("lambda", region_name=platform["region"]),
                                          collect_lane.vendor_function(platform), alias, context.run_id)
        refresh = collect_lane.credential_process(alias, context.run_id, "reader")
        result = PipesSubprocessClient().run(context=context, command=[program, COMMAND],
                                             env=environment(url, credentials, refresh)).get_materialize_result()
        summary = reported_summary(result.metadata) or {}
        silent = silent_sources(summary.get("days_since_delivery") or {})
        # A command that reported none read none.
        unledgered = summary.get("unledgered", {"unread": None})
        return MaterializeResult(metadata=result.metadata, data_version=result.data_version, check_results=[
            AssetCheckResult(check_name=CHECK, passed=not silent, severity=AssetCheckSeverity.WARN,
                             metadata={alerts.NAMES: ", ".join(silent) or "none"}),
            AssetCheckResult(check_name=LEDGER_CHECK, passed=not unledgered, severity=AssetCheckSeverity.WARN,
                             metadata={alerts.NAMES: ", ".join(sorted(unledgered)) or "none"})])

    tags = run_tags(platform)
    sensor = AutomationConditionSensorDefinition(
        f"{KIND}_automation", target=[key], run_tags=tags,
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the read when a collector's data version changes, with its run's tags.")
    job = define_asset_job(JOB, selection=[key], run_tags=tags, description="The sources' delivery read, by hand.")
    return Definitions(assets=[source_delivery], sensors=[sensor], jobs=[job])
