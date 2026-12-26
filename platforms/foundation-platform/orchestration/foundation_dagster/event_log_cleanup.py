"""The daily cleanup of Dagster's own event log, in this code location: one asset, `dagster/event_log`.

Dagster keeps every event of every run forever and has no setting for it (its `retention` holds ticks only); its guide
(docs.dagster.io, "Cleaning older data from your Dagster database") is a daily SQL job on `event_logs`, and this is that
job with the guide's rules. What goes, and after how many days, is contract dagster.event_log_cleanup, an allow list: a
kind it does not name stays. Beyond the guide: a row goes only once its run ended, a statement deletes one range of ids
(each its own transaction, on the primary key, so the guide's two extra indexes are not needed), the kinds that stay are
counted before and after, and until the contract's `delete` is true a run counts and deletes nothing.

VACUUM (ANALYZE) gives the space back to the table for its next rows; the file does not shrink (VACUUM FULL would lock
every run's writes out).
"""

import datetime
import json

from foundation_dagster import collect_lane

KIND = "event_log_cleanup"
JOB = f"{KIND}_job"
FINISHED = ["SUCCESS", "FAILURE", "CANCELED"]

# Whether a row's kind is on the allow list and old enough. A user log has no event type, only a level, read
# from the text and not as the guide's `event::jsonb`, which fails the statement on a log line that holds \u0000 (quotes
# in a message are escaped, so only the entry's own key matches).
LEVEL = """substring(el.event from '"level": ?([0-9]+)')"""
OLD = f"""CASE WHEN el.dagster_event_type IS NOT NULL
  THEN el.dagster_event_type = ANY(:event_types) AND el.timestamp < :events_before
  ELSE el.timestamp < CASE {LEVEL}
    WHEN '10' THEN CAST(:debug_before AS timestamp)
    WHEN '20' THEN CAST(:info_before AS timestamp)
    WHEN '30' THEN CAST(:warning_before AS timestamp) END END"""
COUNT = f"""SELECT kind, count(*) AS rows, count(*) FILTER (WHERE goes) AS deletable,
  COALESCE(sum(bytes) FILTER (WHERE goes), 0) AS deletable_bytes, sum(bytes) AS bytes
FROM (SELECT COALESCE(el.dagster_event_type, 'log level ' || {LEVEL}, 'log level unknown') AS kind,
        pg_column_size(el.event) AS bytes, COALESCE(r.status = ANY(:finished) AND {OLD}, false) AS goes
      FROM event_logs el LEFT JOIN runs r ON r.run_id = el.run_id WHERE el.id <= :last_id) counted
GROUP BY kind ORDER BY sum(bytes) DESC"""
DELETE = f"""DELETE FROM event_logs el USING runs r
WHERE r.run_id = el.run_id AND r.status = ANY(:finished) AND el.id > :after_id AND el.id <= :through_id AND {OLD}"""
SIZES = """SELECT c.relname AS name, pg_table_size(c.oid) AS table_bytes, pg_indexes_size(c.oid) AS index_bytes
FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE c.relkind = 'r' AND n.nspname = current_schema() ORDER BY pg_total_relation_size(c.oid) DESC LIMIT 10"""


def bounds(settings, now):
    """The statements' parameters: the allow list and the times before which each kind goes (the column holds UTC)."""
    def before(days):
        return now.astimezone(datetime.timezone.utc).replace(tzinfo=None) - datetime.timedelta(days=days)

    logs = settings["log_days"]
    return {"finished": FINISHED, "event_types": settings["event_types"], "events_before": before(settings["event_days"]),
            "debug_before": before(logs["debug"]), "info_before": before(logs["info"]),
            "warning_before": before(logs["warning"])}


