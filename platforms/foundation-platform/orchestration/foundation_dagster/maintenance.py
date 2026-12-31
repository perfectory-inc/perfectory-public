"""Iceberg's own maintenance of the Lakekeeper catalog's tables, in this code location.

- one asset per table of the Lakekeeper catalog that a lane of this location materializes (lanes.py),
  `maintenance/<ns>/<table>`, on the table's own asset `iceberg/<ns>/<table>`;
- it starts by AutomationCondition.on_cron at the beat of aws-platform.contract.json `maintenance.beat`: after the beat,
  once the table changed since it (Dagster 1.13 "on_cron"); one automation sensor at the platform contract's interval,
  whose runs carry the maintenance role, the small size of a run that only waits, and the kind
  label; its op's Dagster pool, `lakehouse_maintenance`, holds it to one run at a time (dagster.yaml
  `concurrency.pools`);
- the run starts one ECS task of the maintenance Spark task definition (aws-platform.contract.json maintenance,
  infra/aws maintenance.tf: the stock Spark image with Iceberg's runtime) through Dagster Pipes (dagster_aws.pipes
  PipesECSClient), in the run's own cluster and network on the runs' capacity (collect_lane.child_task_kwargs), with the
  plan as the session's extras; the task reports each finished table's materialization (spark_maintenance.py), and the
  run fails, after recording the others, when a table did not finish. No code location of its own: a second always-on
  code server cost about 12 USD a month for minutes of work a day (owner, 2026-12-02).
"""

import json

from foundation_dagster import collect_lane

MAINTENANCE_CONTRACT = collect_lane.LAKEHOUSE_CONTRACTS / "lakehouse-maintenance.contract.json"
ENGINE_CONTRACT = collect_lane.LAKEHOUSE_CONTRACTS / "lakehouse-engine.contract.json"
SPARK_PROGRAM = "/opt/maintenance/spark_maintenance.py"
# Java asks a host's IPv4 address first and R2 has both, so without the option every byte of a compaction passes the NAT
# instance (infra/aws-base ipv6.tf). The option moves the JVM's loopback to ::1 too, where PySpark looks for it only with
# the variable: either alone and the program cannot start.
SPARK_IPV6_OPTION = "-Djava.net.preferIPv6Addresses=true"
SPARK_IPV6_ENVIRONMENT = {"name": "SPARK_PREFER_IPV6", "value": "true"}
KIND = "maintenance"
JOB = "lakehouse_maintenance_job"


def contract():
    return json.loads(MAINTENANCE_CONTRACT.read_text(encoding="utf-8"))


def table_key(table):
    from dagster import AssetKey

    namespace, name = table.split(".", 1)
    return AssetKey(["iceberg", namespace, name])


def maintenance_key(table):
    from dagster import AssetKey

    namespace, name = table.split(".", 1)
    return AssetKey(["maintenance", namespace, name])


def role_arn(platform):
    """The maintenance runs' role, under the run path Dagster may pass (infra/aws dagster.tf), as a lane's is."""
    project = platform["tags"]["project"]
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{project}-{platform['maintenance']['role']}")


def run_tags(platform):
    size = platform["maintenance"]["size"]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def retention(maintenance):
    """The table properties expiry reads, as the catalog's reconciler writes them (contract aws.table_properties)."""
    return {key: value for key, value in maintenance["aws"]["table_properties"].items()
            if key.startswith("history.expire.")}


def r2_reads(engine):
    """The catalog's R2 read settings of the maintenance's Spark (the engine contract's r2_read): drop a pooled connection before R2 does, and read a broken request again with backoff."""
    read = engine["r2_read"]
    return {
        "http-client.type": "apache",
        "http-client.apache.connection-time-to-live-ms": str(read["connection_ttl_ms"]),
        "http-client.apache.connection-max-idle-time-ms": str(read["connection_max_idle_ms"]),
        "http-client.apache.use-idle-connection-reaper-enabled": "true",
        "http-client.apache.tcp-keep-alive-enabled": "true",
        "s3.retry.num-retries": str(read["num_retries"]),
        "s3.retry.min-wait-ms": str(read["min_wait_ms"]),
        "s3.retry.max-wait-ms": str(read["max_wait_ms"]),
    }


def consumers(tables, declaration):
    """Per table, the tables whose lanes read it (the Lakekeeper declaration's grants: a lane's `write` tables, for
    each table it may `select`): the consumers whose recorded input pins the input_pins step keeps
    (revision 2026-12-05). A consumer that records no pin of the table keeps nothing."""
    found = {table: set() for table in tables}
    for grants in declaration["lanes"].values():
        for table in grants.get("select", []):
            if table in found:
                found[table].update(grants.get("write", []))
    return {table: sorted(readers) for table, readers in found.items() if readers}


