"""Iceberg's own maintenance procedures on tables of the Lakekeeper catalog (root ADR-0632), run by spark-submit from
the maintenance code location (definitions.py) against the catalog `lk` its settings name.

    spark-submit spark_maintenance.py <plan.json>

The plan (definitions.plan) names the tables, the steps in the contract's order and each step's values. Every step is
an upstream procedure or DDL of Iceberg 1.12 for Spark 3.5: rewrite_data_files, rewrite_manifests, CREATE TAG ... RETAIN,
expire_snapshots (with no age argument: the table's history.expire.* properties, which the catalog's reconciler writes)
and remove_orphan_files with prefix listing. Prints one JSON line per table and step, never a credential, and exits 1
when any step failed; a table's failed step skips that table's later steps, never another table's.
"""

import json
import sys
from datetime import datetime, timedelta, timezone

from pyspark.sql import SparkSession

CATALOG = "lk"
LINE = "maintenance-step"


def emit(**fields):
    print(f"{LINE} {json.dumps(fields, sort_keys=True, default=str)}", flush=True)


def quoted(table):
    namespace, name = table.split(".", 1)
    for part in (namespace, name):
        if not part.replace("_", "").isalnum():
            raise ValueError(f"{table!r} is not <namespace>.<table> of plain names")
    return f"{CATALOG}.{namespace}.{name}"


def rows(spark, sql):
    return [row.asDict() for row in spark.sql(sql).collect()]


def compaction(spark, table, plan):
    values = plan["compaction"]
    options = ", ".join(f"'{key}', '{value}'" for key, value in sorted(values.items()))
    return rows(spark, f"CALL {CATALOG}.system.rewrite_data_files(table => '{table}', options => map({options}))")


def manifests(spark, table, plan):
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


def snapshot_expiry(spark, table, plan):
    """Iceberg's expiry with the table's own retention: refused when the table does not hold the declared one, since
    the procedure would otherwise fall back to Iceberg's five-day default."""
    held = {row["key"]: row["value"] for row in rows(spark, f"SHOW TBLPROPERTIES {quoted(table)}")}
    wrong = {key: held.get(key) for key, value in plan["retention"].items() if held.get(key) != value}
    if wrong:
        raise RuntimeError(f"the table holds {wrong}, not the declared retention {plan['retention']}")
    return rows(spark, f"CALL {CATALOG}.system.expire_snapshots(table => '{table}')")


def orphan_cleanup(spark, table, plan, now):
    older = now - timedelta(days=int(plan["orphan_cleanup"]["safety_days"]))
    return rows(spark, f"CALL {CATALOG}.system.remove_orphan_files(table => '{table}', "
                       f"older_than => TIMESTAMP '{older:%Y-%m-%d %H:%M:%S}', prefix_listing => true)")


STEPS = {
    "compaction": compaction,
    "manifests": manifests,
    "month_end_tag": month_end_tag,
    "snapshot_expiry": snapshot_expiry,
    "orphan_cleanup": orphan_cleanup,
}
NEEDS_NOW = {"month_end_tag", "orphan_cleanup"}


def main(plan_path):
    with open(plan_path, encoding="utf-8") as handle:
        plan = json.load(handle)
    unknown = [step for step in plan["steps"] if step not in STEPS]
    if unknown:
        raise SystemExit(f"steps this job does not know: {unknown}")
    spark = SparkSession.builder.appName("lakehouse-maintenance").getOrCreate()
    spark.sparkContext.setLogLevel("WARN")
    failed = False
    for table in plan["tables"]:
        quoted(table)
        for step in plan["steps"]:
            if step in plan["skip"].get(table, []):
                emit(table=table, step=step, ok=True, skipped=True)
                continue
            now = datetime.now(timezone.utc)
            try:
                arguments = (spark, table, plan, now) if step in NEEDS_NOW else (spark, table, plan)
                result = STEPS[step](*arguments)
            except Exception as error:  # the type and the first line are the evidence; the next table still runs
                emit(table=table, step=step, ok=False, error=f"{type(error).__name__}: {str(error).splitlines()[0][:300]}")
                failed = True
                break
            emit(table=table, step=step, ok=True, rows=result[:20], count=len(result))
    spark.stop()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
