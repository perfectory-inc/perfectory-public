"""The maintenance code location (root ADR-0632): Iceberg's own maintenance procedures, in the stock Spark image this
location runs (Dockerfile.maintenance), on each table of the Lakekeeper catalog once on the day it changed.

- one asset per table of the generated declaration (config/lakekeeper-declaration.v1.json), `maintenance/<ns>/<table>`,
  on the table's own asset `iceberg/<ns>/<table>` (the load lanes', orchestration/dagster/aws/definitions.py);
- it starts by AutomationCondition.on_cron at the beat of lakehouse-maintenance.contract.json `aws.beat`: after the
  beat, once the table changed since it (Dagster 1.13 "on_cron"); one automation sensor, evaluated every
  `dagster.automation.minimum_interval_seconds` of the platform contract (root ADR-0630 §2);
- its run's task has the maintenance role, the one reader of the maintenance principal's catalog slot
  (infra/aws-lakekeeper identity.tf), at the contract's size; the run queue limits its kind (aws/dagster.yaml);
- the run writes Spark's settings, the slot's client among them, into a scratch directory only it reads, and runs
  spark_maintenance.py on the run's tables; each table's steps become its asset's metadata, and a failed step fails
  the run once the other tables are done (the AWS location's run failure alarm watches every location).
"""

import json
import os
import pathlib
import subprocess
import tempfile

from dagster import (AssetKey, AssetSpec, AutomationCondition, AutomationConditionSensorDefinition,
                     DefaultSensorStatus, Definitions, Failure, MaterializeResult, multi_asset)

HERE = pathlib.Path(__file__).resolve().parent
PLATFORM = HERE.parents[2]
PLATFORM_CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
CATALOG_CONTRACT = PLATFORM / "config" / "lakekeeper-prod.contract.json"
DECLARATION = PLATFORM / "config" / "lakekeeper-declaration.v1.json"
MAINTENANCE_CONTRACT = PLATFORM / "infra" / "lakehouse" / "contracts" / "lakehouse-maintenance.contract.json"
SPARK_JOB = HERE / "spark_maintenance.py"
KIND_TAG = "perfectory-platform/kind"
KIND = "maintenance"
STEP_LINE = "maintenance-step "
# The fields of a principal's catalog slot (infra/aws-lakekeeper identity.tf writes them all).
CLIENT_FIELDS = ("client_id", "client_secret", "token_uri", "scope", "catalog_uri", "warehouse")
DAY_MS = 86_400_000


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def table_key(table):
    namespace, name = table.split(".", 1)
    return AssetKey(["iceberg", namespace, name])


def maintenance_key(table):
    namespace, name = table.split(".", 1)
    return AssetKey(["maintenance", namespace, name])


def role_arn(platform):
    """The maintenance runs' role, under the run path Dagster may pass (infra/aws dagster.tf), as a lane's is."""
    project = platform["tags"]["project"]
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{project}-{platform['maintenance']['role']}")


def run_tags(platform, maintenance):
    size = maintenance["aws"]["run"]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        KIND_TAG: KIND,
    }


def retention(maintenance):
    """The table properties expiry reads, as the catalog's reconciler writes them from the same contract."""
    expiry = maintenance["snapshot_expiry"]
    return {
        "history.expire.max-snapshot-age-ms": str(int(expiry["retain_days"]) * DAY_MS),
        "history.expire.min-snapshots-to-keep": str(int(expiry["retain_last"])),
    }


def plan(tables, maintenance):
    """What spark_maintenance.py does, every value the contract's: the steps in its order and each step's options."""
    compaction = maintenance["compaction"]
    month_end = maintenance["snapshot_expiry"]["month_end_tag"]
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
            "month_format": month_end["name_format"],
            "year_format": maintenance["snapshot_expiry"]["year_end_tag"]["name_format"],
            "retain_days": int(month_end["keep_months"]) * 365 // 12 + 1,
        },
        "retention": retention(maintenance),
        "orphan_cleanup": {"safety_days": int(maintenance["orphan_cleanup"]["safety_days"])},
    }


def spark_settings(slot, maintenance, scratch):
    """spark-defaults.conf for the catalog `lk`: T11b's REST settings with vended credentials only, no key of Spark's
    own; s3.delete-enabled=true overrides the false a soft-deletion warehouse sends (root ADR-0624 §5-2)."""
    spark = maintenance["aws"]["spark"]
    values = {
        "spark.master": spark["master"],
        "spark.driver.memory": spark["driver_memory"],
        "spark.local.dir": str(scratch / "spark"),
        "spark.sql.session.timeZone": "UTC",
        "spark.redaction.regex": "(?i)secret|password|token|access[.]?key|credential",
        "spark.sql.extensions": "org.apache.iceberg.spark.extensions.IcebergSparkSessionExtensions",
        "spark.sql.catalog.lk": "org.apache.iceberg.spark.SparkCatalog",
        "spark.sql.catalog.lk.type": "rest",
        "spark.sql.catalog.lk.uri": slot["catalog_uri"],
        "spark.sql.catalog.lk.warehouse": slot["warehouse"],
        "spark.sql.catalog.lk.credential": f"{slot['client_id']}:{slot['client_secret']}",
        "spark.sql.catalog.lk.oauth2-server-uri": slot["token_uri"],
        "spark.sql.catalog.lk.scope": slot["scope"],
        "spark.sql.catalog.lk.header.X-Iceberg-Access-Delegation": "vended-credentials",
        "spark.sql.catalog.lk.io-impl": "org.apache.iceberg.aws.s3.S3FileIO",
        "spark.sql.catalog.lk.rest-catalog-purge": "true",
        "spark.sql.catalog.lk.s3.delete-enabled": "true",
    }
    return "".join(f"{key} {value}\n" for key, value in values.items())