def plan(tables, maintenance, engine=None, declaration=None):
    """What spark_maintenance.py does, every value the contracts': the steps in their order, each step's options, the
    consumers whose pins each table keeps, and the catalog's R2 read settings."""
    engine = engine or json.loads(ENGINE_CONTRACT.read_text(encoding="utf-8"))
    declaration = declaration or collect_lane.lakekeeper_declaration()
    compaction = maintenance["compaction"]
    expiry = maintenance["snapshot_expiry"]
    target = int(compaction["target_file_bytes"])
    return {
        "tables": sorted(tables),
        "steps": maintenance["aws"]["steps"],
        "skip": {table: maintenance.get("tables", {}).get(table, {}).get("skip", []) for table in tables},
        "compaction": {
            "target-file-size-bytes": str(target),
            "min-file-size-bytes": str(int(target * float(compaction["trigger_small_file_fraction"]))),
            "min-input-files": str(int(compaction["trigger_small_file_count"])),
            "partial-progress.enabled": "true",
            "partial-progress.max-commits": str(int(compaction["partial_progress_max_commits"])),
        },
        "month_end_tag": {
            "month_format": expiry["month_end_tag"]["name_format"],
            "year_format": expiry["year_end_tag"]["name_format"],
            "retain_days": int(expiry["month_end_tag"]["keep_months"]) * 31,
        },
        "pins": consumers(tables, declaration),
        "retention": retention(maintenance),
        "orphan_cleanup": {"safety_days": int(maintenance["orphan_cleanup"]["safety_days"])},
        "catalog": r2_reads(engine),
    }


def spark_task(platform, maintenance, network):
    """run_task's parameters for the Spark task: the run's cluster, network and capacity (`network`,
    collect_lane.child_task_kwargs), the contract's size, and spark-submit with the contract's master and driver
    memory (JVM settings, fixed before Spark reads its own)."""
    spark = maintenance["aws"]["spark"]
    size = maintenance["aws"]["run"]
    command = ["/opt/spark/bin/spark-submit", "--master", spark["master"], "--driver-memory", spark["driver_memory"],
               "--driver-java-options", SPARK_IPV6_OPTION, SPARK_PROGRAM]
    return {
        **network,
        "taskDefinition": platform["maintenance"]["spark_family"],
        "overrides": {
            "cpu": str(size["cpu"]),
            "memory": str(size["memory"]),
            "containerOverrides": [{"name": platform["maintenance"]["spark_container"], "command": command,
                                    "environment": [SPARK_IPV6_ENVIRONMENT]}],
        },
    }


def failed_tables(messages):
    return sorted({table for message in messages if isinstance(message, dict) for table in message.get("failed", [])})


def run_spark(context, tables, platform, maintenance, asked=None):
    """One Spark task for `tables` through Pipes, their maintenance or what else the plan `asked` says of them
    (table_move.py): the invocation, once the task ended."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    return client.run(context=context, run_task_params=spark_task(platform, maintenance, network),
                      extras={"plan": asked or plan(tables, maintenance)})


def definitions(tables, platform=None, maintenance=None, spark=run_spark):
    """The maintenance of `tables`: the Lakekeeper tables a lane of this location writes (lanes.py), so no
    maintenance asset waits on a table whose lane is not here. Each waits on its table's own asset."""
    from dagster import (AssetSpec, AutomationCondition, AutomationConditionSensorDefinition, Definitions, Failure,
                         define_asset_job, multi_asset)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    maintenance = maintenance or contract()
    beat = platform["maintenance"]["beat"]
    condition = AutomationCondition.on_cron(beat["cron"], cron_timezone=beat["timezone"])
    specs = [AssetSpec(maintenance_key(table), deps=[table_key(table)],
                       automation_condition=condition,
                       group_name=KIND, skippable=True, metadata={"table": table},
                       description=f"Iceberg's own maintenance of {table}, the day it changed.")
             for table in sorted(tables)]
    if not specs:
        return Definitions()

    @multi_asset(name="lakehouse_maintenance", specs=specs, can_subset=True, pool="lakehouse_maintenance")
    def lakehouse_maintenance(context):
        chosen = [".".join(key.path[1:]) for key in sorted(context.selected_asset_keys, key=lambda key: key.path)]
        invocation = spark(context, chosen, platform, maintenance)
        yield from invocation.get_results()
        failed = failed_tables(invocation.get_custom_messages())
        if failed:
            raise Failure(f"maintenance failed on {failed}; the other tables are done and the next beat tries again",
                          allow_retries=True)

    sensor = AutomationConditionSensorDefinition(
        "lakehouse_maintenance_automation", target=[spec.key for spec in specs], run_tags=run_tags(platform),
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts each table's maintenance by its condition with its run's tags.")
    one = platform["maintenance"]["check"]["table"]
    by_hand = [define_asset_job(JOB, selection=[maintenance_key(one)], run_tags=run_tags(platform),
                                description=f"The maintenance of {one} alone, by hand.")] if one in tables else []
    return Definitions(assets=[lakehouse_maintenance], sensors=[sensor], jobs=by_hand)
