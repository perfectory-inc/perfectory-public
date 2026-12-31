"""Iceberg's own maintenance procedures on tables of the Lakekeeper catalog: the maintenance Spark
task's program, started by the AWS code location's maintenance assets through Dagster Pipes
(orchestration/foundation_dagster/maintenance.py), against the catalog `lk`.

The run's plan comes as the Pipes session's extras: the tables, the steps in the contract's order and each step's
values. The catalog's client comes from the task's environment, which the task's execution role fills from the
maintenance principal's slot; Spark reaches storage only with the credentials the catalog vends per table. A plan that
names a Region under `glue` is for the tables at AWS Glue's catalog, where the task's own role is all it has. Every step
is an upstream procedure or DDL of Iceberg 1.12 for Spark 4.1: rewrite_data_files, rewrite_manifests,
CREATE TAG ... RETAIN, the input pins' CREATE OR REPLACE TAG and DROP TAG, expire_snapshots (with no age argument: the table's history.expire.* properties, which the
catalog's reconciler writes) and remove_orphan_files with prefix listing.

A table whose steps all passed is reported as its asset's materialization, its steps as metadata; a failed step skips
that table's later steps, never another table's, and the tables that failed go back as one custom message, so the run
can fail after recording the others. Each step is also one `maintenance-step` line of the task's log. No credential is
printed.
"""

import json
import os
import sys
from datetime import datetime, timedelta, timezone

CATALOG = "lk"
LINE = "maintenance-step"
# The task's environment: the fields of the maintenance principal's slot (infra/aws maintenance.tf injects them).
CLIENT_ENVIRONMENT = ("CLIENT_ID", "CLIENT_SECRET", "TOKEN_URI", "SCOPE", "CATALOG_URI", "WAREHOUSE")


def emit(**fields):
    print(f"{LINE} {json.dumps(fields, sort_keys=True, default=str)}", flush=True)


def quoted(table):
    namespace, name = table.split(".", 1)
    for part in (namespace, name):
        if not part.replace("_", "").isalnum():
            raise ValueError(f"{table!r} is not <namespace>.<table> of plain names")
    return f"{CATALOG}.{namespace}.{name}"


def catalog_settings(environment, glue=None):
    """Spark's settings for the catalog `lk`: T11b's REST settings with vended credentials only, no key of Spark's
    own; s3.delete-enabled=true overrides the false a soft-deletion warehouse sends. For AWS Glue's catalog in the Region
    `glue`, Iceberg's own Glue catalog: it reads a table from the metadata file its entry names, where the REST catalog
    would take Glue's answer for the table (duckdb-iceberg #1359 says what that lacks)."""
    session = {
        "spark.sql.session.timeZone": "UTC",
        "spark.redaction.regex": "(?i)secret|password|token|access[.]?key|credential",
        "spark.sql.extensions": "org.apache.iceberg.spark.extensions.IcebergSparkSessionExtensions",
        "spark.sql.catalog.lk": "org.apache.iceberg.spark.SparkCatalog",
    }
    if glue:
        return {**session, "spark.sql.catalog.lk.type": "glue", "spark.sql.catalog.lk.client.region": glue,
                "spark.sql.catalog.lk.io-impl": "org.apache.iceberg.aws.s3.S3FileIO"}
    missing = [name for name in CLIENT_ENVIRONMENT if not environment.get(name)]
    if missing:
        raise RuntimeError(f"the task's environment lacks {missing} (the maintenance principal's slot)")
    return {
        **session,
        "spark.sql.catalog.lk.type": "rest",
        "spark.sql.catalog.lk.uri": environment["CATALOG_URI"],
        "spark.sql.catalog.lk.warehouse": environment["WAREHOUSE"],
        "spark.sql.catalog.lk.credential": f"{environment['CLIENT_ID']}:{environment['CLIENT_SECRET']}",
        "spark.sql.catalog.lk.oauth2-server-uri": environment["TOKEN_URI"],
        "spark.sql.catalog.lk.scope": environment["SCOPE"],
        "spark.sql.catalog.lk.header.X-Iceberg-Access-Delegation": "vended-credentials",
        "spark.sql.catalog.lk.io-impl": "org.apache.iceberg.aws.s3.S3FileIO",
        "spark.sql.catalog.lk.rest-catalog-purge": "true",
        "spark.sql.catalog.lk.s3.delete-enabled": "true",
    }


