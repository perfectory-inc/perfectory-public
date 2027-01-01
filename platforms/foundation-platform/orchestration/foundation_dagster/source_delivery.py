"""Whether every source still delivers, and whether the ledger names what Bronze holds, in this code location.

- one asset, `sources/delivery`, downstream of every collector here: it starts when a collector's data version changes
  (definitions.inputs_changed()), never by a schedule, and the code server, whose role reads no job's secret (infra/aws
  dagster.tf), never polls the database;
- its run, under the contract's source_delivery role and a collect size class, runs the publisher's read-source-delivery
  through Dagster Pipes (PipesSubprocessClient, as a lane's command) with the database role and a read pair on Bronze,
  from the credential vendor's alias of its own. It reads the Bronze ledger, which every collector writes, so this one
  run after each collector judges every source. The records the ledger is made of lie in Bronze: the run reads in those
  it lacks;
- its summary names each source's newest file and the newest day its provider said its data is of: the console's data
  status shows those (alerts.data_facts), and nothing else counts the ledger for them;
- the check `sources_delivered` warns, naming them, when a source never delivered or has delivered nothing new
  for longer than how often its provider publishes allows (`published` of the source's own file, source.yaml). A collector whose provider keeps
  answering "no file" or the same old file ends well every day (2026-12-22: five juso areas never came, four data.go.kr
  files stood still), so neither its run nor its freshness says it. Its age is counted in days on which some
  source delivered, so a paused platform ages nothing;
- the check `bronze_ledgered` warns, naming the sources, when Bronze holds a file the ledger does not name: a load takes
  what the ledger lists, so no lane reads that file.
"""

import functools
import os
import re

import yaml

from foundation_dagster import collect_lane

COMMAND = "read-source-delivery"
KIND = "source_delivery"
JOB = f"{KIND}_job"
ASSET = ("sources", "delivery")
CHECK = "sources_delivered"
LEDGER_CHECK = "bronze_ledgered"
SOURCES = collect_lane.PLATFORM_ROOT / "datasets" / "sources"
# How many collecting days a source may deliver nothing new, by how often it is published: the release's
# own length and a provider's late publication; an irregular one is only asked whether it ever delivered.
SILENT_DAYS = {"continuous": 10, "daily": 10, "monthly": 45, "bimonthly": 75, "quarterly": 120, "yearly": 400,
               "irregular": None}


@functools.cache
def published():
    """{Bronze source slug: how often its provider publishes it} of every dataset we receive."""
    return {re.sub(r"[^a-z0-9]", "", source["provider"]) + "__" + dataset: each["published"]
            for path in SOURCES.glob("*/source.yaml")
            for source in [yaml.safe_load(path.read_text(encoding="utf-8"))]
            for dataset, each in source["datasets"].items()}


def silent_sources(days_since, releases=None):
    """The sources that never delivered or are past their release's bound, sorted. `days_since`: the command's
    {source slug: collecting days since its newest Bronze object}."""
    silent = []
    for slug, release in (published() if releases is None else releases).items():
        bound, since = SILENT_DAYS[release], days_since.get(slug)
        if since is None or (bound is not None and since > bound):
            silent.append(slug)
    return sorted(silent)


def reported_summary(metadata):
    """The summary a materialization's metadata carries (foundation_publisher_core::pipes::outcome), or None."""
    entry = (metadata or {}).get("summary")
    value = getattr(entry, "value", None)
    return value if isinstance(value, dict) else None


def run_tags(platform):
    source_delivery = platform["source_delivery"]
    return collect_lane.task_tags(platform, source_delivery["size"], KIND, source_delivery["role"])


def environment(url, credentials, refresh, writer_refresh):
    """The publisher's environment: the database role and the read pair on Bronze, with the command that renews it; and
    the write pair, while what the old ledgers held is written there (crates/collect received/before.rs)."""
    writer = credentials["writer"]
    return {
        collect_lane.env_name("RUNTIME_ENV"): "production",
        collect_lane.env_name("EXECUTION_CONTEXT"): "service",
        "DATABASE_URL": url,
        **collect_lane.lakehouse_environment(credentials),
        **collect_lane.reader_environment(credentials["reader"], refresh),
        collect_lane.env_name("BRONZE_OBJECT_STORAGE_DRIVER"): "r2",
        collect_lane.env_name("LAKEHOUSE_WRITER_ACCESS_KEY_ID"): writer["access_key_id"],
        collect_lane.env_name("LAKEHOUSE_WRITER_SECRET_ACCESS_KEY"): writer["secret_access_key"],
        collect_lane.env_name("LAKEHOUSE_WRITER_SESSION_TOKEN"): writer["session_token"],
        collect_lane.CREDENTIAL_PROCESS_ENV: writer_refresh,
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
        refreshes = [collect_lane.credential_process(alias, context.run_id, role) for role in ("reader", "writer")]
        result = PipesSubprocessClient().run(context=context, command=[program, COMMAND],
                                             env=environment(url, credentials, *refreshes)).get_materialize_result()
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
        default_status=instigators.job_status(platform["source_delivery"]),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the read when a collector's data version changes, with its run's tags.")
    job = define_asset_job(JOB, selection=[key], run_tags=tags, description="The sources' delivery read, by hand.")
    return Definitions(assets=[source_delivery], sensors=[sensor], jobs=[job])