def clean(execute, settings, now, say=lambda line: print(json.dumps(line), flush=True)):
    """Counts, and with `delete` deletes, then counts again and vacuums. `execute(sql, parameters)` runs one statement in
    a transaction of its own and answers its rows as mappings, or how many it deleted. Fails when a kind lost another
    number of rows than were counted to go."""
    given = bounds(settings, now)
    [ids] = execute("SELECT COALESCE(min(id), 0) AS first, COALESCE(max(id), 0) AS last FROM event_logs", {})

    def counted():
        return {row["kind"]: {key: int(row[key]) for key in ("rows", "deletable", "deletable_bytes", "bytes")}
                for row in execute(COUNT, {**given, "last_id": ids["last"]})}

    def sizes(when):
        for row in execute(SIZES, {}):
            say({KIND: "size", "when": when, **{key: row[key] for key in ("name", "table_bytes", "index_bytes")}})

    before = counted()
    for kind, row in before.items():
        say({KIND: "kind", "kind": kind, **row})
    sizes("before")
    summary = {"rows": sum(row["rows"] for row in before.values()),
               "deletable": sum(row["deletable"] for row in before.values()),
               "deletable_bytes": sum(row["deletable_bytes"] for row in before.values()), "deleted": 0}
    if settings["delete"] and summary["deletable"]:
        step = settings["ids_per_statement"]
        for after_id in range(ids["first"] - 1, ids["last"], step):
            summary["deleted"] += execute(DELETE, {**given, "after_id": after_id,
                                                   "through_id": min(after_id + step, ids["last"])})
        after = counted()
        wrong = {kind: {"expected": row["rows"] - row["deletable"], "found": after.get(kind, {"rows": 0})["rows"]}
                 for kind, row in before.items()
                 if after.get(kind, {"rows": 0})["rows"] != row["rows"] - row["deletable"]}
        execute("VACUUM (ANALYZE) event_logs", {})
        sizes("after")
        if wrong:
            raise RuntimeError(f"the cleanup deleted another number of rows than it counted: {json.dumps(wrong)}")
    say({KIND: "summary", "delete": settings["delete"], **summary})
    return summary


def executor(conn):
    """`execute` over a connection of the event log's storage, which commits each statement (AUTOCOMMIT, dagster_postgres
    event_log.py), as VACUUM needs."""
    from sqlalchemy import text

    def execute(sql, parameters):
        result = conn.execute(text(sql), parameters)
        return [dict(row) for row in result.mappings()] if result.returns_rows else result.rowcount

    return execute


def run_tags(platform):
    """Its run reads and writes Dagster's own database alone, which every run reaches, so it takes the default run role."""
    size = platform["collect"]["size_classes"][platform["dagster"][KIND]["size"]]
    return {"ecs/cpu": str(size["cpu"]), "ecs/memory": str(size["memory"]), collect_lane.KIND_TAG: KIND}


def definitions(platform=None):
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         MaterializeResult, asset, define_asset_job)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    settings = platform["dagster"][KIND]
    key = AssetKey(["dagster", "event_log"])

    @asset(key=key, group_name=KIND, kinds={"postgres"},
           freshness_policy=instigators.each_beat(settings["beat"]),
           automation_condition=AutomationCondition.cron_tick_passed(*collect_lane.cron_of(settings["beat"])),
           description="Dagster's own event log without the old rows its guide says to delete (contract "
                       "dagster.event_log_cleanup); counts alone until its `delete` is true.")
    def event_log(context):
        with context.instance.event_log_storage.index_connection() as conn:
            return MaterializeResult(metadata=clean(executor(conn), settings,
                                                    datetime.datetime.now(datetime.timezone.utc)))

    tags = run_tags(platform)
    sensor = AutomationConditionSensorDefinition(
        f"{KIND}_automation", target=[key], run_tags=tags, default_status=instigators.job_status(settings),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the event log's cleanup at its beat.")
    job = define_asset_job(JOB, selection=[key], run_tags=tags, description="The event log's cleanup, by hand.")
    return Definitions(assets=[event_log], sensors=[sensor], jobs=[job])
