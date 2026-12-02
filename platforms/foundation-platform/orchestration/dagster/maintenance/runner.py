"""What a maintenance run does (root ADR-0632), apart from Dagster: definitions.py wires it.

- the run's tables, its plan for spark_maintenance.py (every value lakehouse-maintenance.contract.json's) and the run
  tags of its task: the maintenance role, the one reader of the maintenance principal's catalog slot, at the
  contract's size;
- Spark's settings for the catalog `lk`, written with the slot's client into a scratch directory only the run reads:
  T11b's REST settings, vended credentials only, no key of Spark's own;
- spark-submit of spark_maintenance.py, and each table's outcome from its lines.
"""

import json
import os
import pathlib
import subprocess
import tempfile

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


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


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
    """The table properties expiry reads, as the catalog's reconciler writes them (contract aws.table_properties)."""
    return {key: value for key, value in maintenance["aws"]["table_properties"].items()
            if key.startswith("history.expire.")}


def plan(tables, maintenance):
    """What spark_maintenance.py does, every value the contract's: the steps in its order and each step's options."""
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
    """The maintenance principal's slot: its client and where to use it. Refuses a slot that holds none."""
    slot = f"{catalog['name']}/principal-{platform['maintenance']['principal']}"
    value = client.get_secret_value(SecretId=slot)["SecretString"].strip()
    held = json.loads(value) if value else {}
    missing = [name for name in CLIENT_FIELDS if not held.get(name)]
    if missing:
        raise RuntimeError(f"the catalog client slot {slot} lacks {missing} (applied by infra/aws-lakekeeper)")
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
    """Runs spark_maintenance.py on `tables`: {table: (done, its step records)}. A table is done when every step of
    the contract reported and each passed or was skipped by the contract."""
    with tempfile.TemporaryDirectory(prefix="maintenance-") as directory:
        scratch = pathlib.Path(directory)
        (scratch / "conf").mkdir(mode=0o700)
        settings = scratch / "conf" / "spark-defaults.conf"
        settings.touch(mode=0o600)
        settings.write_text(spark_settings(slot, maintenance, scratch), encoding="utf-8")
        plan_file = scratch / "plan.json"
        plan_file.write_text(json.dumps(plan(tables, maintenance)), encoding="utf-8")
        spark_home = pathlib.Path(os.environ.get("SPARK_HOME", "/opt/spark"))
        command = [*(program or [str(spark_home / "bin" / "spark-submit"), str(SPARK_JOB)]), str(plan_file)]
        environment = {**os.environ, "SPARK_CONF_DIR": str(scratch / "conf"), "HOME": str(scratch)}
        lines = []
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                              env=environment) as process:
            for line in process.stdout:
                lines.append(line.rstrip("\n"))
                log(lines[-1])
    found = steps_of(lines)
    expected = len(maintenance["aws"]["steps"])
    return {table: (len(found.get(table, [])) == expected and all(step["ok"] for step in found.get(table, [])),
                    found.get(table, []))
            for table in tables}