def rows(spark, sql):
    return [row.asDict() for row in spark.sql(sql).collect()]


def compaction(spark, table, plan, now):
    options = ", ".join(f"'{key}', '{value}'" for key, value in sorted(plan["compaction"].items()))
    return rows(spark, f"CALL {CATALOG}.system.rewrite_data_files(table => '{table}', options => map({options}))")


def manifests(spark, table, plan, now):
    return rows(spark, f"CALL {CATALOG}.system.rewrite_manifests(table => '{table}')")


def month_end_tag(spark, table, plan, now):
    """The month that ended last: the snapshot `main` was at when it ended (UTC), tagged under the contract's name
    with Iceberg's reference retention; December's also as the year's end, with none. A tag already there is kept."""
    values = plan["month_end_tag"]
    this_month = now.replace(day=1, hour=0, minute=0, second=0, microsecond=0)
    ended = (this_month - timedelta(days=1)).replace(day=1)
    found = rows(spark, f"SELECT snapshot_id FROM {quoted(table)}.history WHERE is_current_ancestor "
                        f"AND made_current_at < TIMESTAMP '{this_month:%Y-%m-%d %H:%M:%S}' "
                        "ORDER BY made_current_at DESC LIMIT 1")
    if not found:
        return [{"tag": None, "reason": f"main held no snapshot before {this_month:%Y-%m-%d}"}]
    snapshot = int(found[0]["snapshot_id"])
    tags = [(ended.strftime(values["month_format"]), f" RETAIN {int(values['retain_days'])} DAYS")]
    if ended.month == 12:
        tags.append((ended.strftime(values["year_format"]), ""))
    made = []
    for name, retain in tags:
        spark.sql(f"ALTER TABLE {quoted(table)} CREATE TAG IF NOT EXISTS `{name}` AS OF VERSION {snapshot}{retain}")
        made.append({"tag": name, "snapshot_id": snapshot})
    return made


# What a versions build records of its inputs (services/foundation-outbox-publisher gold_versions_commit): the commit
# its next run plans from is the newest of main's lineage that records the version sequence, and that commit's input
# snapshots are the build's pins; each pin is kept under the build's input tag, one per consumer table.
VERSION_SEQ_PROPERTY = "foundation.version-seq"
SOURCE_SNAPSHOTS_PROPERTY = "foundation.source-iceberg-snapshots"
INPUT_TAG_PREFIX = "foundation-gold-input-"


def recorded_pin(spark, consumer, table):
    """The snapshot of `table` the consumer's next run plans from (gold_versions_commit::base), or None."""
    history = rows(spark, f"SELECT s.summary FROM {quoted(consumer)}.history h JOIN {quoted(consumer)}.snapshots s "
                          "ON h.snapshot_id = s.snapshot_id WHERE h.is_current_ancestor ORDER BY h.made_current_at DESC")
    for row in history:
        summary = row["summary"] or {}
        if VERSION_SEQ_PROPERTY in summary:
            pinned = json.loads(summary.get(SOURCE_SNAPSHOTS_PROPERTY) or "{}").get(table)
            return None if pinned is None else int(pinned)
    return None