def catalog_slot(client, platform, catalog):
    """The maintenance principal's slot: its client and where to use it. Failure names a slot that holds none."""
    slot = f"{catalog['name']}/principal-{platform['maintenance']['principal']}"
    value = client.get_secret_value(SecretId=slot)["SecretString"].strip()
    held = json.loads(value) if value else {}
    missing = [name for name in CLIENT_FIELDS if not held.get(name)]
    if missing:
        raise Failure(f"the catalog client slot {slot} lacks {missing} (applied by infra/aws-lakekeeper)")
    return held


def steps_of(lines):
    """{table: [step records]} from spark_maintenance.py's lines."""
    found = {}
    for line in lines:
        if line.startswith(STEP_LINE):
            record = json.loads(line[len(STEP_LINE):])
            found.setdefault(record["table"], []).append(record)
    return found


def maintain(tables, slot, maintenance, log, program=None):
    """Runs spark_maintenance.py on `tables`; {table: (ok, steps)}."""
    with tempfile.TemporaryDirectory(prefix="maintenance-") as directory:
        scratch = pathlib.Path(directory)
        (scratch / "conf").mkdir(mode=0o700)
        settings = scratch / "conf" / "spark-defaults.conf"
        settings.touch(mode=0o600)
        settings.write_text(spark_settings(slot, maintenance, scratch), encoding="utf-8")
        plan_file = scratch / "plan.json"
        plan_file.write_text(json.dumps(plan(tables, maintenance)), encoding="utf-8")
        spark_home = pathlib.Path(os.environ.get("SPARK_HOME", "/opt/spark"))
        command = program or [str(spark_home / "bin" / "spark-submit"), str(SPARK_JOB), str(plan_file)]
        environment = {**os.environ, "SPARK_CONF_DIR": str(scratch / "conf"), "HOME": str(scratch)}
        lines = []
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                              env=environment) as process:
            for line in process.stdout:
                line = line.rstrip("\n")
                lines.append(line)
                log(line)
    found = steps_of(lines)
    expected = len(maintenance["aws"]["steps"])

    def done(steps):
        """Every step reported, each passed or skipped by the contract."""
        return len(steps) == expected and all(step["ok"] for step in steps)

    return {table: (done(found.get(table, [])), found.get(table, [])) for table in tables}


def definitions(platform=None, maintenance=None, declaration=None):
    platform = platform or read(PLATFORM_CONTRACT)
    maintenance = maintenance or read(MAINTENANCE_CONTRACT)
    declaration = declaration or read(DECLARATION)
    beat = maintenance["aws"]["beat"]
    condition = AutomationCondition.on_cron(beat["cron"], cron_timezone=beat["timezone"])
    tables = sorted(declaration["tables"])
    specs = [AssetSpec(maintenance_key(table), deps=[table_key(table)], automation_condition=condition,
                       group_name=KIND, skippable=True, metadata={"table": table},
                       description=f"Iceberg's own maintenance of {table}, the day it changed (root ADR-0632).")
             for table in tables]
    if not specs:
        return Definitions()

    @multi_asset(name="lakehouse_maintenance", specs=specs, can_subset=True)
    def lakehouse_maintenance(context):
        import boto3

        chosen = [".".join(key.path[1:]) for key in sorted(context.selected_asset_keys, key=lambda key: key.path)]
        secrets = boto3.client("secretsmanager", region_name=platform["region"])
        slot = catalog_slot(secrets, platform, read(CATALOG_CONTRACT))
        outcome = maintain(chosen, slot, maintenance, context.log.info)
        failed = []
        for table in chosen:
            ok, steps = outcome[table]
            if not ok:
                failed.append(table)
                continue
            yield MaterializeResult(asset_key=maintenance_key(table), metadata={
                step["step"]: {key: value for key, value in step.items() if key not in ("table", "step")}
                for step in steps})
        if failed:
            raise Failure(f"maintenance failed on {failed}; the other tables are done and the next beat tries again")

    sensor = AutomationConditionSensorDefinition(
        "lakehouse_maintenance_automation", target=[spec.key for spec in specs],
        run_tags=run_tags(platform, maintenance), default_status=DefaultSensorStatus.RUNNING,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts each table's maintenance by its condition (ADR-0632) with its run's tags.")
    return Definitions(assets=[lakehouse_maintenance], sensors=[sensor])


defs = definitions()