def input_pins(spark, table, plan, now):
    """The snapshots of this table its consumers recorded as their inputs, kept from the expiry that follows: a lane may only read its inputs, so this job, which already rewrites and
    expires them, makes or moves each consumer's input tag to the snapshot that consumer recorded, and drops an input
    tag no consumer's commit names any more. A tag carries no RETAIN: it stays while a consumer records it (a pin outlives
    the retention window by design). A recorded snapshot the table does not hold is reported, not
    tagged, so one consumer's record neither fails this table's expiry nor names a snapshot it never had."""
    existing = {int(row["snapshot_id"]) for row in rows(spark, f"SELECT snapshot_id FROM {quoted(table)}.snapshots")}
    kept, done = {}, []
    for consumer in plan["pins"].get(table, []):
        snapshot = recorded_pin(spark, consumer, table)
        if snapshot is None:
            continue
        if snapshot not in existing:
            done.append({"consumer": consumer, "snapshot_id": snapshot, "not_held": True})
            emit(table=table, step="input_pins", ok=False, consumer=consumer, snapshot_id=snapshot,
                 error="the consumer records a snapshot this table does not hold")
            continue
        kept[INPUT_TAG_PREFIX + consumer.replace(".", "-")] = snapshot
    held = {row["name"]: int(row["snapshot_id"])
            for row in rows(spark, f"SELECT name, snapshot_id FROM {quoted(table)}.refs WHERE type = 'TAG'")}
    for name, snapshot in sorted(kept.items()):
        if held.get(name) != snapshot:
            spark.sql(f"ALTER TABLE {quoted(table)} CREATE OR REPLACE TAG `{name}` AS OF VERSION {snapshot}")
        done.append({"tag": name, "snapshot_id": snapshot})
    for name in sorted(held):
        if name.startswith(INPUT_TAG_PREFIX) and name not in kept:
            spark.sql(f"ALTER TABLE {quoted(table)} DROP TAG IF EXISTS `{name}`")
            done.append({"tag": name, "dropped": True})
    return done


# The mark a set's tables are read at (lakehouse_infrastructure Release), a property of the table the plan's `marks` names.
RELEASE_PROPERTY = "foundation.release"
CURRENT = "__current"
# The snapshot readers read (lakehouse_infrastructure ROWS_TAG), and the one of the edition they can be taken back to.
ROWS_TAG, ROWS_BEFORE_TAG = "foundation-rows", "foundation-rows-before"


def properties(spark, table):
    return {row["key"]: row["value"] for row in rows(spark, f"SHOW TBLPROPERTIES {quoted(table)}")}


def release(spark, table, plan):
    """The mark this table is read at; {} where its set has none yet."""
    return json.loads(properties(spark, plan["marks"][table]).get(RELEASE_PROPERTY, "{}"))


def rows_tag(spark, table, plan, now):
    """The snapshots of this table the mark names, of the edition readers read and of the one before it, tagged before the
    expiry: a marked snapshot outlives the window when no row moves for longer. The tag of an edition that names none
    of this table stays where it is, and the other goes once there is no edition before."""
    mark, which = release(spark, table, plan), "current" if table.endswith(CURRENT) else "log"
    if not mark:
        return []

    def named(edition):
        return (edition or {}).get("tables", {}).get(table.removesuffix(CURRENT), {}).get(which)

    held = {row["name"]: int(row["snapshot_id"])
            for row in rows(spark, f"SELECT name, snapshot_id FROM {quoted(table)}.refs WHERE type = 'TAG'")}
    done = []
    for name, snapshot in ((ROWS_TAG, named(mark)), (ROWS_BEFORE_TAG, named(mark.get("before")))):
        if snapshot is not None:
            if held.get(name) != snapshot:
                spark.sql(f"ALTER TABLE {quoted(table)} CREATE OR REPLACE TAG `{name}` AS OF VERSION {snapshot}")
            done.append({"tag": name, "snapshot_id": snapshot})
        elif name in held and name == ROWS_BEFORE_TAG:
            spark.sql(f"ALTER TABLE {quoted(table)} DROP TAG IF EXISTS `{name}`")
            done.append({"tag": name, "dropped": True})
    return done


def snapshot_expiry(spark, table, plan, now):
    """Iceberg's expiry with the table's own retention: refused when the table does not hold the declared one, since
    the procedure would otherwise fall back to Iceberg's five-day default. Nothing expires while no mark says what is
    read, or a person holds readers at the edition before: the commits after it are what they are let go on to."""
    held = properties(spark, table)
    wrong = {key: held.get(key) for key, value in plan["retention"].items() if held.get(key) != value}
    if wrong:
        raise RuntimeError(f"the table holds {wrong}, not the declared retention {plan['retention']}")
    mark = release(spark, table, plan)
    if not mark or mark.get("held"):
        return [{"kept": "readers are held at the edition before" if mark else "no release mark names what is read"}]
    return rows(spark, f"CALL {CATALOG}.system.expire_snapshots(table => '{table}')")


def orphan_cleanup(spark, table, plan, now):
    older = now - timedelta(days=int(plan["orphan_cleanup"]["safety_days"]))
    return rows(spark, f"CALL {CATALOG}.system.remove_orphan_files(table => '{table}', "
                       f"older_than => TIMESTAMP '{older:%Y-%m-%d %H:%M:%S}', prefix_listing => true)")


def reshape(spark, table, plan, now):
    """The columns the plan drops, taken out of the table and out of its files, each written again; refused when what the
    other columns hold is not what it was. No step of the maintenance: the tables' move asks for it (table_move.py) and
    takes it away."""
    held = spark.table(quoted(table)).columns
    kept = ", ".join(f"`{name}`" for name in held if name not in plan["drops"])

    def summed():
        return rows(spark, "SELECT count(*) AS held, CAST(sum(CAST(xxhash64("
                           f"{kept}) AS DECIMAL(38, 0))) AS STRING) AS hashed FROM {quoted(table)}")

    before, dropped = summed(), [name for name in held if name in plan["drops"]]
    for name in dropped:
        spark.sql(f"ALTER TABLE {quoted(table)} DROP COLUMN `{name}`")
    made = rows(spark, f"CALL {CATALOG}.system.rewrite_data_files(table => '{table}', options => map('rewrite-all', 'true', "
                       f"'target-file-size-bytes', '{plan['compaction']['target-file-size-bytes']}'))")
    if summed() != before:
        raise RuntimeError(f"the columns left held {before} before {dropped} were dropped, and do not now")
    return [{"dropped": dropped, **before[0]}, *made]


STEPS = {
    "compaction": compaction,
    "manifests": manifests,
    "month_end_tag": month_end_tag,
    "input_pins": input_pins,
    "rows_tag": rows_tag,
    "snapshot_expiry": snapshot_expiry,
    "orphan_cleanup": orphan_cleanup,
    "reshape": reshape,
}


def maintain(spark, plan, report):
    """Every table of the plan, its steps in order. `report(table, steps)` gets each table whose steps all passed;
    returns the tables that did not."""
    unknown = [step for step in plan["steps"] if step not in STEPS]
    if unknown:
        raise RuntimeError(f"steps this program does not know: {unknown}")
    failed = []
    for table in plan["tables"]:
        quoted(table)
        done = {}
        for step in plan["steps"]:
            if step in plan["skip"].get(table, []):
                done[step] = {"skipped": True}
                emit(table=table, step=step, ok=True, skipped=True)
                continue
            try:
                result = STEPS[step](spark, table, plan, datetime.now(timezone.utc))
            except Exception as error:  # the type and the first line are the evidence; the next table still runs
                emit(table=table, step=step, ok=False, error=f"{type(error).__name__}: {str(error).splitlines()[0][:300]}")
                failed.append(table)
                break
            done[step] = {"rows": result[:20], "count": len(result)}
            emit(table=table, step=step, ok=True, count=len(result))
        else:
            report(table, done)
    return failed


def asset_key(table):
    return "maintenance/" + "/".join(table.split(".", 1))


def main():
    from dagster_pipes import open_dagster_pipes
    from pyspark.sql import SparkSession

    with open_dagster_pipes() as pipes:
        plan = pipes.extras["plan"]
        builder = SparkSession.builder.appName("lakehouse-maintenance")
        # The plan's R2 read settings first, so the client and its vended credentials stay the environment's.
        reads = {f"spark.sql.catalog.{CATALOG}.{key}": value for key, value in plan["catalog"].items()}
        for key, value in {**reads, **catalog_settings(os.environ, plan.get("glue"))}.items():
            builder = builder.config(key, value)
        spark = builder.getOrCreate()
        spark.sparkContext.setLogLevel("WARN")
        try:
            failed = maintain(spark, plan, lambda table, steps: pipes.report_asset_materialization(
                asset_key=asset_key(table), metadata={step: {"raw_value": value, "type": "json"}
                                                      for step, value in steps.items()}))
        finally:
            spark.stop()
        pipes.report_custom_message({"failed": failed})
    return 0


if __name__ == "__main__":
    sys.exit(main())
