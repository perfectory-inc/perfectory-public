"""A production check: one declared check of the platform, run in the check task, its result as JSON
lines in the check's log group.

The launcher (infra/aws check.tf) starts the task with this file as its entry point and two arguments, nothing else:
the check's name, one of the contract's checks.names, and its arguments, one JSON object as a string. This file checks
both again, runs the check with the task role's reads (the platform's one reader policy, contract reader) and prints
one JSON line per row, then the verdict `{"check": <name>, "ok": <bool>, "rows": <n>}`. It exits 0 when the check ran,
1 when it could not finish (the verdict says why) and 2 when it was refused. Every line passes through redact
(orchestration/redaction/redact.py), so a credential's shape in a log line a query returns never leaves the task.

The private repository's run reads these lines (its role reads this group alone) into its run summary and
artifact, where a worker reads them with gh.

- aws-describe: the platform cluster's services (desired, running and pending counts, rollout states, task
  definition), and for a service short of its desired count or with a failed rollout its newest events and why its
  newest stopped tasks stopped (each container's exit code and reason), the CloudWatch alarms in ALARM, the latest time each
  database can be restored to (its own automated backups: RDS has no metric of them) and Cost Anomaly Detection's monitors and subscriptions (a subscriber
  by its kind alone). No arguments.
- ecs-events: the account's RunTask calls over the last `hours` (1-24, CloudTrail), newest first, at most `limit`
  (1-200): when, who, its task definition, capacity, subnets and zone, and ECS's refusal. With `task` (a task id): that
  task's times, its zone and capacity, and why it stopped (ECS keeps a stopped task about an hour).
- token-requests: the catalog's Token_POST calls over `hours` (1-168) by caller, then by hour; with `client`, its alone (token_requests.py).
- alarm-history: each alarm that entered ALARM over `days` (1-14) and its times, then the Slack service's counts (alarm_checks.py).
- database-load: each database's load over `hours` (1-168) by login, and its ten heaviest statements (database_load.py).
- alarm-drill: sets one alarm that watches no service to ALARM and waits for its OK, no arguments (alarm_checks.py).
- secret-reads: each secret's last read, then GetSecretValue calls over `hours` (1-6) by role and secret (secret_reads.py).
- log-groups: each log group's retention, size and a day's intake over `days` (1-14), most first (log_groups.py).
- cost: Cost Explorer's unblended cost of the account in USD (W136, the owner asks for it often): the last 30 days by
  service, largest first, then their total; this month to date; Cost Explorer's forecast for the rest of the month and
  the month's end it makes (to date + forecast). The days are UTC, today excluded (Cost Explorer's end is exclusive).
  `days` (1-31, coordinator 2026-12-18: what a day's cost is): then each of the last `days` days, its total and each
  service and usage type of it at DAILY_FLOOR_USD or more, largest first (the usage type names the resource: a Fargate
  vCPU-hour on demand or Spot, an EC2 instance type, a NAT hour, a transfer out).
- rightsizing: the account's Compute Optimizer enrollment, then Compute Optimizer's recommendation for every ECS service
  on Fargate in the Region (contract sizing): its finding and reasons, its performance
  risk, its current task size and scaling, the utilization it read and each recommended size with its monthly saving.
  No arguments.
- dagster-runs: the newest runs from the Dagster webserver's GraphQL (`limit` 1-100, `job`, `lane`, `statuses`,
  `hours` 1-720), with this file's one query text, which holds no mutation: it changes nothing.
- release-read: whether every Dagster webserver holds the code of `image`; every deploy asks (release_read.py).
- launch-run (coordinator 2026-12-18): launches one Dagster run of a lane the contract lets a person start
  (checks.launch.lanes), with `lane`, `sido`, `reason` and `approved` (true adds collect_lane.APPROVED_TAG: a lane Dagster
  holds for its new code runs, and a current table never built gets its first build). A `sido` lane narrows to the 시도
  its run config names (sido_partitions.RunScope) and a `partition` lane, partitioned by 시도, runs that 시도's partition
  (`dagster/partition`): each takes one, two digits. A `partition` lane with an approved cost builds in one run every
  시도 from `sido` to `last_sido`, in the contract's order (collect.sido_partitions). A `whole` lane is small, its run cost approved
  (`max_cost_usd`, `approved`): it takes no 시도 but where its entry says `one_sido` (as a `sido` lane does, so it is
  tried on one before the country), succeeds at most once a day from here under each code version of its
  job (CODE_VERSION_TAG: a new version is built the day it lands; a failed run is retried, checks.launch.whole_per_day)
  and is failed at the time its cost allows (`dagster/max_runtime`). `verify_sido` (a 시도's or one 시군구's digits) asks a by-PNU bake to hold that area's Gold sample to what it serves, baking nothing,
  and the industrial-complex profile export to hold that area's served documents to Gold,
  writing nothing (collect_lane.VERIFY_SIDO_TAG, the served_matches_gold check). A verifying lane checks.launch.lanes
  does not name is launched as a whole run for the January launch check (checks.acceptance: its 시도 alone, at its cost)
  once the acceptance names the owner's approval. `refetch` true downloads again the files the lane's ledger holds
  (refetch.py), for a lane whose command reads that switch alone. `count_only` true asks a board's list alone, for a
  collector of posts: the run says how many it would read, reads none, and does not spend the day. An entry's `tables`
  are the tables of the lane its run builds, and no other of them. An entry's `bakes` true lets a by-PNU bake be started
  whole, as a new generation that is published. An entry's `jobs` (a tile lane's `address` and `manifest`, a versions
  build's `rehearsal`: rehearsal_lane.py) are launched by `job`, the first by default. `job` rollback, of any by-PNU
  bake, moves its manifest back and holds the lane there, or with `to` release lets it publish again, and of the lane that
  switches the edition writes the first edition file or puts the edition before back in service (by_pnu_rollback.py:
  `to`, and `dry_run`, true by default). `job` release, of any lane that writes tables, takes their readers back to the
  edition before the one they read and holds them there (`to` before), or lets them go on (`to` newest):
  table_release.py. `job` prefixes, of any tile
  lane, bakes the one `prefix` it names (checks.launch.prefixes); `prefix` of a by-PNU bake, one 시도, bakes that 시도 of
  a new generation and publishes nothing (collect_lane.BAKE_PREFIXES_TAG). `job` files_job, of a collect lane by provider file,
  receives the one `release` it names (checks.launch.files), no plan before it, or with `last_release` the files its plan
  added from the one to the other, once checks.launch.files.range names their approval. `erase_now` and `ordered_by` name members who left and
  asked not to wait, for privacy_erasure alone (privacy.py run_config). `rows` ({table: [rows before, rows now]}) accepts,
  for this run alone, that those tables of the lane go from the one count to the other, as the alarm of the refused load
  says them: their rows check passes at exactly these counts and refuses any other (collect_lane.ACCEPTED_ROWS_TAG), and
  no other check takes such a word. `past_editions` names the editions older than those the table holds that the run of a
  Silver lane by release sets under them, changing no current row (collect_lane.PAST_EDITIONS_TAG): months (YYYYMM), or
  days (YYYYMMDD) of a lane whose source comes in editions, given to its jobs `editions` and `job` alike. `tables` names what contract_check judges as it stands, writing no row;
  with `questions`, the SELECTs it answers of them (`keep` names the files their answers stay in), and `compare` the two editions of a table it holds key against key, over
  the rows of `where` (contract_check.py); or what table_move takes to AWS Glue's catalog (table_move.py). ECS takes 8,192 characters of a task's overrides, so a question of about 7,000. `close` or `open` names the one thing the closing lane hides from the public or shows again, by the
  columns of silver.public_closing (public_closing.py), and waits for no approval. `rehearse`, `back_to_edition`,
  `back_to_list` or `let_go` is what a person asks of the lane that puts an edition in service (serving_edition.py). A lane whose source comes in editions is launched as the approved plan asks for it: its jobs
  `editions`, `exports` once for each edition the first one listed (`edition`), then `job` (edition_stage), each under the
  entry's cost and counted for the day on its own. Every run carries the reason (OPERATOR_REASON_TAG) and LAUNCHED_BY; a lane already queued
  or going is refused. While the code server is away the launch is asked again for three minutes (AWAY_WAITS). `retry` (a run's id), with its reason alone, runs a failed run of the owner's approved plan once more
  (relaunch): nothing else does, for the plan asks for each lane once (approved_rebuilds.py). Its mutations are a launch
  (LAUNCH_MUTATION; no national run of a 시도 lane), before one of a provider file that file's partition
  (ADD_PARTITION_MUTATION), and that retry (RELAUNCH_MUTATION).
- launch-training (coordinator 2026-12-19: the national training succeeds in one go on 2027-01-02): one Dagster
  backfill of the masked-lot training's three assets, every 시도 (matching.py: each 시도's fit, then each 시도's bands
  under the national weights, then the nation's models), with `reason`; or, with `retry` (a backfill's id), that
  backfill's failed partitions again and what waits on them (FROM_FAILURE), every 시도 done kept. Only an approved
  training (checks.launch.training: its cost and approval) is launched, never beside a training run queued or going
  or a training backfill not done (TRAINING_QUERIES), and `retry` names only a backfill of the training's assets.
  Each run carries the matching role and size (matching.run_tags), the reason, LAUNCHED_BY, one retry (a Spot reclaim)
  and one 시도 run's most time (`dagster/max_runtime`, matching.run_max_seconds). Its mutations
  (TRAINING_MUTATIONS) are those two alone.
- instigators (coordinator 2026-12-18): Dagster's schedules and sensors that can start a run, by their nature, not by a
  list of names: every schedule, and every sensor with a target (a job or an asset selection: the automation sensors).
  A sensor with none (the alarms, an observer, a sweep) starts no run and is never touched. `action` list (the
  default) reads each one's state and its code default; stop stops each one running; start starts each one stopped;
  reset hands each one's state back to its code (instigators.py: what builds data is STOPPED while dagster.automation.paused holds), so
  the commit that lowers the flag alone restarts them all. With `name` the action takes that one alone (owner 2026-12-21:
  a lane the pause holds runs once by its own automation, as a lane by edition must: its editions, each edition's
  export and the commit are three steps its sensors order). Its mutations (INSTIGATOR_MUTATIONS) are those six alone;
  with launch-run's, the only writes of this file.
- lanes-unproven: each lane of the contract never succeeded or not started by a running sensor (lanes_unproven.py).
- code-changed-lanes: the lanes Dagster holds stale for their own new code version, each with a national run's price
  estimated from its longest recent successful run (the owner's January list, 2026-12-17), and the preview of approving
  them all (coordinator 2026-12-19): the loads downstream of them, each lane's runs in Dagster's order, the totals and
  the deployment's sensors and schedules, then the launch check that follows the plan (contract checks.acceptance:
  each verifying lane once for one 시도, priced from its runs that verified it, else at its cost); january_preview.py
  renders it beside the code that will run. Last, the plan's lanes that would be held for an input's current table
  (current_tables.py). No arguments.
- logs-query: the newest lines of one of the reader's log groups (config/reader-log-groups.v1.json, generated from contract reader.reads, by exact name) that
  contain a text (`log_group`, `contains`, `stream`: a text the line's stream name contains, `minutes` 1-43200, the logs' 30 days,
  `limit` 1-1000), by this file's own Logs Insights query: a caller's query could reshape a secret past redact
  (replace, substr, concat), so none is taken.
- metric-stats: one CloudWatch metric's statistics over a window (`namespace`, `metric`, `dimensions`: an object of
  names to values, `stats`: 1-5 of Average, Sum, SampleCount, Minimum, Maximum and pNN, `minutes` 1-44640 (a month, so a
  daily metric reaches back to a month's start), `period` in seconds, a whole number of minutes, the whole window by
  default, at most 1440 periods in the window), by this file's own GetMetricData query; the reader
  policy reads every metric, and a metric holds numbers, never a line.
- asset-checks (SSOT 2, 2026-12-18): the newest evaluations of one check of one declared table's Dagster asset (`table`,
  `check`, `limit` 1-20), or of one collect lane's asset (`lane` in place of `table`: its done check's summary), each with its run, status, time, verdict and metadata (contract_key_unique's sample of
  duplicated keys, say), by this file's one query text: it changes nothing.
- lake-snapshot: one declared table's metadata from the Lakekeeper catalog (`table`, one of the generated declaration's,
  `limit` 1-100 snapshots, `property`: only the snapshots whose summary has it), read as the check task's reader
  principal (contract checks.catalog_principal), which selects every declared table and writes none: the table's
  current snapshot and schema, then its snapshots newest first with their summaries. Nothing reads a row.
- r2-list (W134d): the objects and bytes under one prefix of one of its areas (`prefix`, under an area's prefix,
  config/naming.contract.json; contract checks.r2_list areas: serving first, the default, then Bronze and the tables), grouped by its first `depth` path segments past the prefix
  (1-6, default 2), the `limit` largest groups (1-1000, default 200) and then their total with the objects of each storage class. Its R2 credentials are the
  credential vendor's, through its one read-only alias for the checks (object-read-only on the areas' prefixes, no
  writer); they stay in the task, and a row holds key prefixes, counts and bytes alone.
- load-test: one instance of a load test scenario of config/load-test.contract.json (`scenario`; the
  launcher adds `instance`, `instances`, `start_at` and `run`, its execution's name), run by k6 (the image's, pinned
  in tools/technology-versions.contract.json) on orchestration/load/read-paths.js as execution segment
  instance/instances, from start_at (epoch milliseconds, so every instance starts together). It prints each metric of
  k6's summary, then the instance's verdict: k6's exit, whether the SLO held, the busiest the task's CPU was (a load generator at its ceiling measures
  itself), the files it put under the run's prefix (checks.load.results: the summary, every sample, k6's web dashboard
  report), the Workers whose load-test token it sent (checks.load.load_tokens: those Workers do not count the run as
  visitors, W139b) and the last lines k6 logged. The first instance then prints the database's and the watched
  services' CloudWatch minutes over the run (load-test watch: connections, CPU, tasks). It stops itself once the
  database's free memory is under its alarm's floor (alarms.database), or was not to be read for five minutes. It runs in its own task
  (contract checks.load: a role that only puts those files and reads those tokens, the sign-in apps' parameter and
  CloudWatch's metrics), so it reaches nothing else of the platform's.
"""

import base64
import collections
import datetime
import json
import os
import pathlib
import re
import signal
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

# The shared redaction (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "redaction"))
from redact import redact  # noqa: E402

# The lanes' Lakekeeper client names (parameters, the declaration), the same text the catalog's stack writes.
from foundation_dagster import code_change  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import current_tables  # noqa: E402
from foundation_dagster import january_preview  # noqa: E402
from foundation_dagster import matching  # noqa: E402
from foundation_dagster import alarm_checks, by_pnu_rollback, contract_check, database_load, lanes_unproven, log_groups, privacy, public_closing, refetch, release_read, run_usage, secret_reads, serving_edition, table_move, table_release, token_requests  # noqa: E402

PLATFORM_ROOT = pathlib.Path(__file__).resolve().parents[2]
CONTRACT = PLATFORM_ROOT / "config" / "aws-platform.contract.json"
REFUSED = 2
FAILED = 1
NAME = re.compile(r"^[A-Za-z0-9_.-]{1,128}$")
# A text a log line or its stream's name contains: no quote, backslash or line break, so it stays one string literal.
LITERAL = re.compile(r'^[^"\\\r\n]{1,200}$')
# Dagster 1.13's DagsterRunStatus.
STATUSES = ("QUEUED", "NOT_STARTED", "MANAGED", "STARTING", "STARTED", "SUCCESS", "FAILURE", "CANCELING", "CANCELED")
LANE_TAG = "perfectory-platform/lane"
# The runs query, which every check but launch-run sends: a query, never a mutation.
RUNS_QUERY = """query Runs($filter: RunsFilter, $limit: Int) {
  runsOrError(filter: $filter, limit: $limit) {
    __typename
    ... on Runs { results { runId jobName status startTime endTime tags { key value } } }
    ... on InvalidPipelineRunsFilterError { message }
    ... on PythonError { message }
  }
}"""
# Whether a run recorded its asset: one held for its new code succeeds having asked nothing (lanes.py `held`).
RECORDED_QUERY = """query Recorded($run: ID!) {
  runOrError(runId: $run) {
    __typename
    ... on Run { assetMaterializations { metadataEntries { label ... on TextMetadataEntry { text } } } }
    ... on RunNotFoundError { message }
    ... on PythonError { message }
  }
}"""
QUERY_WAIT_SECONDS = 600
DONE = ("Complete", "Failed", "Cancelled", "Timeout", "Unknown")
LOAD_CONTRACT = PLATFORM_ROOT / "config" / "load-test.contract.json"
READER_LOG_GROUPS = PLATFORM_ROOT / "config" / "reader-log-groups.v1.json"
LOAD_SCRIPTS = PLATFORM_ROOT / "orchestration" / "load"
# Round 1's script, the one a flow without its own (flows.<flow>.script) runs.
LOAD_SCRIPT = LOAD_SCRIPTS / "read-paths.js"
# The areas r2-list reads (contract checks.r2_list.areas, the first its default), as the naming contract spells them.
R2_LIST_PREFIXES = tuple(
    json.loads((PLATFORM_ROOT / "config" / "naming.contract.json").read_text(encoding="utf-8"))["areas"][area]["prefix"]
    for area in json.loads(CONTRACT.read_text(encoding="utf-8"))["checks"]["r2_list"]["areas"])
# The launcher's execution name, which names a load test's results prefix (checks.load.results).
RUN_NAME = re.compile(r"^prod-check-[0-9]{1,20}$")
# How far from now the launcher's start_at may be: its delay is minutes, and a clock this far off is not one to trust.
START_SKEW_SECONDS = 900
# How long a load test goes on with no new value of the database's free memory.
MEMORY_UNREAD_SECONDS = 300
# k6's exit codes (k6 errext/exitcodes): the run ended, a threshold failed, a signal stopped it (the task's SIGTERM,
# passed on: k6 stops gracefully and still writes its summary), the script stopped itself (the budget).
K6_ENDED = {0: "finished", 99: "thresholds crossed", 105: "stopped by a signal", 108: "stopped itself"}
K6_LOG_LINES = 20


class Refused(Exception):
    """A check this file does not run, or arguments it does not take."""


class Unfinished(Exception):
    """A check that started and could not finish."""


class CodeServerAway(Unfinished):
    """The webserver answered and could not reach its code server, so it launched nothing."""


def contract():
    return json.loads(CONTRACT.read_text(encoding="utf-8"))


def bounded(args, key, low, high, default):
    value = args.get(key, default)
    if not isinstance(value, int) or isinstance(value, bool) or not low <= value <= high:
        raise Refused(f"{key} is a whole number from {low} to {high}")
    return value


def named(args, key):
    value = args.get(key)
    if value is not None and (not isinstance(value, str) or not NAME.match(value)):
        raise Refused(f"{key} is a name of letters, digits, _, . and -")
    return value


def troubled(ecs, cluster, service):
    """Why a service is short (aws-apply 2026-12-17: a first rollout that failed said only "No rollback candidate"): its
    newest events, then its newest stopped tasks' reasons, ECS's own words."""
    name = service["serviceName"]
    yield {"service": name, "events": [event["message"] for event in service.get("events", [])[:5]]}
    stopped = ecs.list_tasks(cluster=cluster, serviceName=name, desiredStatus="STOPPED")["taskArns"][:3]
    for task in ecs.describe_tasks(cluster=cluster, tasks=stopped)["tasks"] if stopped else []:
        yield {"service": name, "stopped": task.get("stoppedReason"), "stop_code": task.get("stopCode"),
               "containers": [{"name": c["name"], "exit": c.get("exitCode"), "reason": c.get("reason")} for c in task.get("containers", [])]}


def aws_describe(args, context):
    ecs, cluster = context.client("ecs"), context.env["CHECK_CLUSTER"]
    services = [arn for page in ecs.get_paginator("list_services").paginate(cluster=cluster) for arn in page["serviceArns"]]
    for start in range(0, len(services), 10):
        for service in ecs.describe_services(cluster=cluster, services=services[start:start + 10])["services"]:
            rollouts = [deployment.get("rolloutState") for deployment in service.get("deployments", [])]
            yield {"service": service["serviceName"], "desired": service["desiredCount"], "running": service["runningCount"],
                   "pending": service["pendingCount"], "task_definition": service["taskDefinition"].rsplit("/", 1)[-1],
                   "rollouts": rollouts}
            if service["runningCount"] < service["desiredCount"] or "FAILED" in rollouts:
                yield from troubled(ecs, cluster, service)
    for page in context.client("cloudwatch").get_paginator("describe_alarms").paginate(StateValue="ALARM"):
        for alarm in page.get("MetricAlarms", []) + page.get("CompositeAlarms", []):
            yield {"alarm": alarm["AlarmName"], "since": str(alarm["StateUpdatedTimestamp"]), "reason": alarm.get("StateReason")}
    # Cost Anomaly Detection's monitors and subscriptions (an account has one AWS managed monitor of AWS services): a
    # subscriber's address is a person's, so only its kind.
    ce = context.client("ce")
    for listing, key, row in (("get_anomaly_monitors", "AnomalyMonitors", lambda monitor: {
            "anomaly_monitor": monitor["MonitorArn"], "name": monitor["MonitorName"], "type": monitor["MonitorType"],
            "dimension": monitor.get("MonitorDimension"), "created": monitor.get("CreationDate")}),
                              ("get_anomaly_subscriptions", "AnomalySubscriptions", lambda subscription: {
            "anomaly_subscription": subscription["SubscriptionArn"], "name": subscription["SubscriptionName"],
            "frequency": subscription["Frequency"], "monitors": subscription["MonitorArnList"],
            "subscribers": sorted(subscriber["Type"] for subscriber in subscription["Subscribers"]),
            "threshold": subscription.get("ThresholdExpression") or subscription.get("Threshold")})):
        request = {}
        while True:
            answer = getattr(ce, listing)(**request)
            yield from map(row, answer[key])
            if not answer.get("NextPageToken"):
                break
            request["NextPageToken"] = answer["NextPageToken"]
    for page in context.client("rds").get_paginator("describe_db_instances").paginate():
        for instance in page["DBInstances"]:
            until = instance.get("LatestRestorableTime")
            yield {"database": instance["DBInstanceIdentifier"], "restorable_until": str(until) if until else None,
                   "hours_behind": round((context.now() - until.timestamp()) / 3600, 1) if until else None}


def ecs_events(args, context):
    """RunTask calls from CloudTrail, or one task's start and stop (module docstring)."""
    hours, limit, task = bounded(args, "hours", 1, 24, 24), bounded(args, "limit", 1, 200, 100), named(args, "task")
    if task is not None:
        ecs = context.client("ecs")
        for found in ecs.describe_tasks(cluster=context.env["CHECK_CLUSTER"], tasks=[task])["tasks"]:
            yield {"task": task, **{key: str(found[key]) for key in (
                "createdAt", "pullStartedAt", "pullStoppedAt", "startedAt", "stoppingAt", "stoppedAt") if key in found},
                "status": found.get("lastStatus"), "zone": found.get("availabilityZone"),
                "capacity": found.get("capacityProviderName") or found.get("launchType"),
                "stop_code": found.get("stopCode"), "stopped": found.get("stoppedReason")}
        return
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    pages = context.client("cloudtrail").get_paginator("lookup_events").paginate(
        LookupAttributes=[{"AttributeKey": "EventName", "AttributeValue": "RunTask"}],
        StartTime=end - datetime.timedelta(hours=hours), EndTime=end)
    rows = 0
    for page in pages:
        for event in page["Events"]:
            record = json.loads(event["CloudTrailEvent"])
            request, response = record.get("requestParameters") or {}, record.get("responseElements") or {}
            network = (request.get("networkConfiguration") or {}).get("awsvpcConfiguration") or {}
            yield {"at": str(event["EventTime"]), "started_by": request.get("startedBy"),
                   "task_definition": str(request.get("taskDefinition", "")).rsplit("/", 1)[-1],
                   "capacity": [each.get("capacityProvider") for each in request.get("capacityProviderStrategy") or []]
                   or request.get("launchType"),
                   "subnets": network.get("subnets"),
                   "zones": [placed.get("availabilityZone") for placed in response.get("tasks") or []],
                   "error": record.get("errorCode"), "message": record.get("errorMessage"),
                   "failures": [failure.get("reason") for failure in response.get("failures") or []]}
            rows += 1
            if rows >= limit:
                return


# The least a day's service and usage type is printed at (coordinator 2026-12-21: every line of 0.05 USD a day or more).
DAILY_FLOOR_USD = 0.05


def cost(args, context):
    """The account's unblended cost in USD: 30 days by service, the month to date, the month's forecast, and with `days`
    each day by service and usage type (module docstring)."""
    days = bounded(args, "days", 1, 31, 1) if "days" in args else 0
    ce = context.client("ce")
    today = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc).date()
    since = today - datetime.timedelta(days=30)
    month = today.replace(day=1)
    following = (month + datetime.timedelta(days=32)).replace(day=1)

    def usage(start, group, granularity="MONTHLY", keys=("SERVICE",)):
        """{(bucket start, *group keys) or (bucket start, "total"): USD} over Cost Explorer's buckets of [start, today),
        every page."""
        request = {"TimePeriod": {"Start": start.isoformat(), "End": today.isoformat()}, "Granularity": granularity,
                   "Metrics": ["UnblendedCost"]}
        if group:
            request["GroupBy"] = [{"Type": "DIMENSION", "Key": key} for key in keys]
        sums = {}
        while True:
            answer = ce.get_cost_and_usage(**request)
            for bucket in answer["ResultsByTime"]:
                day = bucket.get("TimePeriod", {}).get("Start")
                cells = ([(tuple(item["Keys"]), item["Metrics"]) for item in bucket.get("Groups", [])] if group
                         else [(("total",), bucket["Total"])])
                for key, metrics in cells:
                    sums[(day, *key)] = sums.get((day, *key), 0.0) + float(metrics["UnblendedCost"]["Amount"])
            if not answer.get("NextPageToken"):
                return sums
            request["NextPageToken"] = answer["NextPageToken"]

    services = {}
    for (_, service), usd in usage(since, group=True).items():
        services[service] = services.get(service, 0.0) + usd
    for service, usd in sorted(services.items(), key=lambda item: -item[1]):
        yield {"service": service, "usd_30d": round(usd, 2)}
    yield {"total_30d_usd": round(sum(services.values()), 2), "from": since.isoformat(), "to": today.isoformat()}
    # On the 1st the month has no day before today: nothing to date.
    to_date = sum(usage(month, group=False).values()) if today > month else 0.0
    yield {"month_to_date_usd": round(to_date, 2), "from": month.isoformat(), "to": today.isoformat()}
    # DAILY: a MONTHLY forecast starts at the month's 1st whatever Start says, so it holds the month to date already.
    forecast = ce.get_cost_forecast(TimePeriod={"Start": today.isoformat(), "End": following.isoformat()},
                                    Metric="UNBLENDED_COST", Granularity="DAILY")
    rest = float(forecast["Total"]["Amount"])
    yield {"forecast_rest_of_month_usd": round(rest, 2), "month_end_usd": round(to_date + rest, 2),
           "to": following.isoformat()}
    if not days:
        return
    cells = usage(today - datetime.timedelta(days=days), group=True, granularity="DAILY", keys=("SERVICE", "USAGE_TYPE"))
    for day in sorted({day for day, _, _ in cells}):
        here = {(service, kind): usd for (at, service, kind), usd in cells.items() if at == day}
        yield {"day": day, "total_usd": round(sum(here.values()), 2)}
        for (service, kind), usd in sorted(here.items(), key=lambda item: -item[1]):
            if usd >= DAILY_FLOOR_USD:
                yield {"day": day, "service": service, "usage_type": kind, "usd": round(usd, 2)}


def rightsizing(args, context):
    """The account's Compute Optimizer enrollment, then its recommendation for each ECS service on Fargate."""
    optimizer = context.client("compute-optimizer")
    status = optimizer.get_enrollment_status()
    yield {"enrollment": status["status"], "reason": status.get("statusReason"), "since": str(status.get("lastUpdatedTimestamp"))}
    request = {}
    while True:
        answer = optimizer.get_ecs_service_recommendations(**request)
        for item in answer["ecsServiceRecommendations"]:
            current = item["currentServiceConfiguration"]
            _, cluster, service = item["serviceArn"].rsplit(":", 1)[-1].split("/")
            yield {"service": service, "cluster": cluster, "finding": item.get("finding"), "reasons": item.get("findingReasonCodes", []),
                   "risk": item.get("currentPerformanceRisk"), "cpu": current.get("cpu"), "memory": current.get("memory"),
                   "scaling": current.get("autoScalingConfiguration"), "lookback_days": item.get("lookbackPeriodInDays"),
                   "refreshed": str(item.get("lastRefreshTimestamp")),
                   "utilization": {f"{metric['name']}_{metric['statistic']}".lower(): metric["value"] for metric in item.get("utilizationMetrics", [])},
                   "options": [{"cpu": option.get("cpu"), "memory": option.get("memory"),
                                "monthly_savings_usd": option.get("savingsOpportunity", {}).get("estimatedMonthlySavings", {}).get("value")}
                               for option in item.get("serviceRecommendationOptions", [])]}
        for error in answer.get("errors", []):
            yield {"error": error.get("code"), "message": error.get("message")}
        if not answer.get("nextToken"):
            break
        request["nextToken"] = answer["nextToken"]


def webserver(context):
    """A running webserver task's address."""
    found = release_read.webservers(context)
    if not found:
        raise Unfinished("the Dagster webserver has no running task")
    return found[0]


def release(args, context):
    if not isinstance(args.get("image"), str) or not args["image"]:
        raise Refused("image is the code server's image")
    return release_read.rows(args["image"], context, graphql, Unfinished)


def dagster_runs(args, context):
    limit = bounded(args, "limit", 1, 100, 20)
    hours = bounded(args, "hours", 1, 720, 24)
    statuses = args.get("statuses", [])
    if not isinstance(statuses, list) or not set(statuses) <= set(STATUSES):
        raise Refused(f"statuses is a list of {', '.join(STATUSES)}")
    run_filter = {"updatedAfter": context.now() - hours * 3600}
    if named(args, "job"):
        run_filter["pipelineName"] = args["job"]
    if named(args, "lane"):
        run_filter["tags"] = [{"key": LANE_TAG, "value": args["lane"]}]
    if statuses:
        run_filter["statuses"] = statuses
    for run in runs_of(context, run_filter, limit):
        yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "started": run["startTime"],
               "ended": run["endTime"], "tags": {tag["key"]: tag["value"] for tag in run["tags"]}}


CHECKS_QUERY = """query Checks($key: AssetKeyInput!, $check: String!, $limit: Int!) {
  assetCheckExecutions(assetKey: $key, checkName: $check, limit: $limit) {
    runId status timestamp
    evaluation { success metadataEntries { label
      ... on TextMetadataEntry { text } ... on IntMetadataEntry { intValue }
      ... on FloatMetadataEntry { floatValue } ... on JsonMetadataEntry { jsonString } } }
  }
}"""


def asset_checks(args, context):
    table, lane = args.get("table"), args.get("lane")
    if lane is not None and table is None:
        if lane not in context.contract["collect"]["lanes"]:
            raise Refused("lane is one of the contract's collect lanes (collect.lanes)")
        path = ["collect", lane]
    elif table in collect_lane.lakekeeper_declaration()["tables"] and lane is None:
        path = ["iceberg", *table.split(".", 1)]
    else:
        raise Refused("table is one of the catalog's declared tables (config/lakekeeper-declaration.v1.json), "
                      "or lane one of the contract's collect lanes: one of the two")
    check = named(args, "check")
    if check is None:
        raise Refused("check names one of the table's asset checks")
    limit = bounded(args, "limit", 1, 20, 5)
    data = graphql(context, CHECKS_QUERY, {"key": {"path": path}, "check": check,
                                           "limit": limit})
    executions = data.get("assetCheckExecutions")
    if executions is None:
        raise Unfinished(f"the Dagster webserver answered no executions: {data.get('errors')}")
    for execution in executions:
        evaluation = execution.get("evaluation") or {}
        yield {"run": execution["runId"], "status": execution["status"], "at": execution["timestamp"],
               "passed": evaluation.get("success"),
               "metadata": {entry["label"]: next((entry[field] for field in ("text", "intValue", "floatValue",
                                                                             "jsonString") if field in entry), None)
                            for entry in evaluation.get("metadataEntries") or []}}


def graphql(context, query, variables, url=None):
    """The webserver's answer's `data` to one of this file's texts (LAUNCH_MUTATION and INSTIGATOR_MUTATIONS are the mutations)."""
    body = json.dumps({"query": query, "variables": variables}).encode()
    request = urllib.request.Request(url or webserver(context), data=body, headers={"Content-Type": "application/json"})
    try:
        with context.urlopen(request, timeout=60) as response:
            answer = json.loads(response.read())
    except OSError as error:
        raise Unfinished(f"the Dagster webserver did not answer: {error}") from None
    return answer.get("data") or {"errors": answer.get("errors")}


def asset_nodes(context, query, url):
    """Every asset `query` lists. While the code server is replaced the webserver lists none, without an error: read as
    an answer, that says no lane is owed a build."""
    nodes = graphql(context, query, {}, url).get("assetNodes")
    if not nodes:
        raise Unfinished("the Dagster webserver holds no asset: its code server is away; read again in a few minutes")
    return nodes


def runs_of(context, run_filter, limit, url=None):
    data = graphql(context, RUNS_QUERY, {"filter": run_filter, "limit": limit}, url)
    runs = data.get("runsOrError") or {}
    if runs.get("__typename") != "Runs":
        raise Unfinished(f"the Dagster webserver answered {runs.get('__typename')}: {runs.get('message') or data.get('errors')}")
    return runs["results"]


def facts_of(event):
    return {entry.get("label"): str(entry.get("text", "")) for entry in event.get("metadataEntries") or []}


def has_built(event):
    """Whether the run of a materialization built the table (code_change.BUILT_NOTHING)."""
    return facts_of(event).get("outcome") not in code_change.BUILT_NOTHING


def recorded(context, run_id, url):
    """Whether run `run_id` built any of its tables."""
    run = graphql(context, RECORDED_QUERY, {"run": run_id}, url).get("runOrError") or {}
    if run.get("__typename") != "Run":
        raise Unfinished(f"the Dagster webserver answered {run.get('__typename')} of run {run_id}: {run.get('message')}")
    return any(map(has_built, run["assetMaterializations"]))


# The assets with their own stale causes (Dagster's: CODE is "has a new code version" against the latest materialization)
# and their newest STALE_RECORDS materializations, which say whether that comparison holds (`unsettled`).
STALE_RECORDS = 10
STALE_QUERY = """query Stale {
  assetNodes { assetKey { path } jobNames opVersion dependencyKeys { path } partitionKeys
    staleCauses { key { path } category dependency { path } }
    assetMaterializations(limit: %d) { tags { key value } metadataEntries { label ... on TextMetadataEntry { text } } } }
}""" % STALE_RECORDS
PROBE_LABEL = "perfectory-platform/probe"
# A run of one 시도 of a whole table, and rows no reader reads yet: neither settles the table (alerts.settles).
UNSETTLING_LABELS = ("perfectory-platform/sido", "perfectory-platform/candidate")


# The newest record of each partition of an asset. Dagster answers no stale cause for an asset cut into partitions
# (1.13.27: `staleCauses` is of the whole asset alone), so their own code versions say it.
PARTITIONS_QUERY = """query Partitions($key: AssetKeyInput!) {
  assetNodeOrError(assetKey: $key) { ... on AssetNode { latestMaterializationByPartition {
    tags { key value } metadataEntries { label ... on TextMetadataEntry { text } } } } }
}"""
MOVED, FIRST = "moved", "first build"


def told(event):
    """What a materialization says: (whether its run settled the table, the code version it was built under, whether it
    is a probe that found another result)."""
    facts = facts_of(event)
    settles = has_built(event) and not any(label in facts for label in UNSETTLING_LABELS)
    under = {tag["key"]: tag["value"] for tag in event.get("tags") or []}.get("dagster/code_version")
    return settles, under, facts.get(PROBE_LABEL, "").startswith("differs")


def unsettled(node):
    """What the asset's own records say it owes that Dagster's stale causes hide: MOVED, FIRST (it was never built), or
    "". Dagster takes the newest materialization's code version as the asset's, also one of a run that settled nothing
    (alerts.settles) or a probe that found another result. The newest record that settled says what the table was built
    under; when none of a full page did, it counts as moved."""
    events = node.get("assetMaterializations") or []
    left_unread = False
    for place, event in enumerate(events):
        settles, built, differs = told(event)
        if place == 0 and differs:
            return MOVED
        if settles:
            return MOVED if place > 0 and built != node.get("opVersion") else ""
        left_unread |= any(entry.get("text") == code_change.NOT_REBUILT for entry in event.get("metadataEntries") or [])
    return MOVED if left_unread or len(events) == STALE_RECORDS else FIRST


def unsettled_partitions(node, newest):
    """`unsettled` of an asset cut into partitions, `newest` each one's newest record or None: it owes a build unless
    every partition's settled it under the code it has now. What a page cannot say (an older one settled) counts as moved."""
    if not any(newest):
        return MOVED if node.get("assetMaterializations") else FIRST
    said = [told(event) for event in newest if event]
    whole = len(said) == len(newest) and all(settles and built == node.get("opVersion") and not differs
                                             for settles, built, differs in said)
    return "" if whole else MOVED


# The lane's successful runs a national run's price is read from: the longest of them, as most runs of a held lane
# hold and end in seconds (2026-12-19: silver_refresh_land_use_plan priced 0.00 USD from a held run, its national
# load took 387 minutes).
PRICED_RUNS = 30
# The memory each run's command peaked at (collect_lane.memory_facts), over the asset's latest PRICED_RUNS
# materializations: the size a lane needs is read from its runs, a held run's few MiB beside the national one's.
PEAK_QUERY = """query Peak($key: AssetKeyInput!, $limit: Int!) {
  assetNodeOrError(assetKey: $key) { ... on AssetNode { assetMaterializations(limit: $limit) {
    metadataEntries { label ... on IntMetadataEntry { intValue } ... on FloatMetadataEntry { floatValue } } } } }
}"""

def usage(context, paths, url):
    """What the latest materializations of the assets at `paths` record their command used: seconds, peak, CPU seconds."""
    used = []
    for path in paths:
        node = graphql(context, PEAK_QUERY, {"key": {"path": path}, "limit": PRICED_RUNS}, url).get("assetNodeOrError") or {}
        for event in node.get("assetMaterializations") or []:
            facts = {entry.get("label"): entry.get("intValue", entry.get("floatValue")) for entry in event.get("metadataEntries") or []}
            if facts.get("peak_rss_mib") is not None:
                used.append((facts.get("seconds") or 0.0, facts["peak_rss_mib"], facts.get("cpu_seconds")))
    return used


def lane_price(context, lane_id, assets, url, partitions=1, one_run=False):
    """A lane's national run priced from the longest of its recent successful runs (PRICED_RUNS) at its size class, and
    at the size its runs' peak memory needs (`fits`). A lane cut into `partitions` 시도 has national runs (every 시도's, or
    no partition's tag) and runs of one 시도; one of some of them prices nothing. Its `one_run` of every 시도 is its longest
    national run, else its longest of one 시도, which read the nation too; a run a 시도 is that national run over the 시도,
    else its median run of one (`per_sido` says which)."""
    price, classes = context.contract["checks"]["code_changed"], context.contract["collect"]["size_classes"]
    lane = context.contract["collect"]["lanes"][lane_id]
    size_name, own_task = lane["size"], collect_lane.task_of(lane)
    runs = runs_of(context, {"tags": [{"key": LANE_TAG, "value": lane_id}], "statuses": ["SUCCESS"]}, PRICED_RUNS, url)
    national, single, every = [], [], collect_lane.every_sido(context.contract)
    for run in runs:
        if run.get("endTime") and run.get("startTime") is not None:
            tags = {tag["key"]: tag["value"] for tag in run.get("tags") or []}
            if tags.keys().isdisjoint(PARTITION_RANGE_TAGS) or every.items() <= tags.items():
                (single if PARTITION_TAG in tags else national).append((run["endTime"] - run["startTime"]) / 3600)
    basis = {}
    if partitions == 1:
        hours = max(national + single, default=None)
    elif national:
        hours = max(national)
        if not one_run:
            hours, basis = hours / partitions, {"per_sido": f"national run / {partitions}"}
    elif single and one_run:
        hours, basis = max(single), {"per_sido": f"longest of {len(single)} 시도 runs"}
    elif single:
        hours, basis = sorted(single)[len(single) // 2], {"per_sido": f"median of {len(single)} 시도 runs"}
    else:
        hours = None
    # A lane whose work runs in a task of its own has that task's size, no class (hours None: `fits` is read from none).
    sizes = {name: run_usage.hourly_usd(size, price) for name, size in classes.items()}
    return {"longest_run_hours": None if hours is None else round(hours, 2), "size": size_name,
            **{part: (own_task or classes[size_name])[part] for part in ("cpu", "memory")},
            "usd_estimate": None if hours is None else round(hours * collect_lane.hourly_usd(context.contract, lane_id), 2),
            **january_preview.fit(classes, size_name, None if own_task else hours, sizes,
                                  usage(context, [a.split("/") for a in assets], url)), **basis}


def code_changed_lanes(args, context):
    """The January list (owner 2026-12-17): each lane whose assets Dagster holds stale for their own new code version
    (code_change.held keeps such a load from running without the owner's approval), with the price of a national run
    (lane_price), each whose newest record settled nothing of its new code version (`unsettled`), and each load never
    built (`first_build`, the tables of it: its first run reads as much as a rebuild). Then the preview of approving them all (january_preview.py, coordinator 2026-12-19): each load
    downstream of one, priced the same way (`downstream_of`), every lane's step and runs in Dagster's order (`plan`), the
    plan's totals on the summary, and the deployment's sensors and schedules with their states (`instigators`)."""
    lanes = context.contract["collect"]["lanes"]
    url = webserver(context)
    nodes = asset_nodes(context, STALE_QUERY, url)
    # What starts a lane is its job's definition (collect_lane.contract fills it in; the contract does not state it).
    declared = collect_lane.contract()["collect"]["lanes"]
    changed, first, assets_of, partitions = {}, {}, {}, {}
    for node in nodes:
        path = node["assetKey"]["path"]
        for lane in january_preview.lanes_of(node, lanes):
            assets_of.setdefault(lane, set()).add("/".join(path))
            partitions[lane] = max(partitions.get(lane, 1), len(node.get("partitionKeys") or []))
        held = [lane for lane in january_preview.lanes_of(node, lanes) if code_change.rebuilds(declared[lane])]
        owes = unsettled(node)
        if node.get("partitionKeys") and held:
            answer = graphql(context, PARTITIONS_QUERY, {"key": {"path": path}}, url).get("assetNodeOrError") or {}
            newest = answer.get("latestMaterializationByPartition") or []
            # A prefix a map already built gains is a day's input (lanes.tile_hold).
            tiles = all("tiles" in declared[lane] for lane in held)
            owes = unsettled_partitions(node, [event for event in newest if event] or newest if tiles else newest)
        if any(cause["category"] == "CODE" and cause["dependency"] is None and cause["key"]["path"] == path
               for cause in node.get("staleCauses") or []):
            owes = MOVED
        # An asset without a code version (an observation) is built by no code, and only a load waits for its first build.
        for lane in (held if owes == FIRST and node.get("opVersion") else
                     january_preview.lanes_of(node, lanes) if owes == MOVED else []):
            changed.setdefault(lane, []).append((path, node.get("opVersion")))
            if owes == FIRST:
                first.setdefault(lane, set()).add("/".join(path))
    # How often the plan starts each: a lane cut into 시도 once, or once a 시도 (approved_rebuilds.py).
    one_run = collect_lane.in_one_run(context.contract, {lane: declared[lane] for lane in partitions})
    starts = {lane: 1 if lane in one_run else parts for lane, parts in partitions.items()}
    rows = {}
    for lane_id, nodes_of in sorted(changed.items()):
        assets = sorted({"/".join(path) for path, _ in nodes_of})
        unbuilt = first.get(lane_id, set())
        # The code version an approval names (checks.code_changed.approved): the one code_change.awaited holds the lane at.
        version = code_change.awaited([(version, None if "/".join(path) in unbuilt else "") for path, version in nodes_of])
        rows[lane_id] = {"lane": lane_id, "assets": assets, "version": version,
                         **({"first_build": sorted(unbuilt)} if unbuilt else {}),
                         **lane_price(context, lane_id, assets, url, partitions.get(lane_id, 1), lane_id in one_run)}
    upstream = january_preview.lane_graph(nodes, lanes)
    # A tile lane's inputs are observed, and a lane by edition's are its editions': the assets of its job name neither,
    # the contract does (approved_rebuilds.py's edges).
    upstream |= {lane_id: set(collect_lane.producers(lane_id)) for lane_id, lane in lanes.items()
                 if "tiles" in lane or collect_lane.by_edition(lane)}
    loads = {lane_id for lane_id, lane in declared.items() if collect_lane.started_by_inputs(lane)}
    below = january_preview.downstream(set(changed) & loads, upstream, loads)
    for lane_id in sorted(below):
        assets = sorted(assets_of.get(lane_id, ()))
        rows[lane_id] = {"lane": lane_id, "assets": assets, "version": None,
                         "downstream_of": sorted(upstream.get(lane_id, set()) & (below | set(changed))),
                         **lane_price(context, lane_id, assets, url, partitions.get(lane_id, 1), lane_id in one_run)}
    january_preview.estimate(rows, lanes, {lane_id: collect_lane.hourly_usd(context.contract, lane_id) for lane_id in rows})
    # A lane's runs take turns (one run of a lane at a time: its op's pool), so its 시도 add up on the chain.
    steps, hours = january_preview.plan(set(changed), upstream, loads, {
        lane_id: row["longest_run_hours"] and row["longest_run_hours"] * starts.get(lane_id, 1)
        for lane_id, row in rows.items()})
    totals = {"usd": 0.0, "usd_at_fits": 0.0, "runs": 0}
    for lane_id, row in sorted(rows.items()):
        if lane_id in steps:
            runs = starts.get(lane_id, 1)
            row["plan"] = {"step": steps[lane_id], "runs": runs}
            totals["runs"] += runs
            totals["usd"] += runs * (row["usd_estimate"] or 0.0)
            totals["usd_at_fits"] += runs * (row["usd_at_fits"] or row["usd_estimate"] or 0.0)
        yield row
    priced = [row for lane_id, row in rows.items() if lane_id in changed]
    yield {"lanes": len(changed), "total_usd_estimate": round(sum(row["usd_estimate"] or 0.0 for row in priced), 2),
           "unpriced": sorted(row["lane"] for row in priced if row["usd_estimate"] is None),
           "plan": {"runs": totals["runs"], "usd": round(totals["usd"], 2),
                    "usd_at_fits": round(totals["usd_at_fits"], 2), "hours": hours,
                    "unpriced": sorted(lane_id for lane_id in steps if rows[lane_id]["usd_estimate"] is None),
                    "beat": sorted(set(changed) - loads)}}
    yield {"instigators": [{"kind": kind, "name": name, "status": status, "default": default, "runs": runs}
                           for kind, name, _, _, status, default, runs in
                           sorted(instigator_states(context, url), key=lambda state: state[:2])]}
    yield {"acceptance": acceptance_plan(context, url)}
    yield {"current_tables": current_tables.check(catalog_tables(context, missing_ok=True), set(steps), upstream)}


def acceptance_plan(context, url):
    """The January launch check (contract checks.acceptance, coordinator 2026-12-19), after every lane of the plan has
    ended: each lane whose command verifies, run once for the acceptance's 시도, priced from its longest successful run
    that verified that 시도, else at the cost each such run is held to, its hours then the time that cost allows
    (`measured` false). The lanes are different jobs, so they run side by side: the hours are the longest one's."""
    acceptance = context.contract["checks"]["acceptance"]
    rows = []
    for lane_id, lane in sorted(context.contract["collect"]["lanes"].items()):
        if lane.get("command") not in collect_lane.VERIFYING_COMMANDS:
            continue
        runs = runs_of(context, {"tags": [{"key": LANE_TAG, "value": lane_id},
                                          {"key": collect_lane.VERIFY_SIDO_TAG, "value": acceptance["sido"]}],
                                 "statuses": ["SUCCESS"]}, PRICED_RUNS, url)
        spans = [(run["endTime"] - run["startTime"]) / 3600 for run in runs
                 if run.get("endTime") and run.get("startTime") is not None]
        if spans:
            hours, usd = round(max(spans), 2), round(max(spans) * collect_lane.hourly_usd(context.contract, lane_id), 2)
        else:
            hours = round(collect_lane.run_seconds(context.contract, lane_id, acceptance["max_cost_usd"]) / 3600, 2)
            usd = acceptance["max_cost_usd"]
        rows.append({"lane": lane_id, "command": lane["command"], "size": lane["size"], "hours": hours, "usd": usd,
                     "measured": bool(spans)})
    return {"sido": acceptance["sido"], "approved": bool(acceptance.get("approved")), "lanes": rows,
            "usd": round(sum(row["usd"] for row in rows), 2), "hours": max((row["hours"] for row in rows), default=0.0)}


# The code location and repository that hold each job (launchRun's selector names them), and each job's run tags: a
# launch through GraphQL merges the job's `tags` alone, not its `run_tags` (dagster_graphql run_lifecycle), and a lane's
# run tags hold its task role and size (collect_lane.run_tags). Launched without them, the 2026-12-18 shadow ran as the
# default role and could not ask for its R2 credentials.
JOBS_QUERY = """query Jobs {
  repositoriesOrError {
    __typename
    ... on RepositoryConnection { nodes { name location { name } jobs { name runTags { key value } }
      assetNodes { jobNames opVersion } } }
    ... on PythonError { message }
  }
}"""
# launch-run's mutations: the run of one job with the given tags, a run once more, and before a launch the partition of one
# provider file, which a plan would have added with every other file it lists.
LAUNCHED = """ {
    __typename
    ... on LaunchRunSuccess { run { runId jobName status } }
    ... on RunConfigValidationInvalid { errors { message } }
    ... on PipelineNotFoundError { message }
    ... on RunConflict { message }
    ... on UnauthorizedError { message }
    ... on InvalidSubsetError { message }
    ... on PresetNotFoundError { message }
    ... on ConflictingExecutionParamsError { message }
    ... on PythonError { message }
  }
}"""
LAUNCH_MUTATION = "mutation Launch($params: ExecutionParams!) {\n  launchRun(executionParams: $params)" + LAUNCHED
RELAUNCH_MUTATION = "mutation Relaunch($params: ReexecutionParams!) {\n  launchRunReexecution(reexecutionParams: $params)" + LAUNCHED
ADD_PARTITION_MUTATION = """mutation Add($repository: RepositorySelector!, $set: String!, $partition: String!) {
  addDynamicPartition(repositorySelector: $repository, partitionsDefName: $set, partitionKey: $partition) {
    __typename
    ... on UnauthorizedError { message }
    ... on PythonError { message }
  }
}"""
RUN_ID = re.compile(r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$")
SIDO = re.compile(r"^[0-9]{2}$")
# What a verifying run takes: a 시도, or one 시군구 of it.
VERIFY_AREA = re.compile(r"^[0-9]{2}([0-9]{3})?$")
# A tile lane's job that bakes one prefix (tile_lane.py), and its prefixes: a 시도, a zoning layer, or `all`.
PREFIXES = "prefixes"
TILE_PREFIX = re.compile(r"^[A-Za-z0-9]{2,4}$")
# A collect lane's job of provider files (lanes.files_definitions), and a release as the collect engine names one: its
# number and, unless the provider never uses a number again, the day it was uploaded.
FILES = "files_job"
MONTH, DAY = re.compile(r"\d{6}\Z"), re.compile(r"\d{8}\Z")
RELEASE = re.compile(r"^[0-9A-Za-z]{4,40}(-[0-9]{1,8}-[0-9]{8})?$")
# Why a person launched the run (launch-run's `reason`), on the run; and that launch-run launched it.
OPERATOR_REASON_TAG = "perfectory-platform/operator-reason"
LAUNCHED_BY = collect_lane.LAUNCHED_BY
# The code version of the job a run built (its assets' Dagster code versions): the day's limit on a whole lane counts the
# runs of one version, so a new version is built the day it lands and the same one not twice.
CODE_VERSION_TAG = "perfectory-platform/code-version"
# Dagster's tag of the partition a run builds (dagster._core.storage.tags.PARTITION_NAME_TAG); this file imports no dagster.
PARTITION_TAG = "dagster/partition"
PARTITION_RANGE_TAGS = collect_lane.PARTITION_RANGE_TAGS
GOING = ["QUEUED", "NOT_STARTED", "STARTING", "STARTED"]
FAILED_STATUSES = ("FAILURE", "CANCELED")
DAY_SECONDS = 86400
COUNTS = {"key": collect_lane.COUNT_ONLY_TAG, "value": "1"}  # the tag of a run that counts posts and reads none


def whole_run_seconds(lane, entry, platform):
    """How long a whole lane's run may run for its approved cost (collect_lane.run_seconds), so Dagster's run monitoring
    (`dagster/max_runtime`) fails it before it costs more."""
    return collect_lane.run_seconds(platform, lane, entry["max_cost_usd"])


def acceptance_entry(lane, args, context):
    """The launch entry of the January launch check (contract checks.acceptance) for a lane checks.launch.lanes does not
    name: a whole run of a lane whose command verifies, for the acceptance's 시도 alone and at its cost, once the
    acceptance names the owner's approval; else None."""
    acceptance = context.contract["checks"]["acceptance"]
    lanes = context.contract["collect"]["lanes"]
    if (lane in lanes and lanes[lane].get("command") in collect_lane.VERIFYING_COMMANDS and acceptance.get("approved")
            and args.get("verify_sido") == acceptance["sido"]):
        return {"scope": "whole", "max_cost_usd": acceptance["max_cost_usd"]}
    return None


def prefix_entry(lane, args, platform):
    """The launch entry of one prefix of a tile lane or one 시도 of a by-PNU bake (contract checks.launch.prefixes), or
    None for any other launch."""
    if "prefix" in args and platform["collect"]["lanes"].get(lane, {}).get("command") == collect_lane.BAKE_COMMAND:
        if not isinstance(args["prefix"], str) or not SIDO.match(args["prefix"]) or not set(args) <= {"lane", "prefix", "reason"}:
            raise Refused("a bake takes lane, prefix (one 시도's two digits) and reason")
        return {"scope": "bake_prefix", "max_cost_usd": platform["checks"]["launch"][PREFIXES]["max_cost_usd"]}
    if args.get("job") != PREFIXES or "tiles" not in platform["collect"]["lanes"].get(lane, {}):
        if "prefix" in args:
            raise Refused(f"prefix is a tile lane's (job {PREFIXES}) or a by-PNU bake's")
        return None
    if not isinstance(args.get("prefix"), str) or not TILE_PREFIX.match(args["prefix"]):
        raise Refused("prefix is one of the lane's: a 시도's two digits, a zoning layer's four characters, or all")
    if not set(args) <= {"lane", "job", "prefix", "reason"}:
        raise Refused(f"job {PREFIXES} takes lane, prefix and reason")
    return {"scope": "prefix", "jobs": [PREFIXES], "max_cost_usd": platform["checks"]["launch"][PREFIXES]["max_cost_usd"]}


def file_entry(lane, args, platform):
    """The launch entry of one provider file of a collect lane (contract checks.launch.files), or None for any other
    launch."""
    launch = platform["checks"]["launch"]["files"]
    if args.get("job") != FILES or lane not in launch["lanes"]:
        if "release" in args or "last_release" in args:
            raise Refused(f"release is of {launch['lanes']} (job {FILES})")
        return None
    if not isinstance(args.get("release"), str) or not RELEASE.match(args["release"]):
        raise Refused("release is one provider file's: its number and the day it was uploaded")
    if not set(args) <= {"lane", "job", "release", "last_release", "reason"}:
        raise Refused(f"job {FILES} takes lane, release, last_release and reason")
    if "last_release" not in args:
        return {"scope": "file", "jobs": [FILES], "max_cost_usd": launch["max_cost_usd"]}
    if not isinstance(args["last_release"], str) or not RELEASE.match(args["last_release"]):
        raise Refused("last_release is the last provider file's, as release is the first's")
    if not launch["range"].get("approved"):
        raise Refused("receiving a plan's files waits for its approval (contract checks.launch.files.range)")
    return {"scope": "files", "jobs": [FILES], "max_cost_usd": launch["range"]["max_cost_usd"]}


def accepted_counts(args, lane):
    """launch-run's `rows`: {table: [rows before, rows now]} of tables the lane's contract step judges; {} without it."""
    if "rows" not in args:
        return {}
    rows, collector = args["rows"], collect_lane.contract()["collect"]["lanes"].get(lane)
    judged = collect_lane.judged_tables(lane, collector) if collector else []
    if not isinstance(rows, dict) or not rows or not set(rows) <= set(judged) or not all(
            isinstance(counts, list) and len(counts) == 2
            and all(isinstance(count, int) and not isinstance(count, bool) and count >= 0 for count in counts)
            for counts in rows.values()):
        raise Refused(f"rows is {{table: [rows before, rows now]}} of the tables {lane} is judged on: {judged}")
    return rows


def past_editions(lane, args, collector):
    """launch-run's `past_editions`: the older editions the run sets under those its table holds; [] without it."""
    if "past_editions" not in args:
        return []
    named, days = args["past_editions"], collect_lane.by_edition(collector)
    if collector.get("command") != "run-silver-refresh" or args.get("job") == collect_lane.EXPORTS:
        raise Refused(f"past_editions is for a Silver lane by release, and not for its exports: {lane}")
    if not isinstance(named, list) or not named or not all(
            isinstance(each, str) and (DAY if days else MONTH).match(each) for each in named):
        raise Refused(f"past_editions is a list of {'days (YYYYMMDD)' if days else 'months (YYYYMM)'}")
    return named


def edition_stage(lane, args, collector):
    """The jobs of a launched lane whose source comes in editions, and the edition of its exports' one run: the approved
    plan's three (approved_rebuilds.stages), each named, for a lane's own job alone commits what the two before left.
    ([], None) for any other lane."""
    if not collect_lane.by_edition(collector):
        if "edition" in args:
            raise Refused(f"edition is for a lane that comes in editions; {lane} does not")
        return [], None
    jobs = [collect_lane.EDITIONS, collect_lane.EXPORTS, "job"]
    if args.get("job") not in jobs:
        raise Refused(f"{lane} comes in editions: launch its jobs one after another, {' then '.join(jobs)} (job), and "
                      "exports once for each edition the first one listed (edition)")
    edition = args.get("edition")
    if (args["job"] == collect_lane.EXPORTS) != (isinstance(edition, str) and bool(collect_lane.EDITION.match(edition))) \
            or args["job"] != collect_lane.EXPORTS and "edition" in args:
        raise Refused(f"edition, named as the editions run listed it, goes with job {collect_lane.EXPORTS}, and only with it")
    return jobs, edition


def job_now(context, job, url):
    """The one repository that holds `job`, and the run tags its definition gives a run now."""
    data = graphql(context, JOBS_QUERY, {}, url)
    repositories = (data.get("repositoriesOrError") or {}).get("nodes")
    if repositories is None:
        raise Unfinished(f"the Dagster webserver did not list its repositories: {data}")
    if not repositories:
        raise CodeServerAway("the Dagster webserver lists no repository: its code server is away")
    holding = [repo for repo in repositories if any(found["name"] == job for found in repo["jobs"])]
    if len(holding) != 1:
        raise Unfinished(f"{len(holding)} repositories hold {job}, not one")
    found = next(each for each in holding[0]["jobs"] if each["name"] == job)
    tags = {tag["key"]: tag["value"] for tag in found.get("runTags") or []}
    if not tags:
        raise Unfinished(f"Dagster lists no run tags of {job}: its run would take the default role")
    return holding[0], tags


# What Dagster says of a code server that is gone or not back yet. It asks that server for the run's plan before it records
# the run, so such an answer launched nothing.
CODE_SERVER_AWAY = re.compile("user code server|Failure loading |is still loading", re.IGNORECASE)
# AWS takes the code server's Spot task back several times a day, and the next one answers in about two minutes.
AWAY_WAITS = (15,) * 12


def launched(answer, job):
    """The run a launch's or a retry's `answer` names."""
    if answer.get("__typename") != "LaunchRunSuccess":
        away = answer.get("__typename") == "PythonError" and CODE_SERVER_AWAY.search(answer.get("message") or "")
        raise (CodeServerAway if away else Unfinished)(f"Dagster did not launch {job}: {answer.get('__typename')} "
                         f"{answer.get('message') or answer.get('errors')}")
    return answer["run"]


def reason_of(args):
    """Why the run is launched, as `args` say it."""
    reason = args.get("reason")
    if not isinstance(reason, str) or not LITERAL.match(reason) or not reason.strip():
        raise Refused("reason is why the run is launched, one line of 1-200 characters")
    return reason.strip()


def relaunch(args, context):
    """launch-run's `retry`: a run of the owner's approved plan that failed, once more, under the plan's own tag, so the plan
    goes on when it succeeds (approved_rebuilds.owed). It takes the size and the cost its job has now, which may be what
    was mended, and runs every step: a refused verdict threw away what the run before it built."""
    again = args["retry"]
    if set(args) != {"retry", "reason"} or not isinstance(again, str) or not RUN_ID.match(again):
        raise Refused("retry is the id of a run of the approved plan that failed, given with its reason alone")
    reason = reason_of(args)
    url = webserver(context)
    failed = next(iter(runs_of(context, {"runIds": [again]}, 1, url)), {"status": "unknown to Dagster", "tags": []})
    planned = [tag for tag in failed["tags"] if tag["key"] in (collect_lane.PLAN_TAG, PARTITION_TAG)]
    if failed["status"] not in FAILED_STATUSES or collect_lane.PLAN_TAG not in {tag["key"] for tag in planned}:
        raise Refused(f"{again} is no run of the approved plan that failed (its status: {failed['status']})")
    job = failed["jobName"]
    for found, why in ((runs_of(context, {"pipelineName": job, "statuses": GOING}, 1, url), "already has run"),
                       (runs_of(context, {"tags": planned, "statuses": ["SUCCESS"]}, 1, url), "succeeded for the plan in run")):
        if found:
            raise Refused(f"{job} {why} {found[0]['runId']} {found[0]['status']}")
    _, tags = job_now(context, job, url)
    # A step that failed for good keeps Dagster's own retries off its run (NO_RUN_RETRY); this one has them back.
    tags |= {OPERATOR_REASON_TAG: reason, LAUNCHED_BY["key"]: LAUNCHED_BY["value"]} | dict.fromkeys(collect_lane.NO_RUN_RETRY, "true")
    params = {"parentRunId": again, "strategy": "ALL_STEPS",
              "extraTags": [{"key": key, "value": value} for key, value in sorted(tags.items())]}
    run = launched(graphql(context, RELAUNCH_MUTATION, {"params": params}, url).get("launchRunReexecution") or {}, job)
    yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "retry_of": again, "tags": tags}


def held_to_its_cost(lane, entry, platform):
    """The run tags that hold a run of `lane` to the approved cost of its launch `entry` (every whole lane's, a partition
    lane's when given): a ceiling on its time, and no retry, which would spend it again."""
    return {"dagster/max_runtime": str(whole_run_seconds(lane, entry, platform)), "dagster/max_retries": "0",
            # Nor may Spot take it back: what it wrote stands on its own candidate, so a run nothing retries loses it all.
            # Its ceiling is priced on demand already (collect_lane.hourly_usd).
            collect_lane.RUN_TASK_KWARGS_TAG: json.dumps(
                {"capacityProviderStrategy": platform["ecs"]["long_run_capacity_provider_strategy"]})}


def start(context, holder, job, config, tags, url, **selected):
    """The run of `job`, which the repository `holder` holds (job_now), launched with `config` and `tags`."""
    params = {"selector": {"repositoryLocationName": holder["location"]["name"], "repositoryName": holder["name"],
                           "jobName": job, **selected},
              "runConfigData": config,
              "executionMetadata": {"tags": [{"key": key, "value": value} for key, value in sorted(tags.items())]}}
    return launched(graphql(context, LAUNCH_MUTATION, {"params": params}, url).get("launchRun") or {}, job)


def table_edition(args, context):
    """launch-run's `job` release: which edition of a lane's tables readers read, by a person's word (table_release.py). Its
    run has the tags the lane's own job has now, for that lane's role alone may change its tables; never beside a run of
    the lane, whose end moves the same mark."""
    try:
        config = table_release.run_config(args)
    except ValueError as error:
        raise Refused(str(error)) from None
    lane, reason, url = args["lane"], reason_of(args), webserver(context)
    lanes_own = f"{lane}_job"
    for job in (lanes_own, table_release.JOB):
        going = runs_of(context, {"pipelineName": job, "statuses": GOING}, 1, url)
        if going:
            raise Refused(f"{job} already has run {going[0]['runId']} {going[0]['status']}")
    holder, tags = job_now(context, lanes_own, url)
    tags |= {OPERATOR_REASON_TAG: reason, LAUNCHED_BY["key"]: LAUNCHED_BY["value"]} \
        | held_to_its_cost(lane, context.contract["checks"]["launch"][table_release.RELEASE], context.contract)
    run = start(context, holder, table_release.JOB, config, tags, url)
    yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "tags": tags, "config": config}


def launch_run(args, context):
    """One launch, asked again while the code server is away and for nothing else. Each time it is asked whole, so a run
    that stands after all is the "already has run" of the next one."""
    for wait in AWAY_WAITS:
        try:
            yield from launch_now(args, context)
            return
        except CodeServerAway:
            context.sleep(wait)
    yield from launch_now(args, context)


def launch_now(args, context):
    if "retry" in args:
        yield from relaunch(args, context)
        return
    if args.get("job") == table_release.RELEASE:
        yield from table_edition(args, context)
        return
    launch = context.contract["checks"]["launch"]
    lanes = {**launch["lanes"], **launch["jobs"]}
    lane = args.get("lane")
    back = by_pnu_rollback.launch_entry(lane, args, context.contract) if isinstance(lane, str) else None
    one = prefix_entry(lane, args, context.contract) if isinstance(lane, str) else None
    file = file_entry(lane, args, context.contract) if isinstance(lane, str) else None
    entry = back or one or file or (lanes.get(lane) or acceptance_entry(lane, args, context) if isinstance(lane, str) else None)
    if entry is None:
        raise Refused(f"lane is one of {sorted(lanes)} (contract checks.launch.lanes), or a verifying lane for the "
                      "approved launch check's 시도 (checks.acceptance)")
    if entry["scope"] == "whole" and "sido" in args and not entry.get("one_sido"):
        raise Refused(f"{lane} runs whole (contract checks.launch.lanes): it takes no sido")
    if (entry["scope"] in ("sido", "partition") or entry.get("one_sido") and "sido" in args) \
            and (not isinstance(args.get("sido"), str) or not SIDO.match(args["sido"])):
        raise Refused("sido is one 시도's two digits: a lane that must name one is not launched here for the whole country "
                      "(owner 2026-12-17)")
    last = args.get("last_sido")
    if last is not None:
        codes = context.contract["collect"]["sido_partitions"]["codes"]
        if entry["scope"] != "partition" or "max_cost_usd" not in entry or args["sido"] not in codes \
                or last not in codes[codes.index(args["sido"]) + 1:]:
            raise Refused(f"last_sido is the last 시도 of one run that begins at sido, after it in {codes}, of a lane "
                          "partitioned by 시도 whose run has an approved cost")
    reason = reason_of(args)
    approved = args.get("approved", False)
    if not isinstance(approved, bool):
        raise Refused("approved is true or false")
    verify = args.get("verify_sido")
    if verify is not None and (not isinstance(verify, str) or not VERIFY_AREA.match(verify)):
        raise Refused("verify_sido is one 시도's two digits or one 시군구's five")
    again = args.get("refetch", False)
    if not isinstance(again, bool):
        raise Refused("refetch is true or false")
    count_only = args.get("count_only", False)
    if not isinstance(count_only, bool):
        raise Refused("count_only is true or false")
    collector = context.contract["collect"]["lanes"].get(lane, {})
    rows = accepted_counts(args, lane)
    command = collector.get("command")
    if again and not refetch.reads(collector):
        raise Refused(f"refetch is for a lane that collects the source {refetch.SOURCE}")
    if count_only and command != "collect":
        raise Refused(f"count_only is for a lane that collects posts; {lane} does not collect")
    whole_bake = bool(entry.get("bakes")) and verify is None
    if command == collect_lane.BAKE_COMMAND and verify is None and back is None and one is None and not whole_bake:
        raise Refused(f"{lane} is launched here only to verify a 시도 (verify_sido), which bakes nothing, or to bake one "
                      "(prefix), which publishes nothing: a bake starts by its inputs")
    try:
        back_config = by_pnu_rollback.run_config(lane, args, back is not None) | privacy.run_config(lane, args) \
            | (table_move.run_config(args) if lane == table_move.NAME else contract_check.run_config(lane, args)) \
            | public_closing.run_config(lane, args) | serving_edition.run_config(lane, args)
    except ValueError as error:
        raise Refused(str(error)) from None
    stages, edition = edition_stage(lane, args, collector)
    past = past_editions(lane, args, collector)
    jobs = {name: f"{lane}_{name}" for name in stages or entry.get("jobs", ["job"])}
    job = jobs.get(args.get("job", next(iter(jobs))) if isinstance(args.get("job", ""), str) else None)
    if job is None:
        raise Refused(f"job is one of {list(jobs)}")
    url = webserver(context)
    # Another edition's export is another run: side by side, and each its own of the day.
    one_edition = [{"key": PARTITION_TAG, "value": edition}] if edition else []
    going = runs_of(context, {"pipelineName": job, "statuses": GOING, **({"tags": one_edition} if edition else {})}, 1, url)
    if going:
        raise Refused(f"{job} already has run {going[0]['runId']} {going[0]['status']}")
    holder, tags = job_now(context, job, url)
    version = ",".join(sorted({node["opVersion"] for node in holder.get("assetNodes") or []
                               if job in node["jobNames"] and node.get("opVersion")}))
    if entry["scope"] == "whole" and back is None:  # a rollback follows its dry run the same day
        # Contract checks.launch.whole_per_day: the runs that succeeded under the job's code version spend its day (a
        # job with none: every run that succeeded); those that failed, under any version, are retried, a few. One held
        # for its new code, or that waited for an input, built nothing, so the run after it is the day's first.
        limit = launch["whole_per_day"] | entry.get("per_day", {})
        allowed = limit["rehearsed" if job == f"{lane}_rehearsal" else "succeeded"]  # a rehearsal commits nothing
        today = runs_of(context, {"pipelineName": job, "tags": [LAUNCHED_BY, *one_edition],
                                  "updatedAfter": context.now() - DAY_SECONDS},
                        allowed + limit["failed"] + limit["counted"] + 1, url)
        counts = [run["runId"] for run in today if COUNTS in run["tags"]]
        succeeded = [run["runId"] for run in today if run["status"] == "SUCCESS"
                     and COUNTS not in run["tags"]
                     and (not version or {"key": CODE_VERSION_TAG, "value": version} in run["tags"]
                          and recorded(context, run["runId"], url))]
        failed = [run["runId"] for run in today if run["status"] in FAILED_STATUSES]
        if count_only and len(counts) >= limit["counted"]:
            raise Refused(f"{job} was counted here {len(counts)} times in the last day ({', '.join(counts)}): at most "
                          f"{limit['counted']} counts a day")
        if len(succeeded) >= allowed:
            raise Refused(f"{job} succeeded here in the last day under its code version ({', '.join(succeeded)}): a "
                          f"whole lane {allowed} time(s) a day at most under each")
        if len(failed) >= limit["failed"]:
            raise Refused(f"{job} failed here {len(failed)} times in the last day ({', '.join(failed)}): at most "
                          f"{limit['failed']} failed runs a day; ask the coordinator")
    tags |= {OPERATOR_REASON_TAG: reason, LAUNCHED_BY["key"]: LAUNCHED_BY["value"]}
    if version:
        tags[CODE_VERSION_TAG] = version
    config = back_config
    if entry["scope"] == "sido" or entry.get("one_sido") and "sido" in args:
        config = {"ops": {lane: {"config": {"sido": args["sido"]}}}}
    elif entry["scope"] == "partition" and last is not None:
        tags |= dict(zip(PARTITION_RANGE_TAGS, (args["sido"], last), strict=True))
    elif entry["scope"] == "partition":
        tags[PARTITION_TAG] = args["sido"]
    elif entry["scope"] == "prefix":
        tags[PARTITION_TAG] = args["prefix"]
    elif entry["scope"] == "bake_prefix":
        tags |= {collect_lane.FULL_BAKE_REASON_TAG: reason, collect_lane.BAKE_PREFIXES_TAG: args["prefix"]}
    elif entry["scope"] == "file":
        tags[PARTITION_TAG] = args["release"]
    elif entry["scope"] == "files":
        tags |= dict(zip(PARTITION_RANGE_TAGS, (args["release"], args["last_release"]), strict=True))
    if edition:
        tags[PARTITION_TAG] = edition
    if whole_bake:  # a new generation, never a patch of the packs served now
        tags[collect_lane.FULL_BAKE_REASON_TAG] = reason
    if "max_cost_usd" in entry:
        tags |= held_to_its_cost(lane, entry, context.contract)
    if approved or lane == public_closing.NAME:  # what must close waits for no code version's approval
        tags[collect_lane.APPROVED_TAG] = reason
    if verify is not None:
        tags[collect_lane.VERIFY_SIDO_TAG] = verify
    if again:
        tags[refetch.TAG] = "1"
    if count_only:
        tags[COUNTS["key"]] = COUNTS["value"]
    if past:
        tags[collect_lane.PAST_EDITIONS_TAG] = ",".join(past)
    if rows:
        tags[collect_lane.ACCEPTED_ROWS_TAG] = json.dumps(rows, sort_keys=True)
    if entry["scope"] == "file":
        repository = {"repositoryLocationName": holder["location"]["name"], "repositoryName": holder["name"]}
        added = graphql(context, ADD_PARTITION_MUTATION, {"repository": repository, "set": f"{lane}_files",
                                                          "partition": args["release"]}, url).get("addDynamicPartition") or {}
        if added.get("__typename") not in ("AddDynamicPartitionSuccess", "DuplicateDynamicPartitionError"):
            raise Unfinished(f"Dagster did not add {args['release']}: {added.get('__typename')} {added.get('message')}")
    # Some of a family lane's tables, which its command runs alone (lanes.selected_tables_environment).
    some = {"assetSelection": [{"path": ["iceberg", *table.split(".", 1)]} for table in entry["tables"]]} if "tables" in entry else {}
    run = start(context, holder, job, config, tags, url, **some)
    # What was closed or opened stays in the run and the table, out of this check's output.
    yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "tags": tags,
           **({} if lane == public_closing.NAME else {"config": config})}


# launch-training's two mutations, each with the field it answers in: a backfill of the training's assets, and a
# backfill's failed partitions again.
TRAINING_MUTATIONS = {
    "launch": ("launchPartitionBackfill", """mutation Train($params: LaunchBackfillParams!) {
  launchPartitionBackfill(backfillParams: $params) {
    __typename
    ... on LaunchBackfillSuccess { backfillId }
    ... on PartitionSetNotFoundError { message }
    ... on PartitionKeysNotFoundError { message }
    ... on UnauthorizedError { message }
    ... on PythonError { message }
  }
}"""),
    "retry": ("reexecutePartitionBackfill", """mutation Retry($params: ReexecutionParams!) {
  reexecutePartitionBackfill(reexecutionParams: $params) {
    __typename
    ... on LaunchBackfillSuccess { backfillId }
    ... on UnauthorizedError { message }
    ... on PythonError { message }
  }
}"""),
}
# launch-training's two queries: the backfills not yet done (a requested one has maybe no run yet), and one backfill.
TRAINING_QUERIES = {
    "open": ("partitionBackfillsOrError", """query Open($filters: BulkActionsFilter) {
  partitionBackfillsOrError(filters: $filters, limit: 100) {
    __typename
    ... on PartitionBackfills { results { id status assetSelection { path } } }
    ... on PythonError { message }
  }
}"""),
    "one": ("partitionBackfillOrError", """query One($id: String!) {
  partitionBackfillOrError(backfillId: $id) {
    __typename
    ... on PartitionBackfill { id status assetSelection { path } }
    ... on BackfillNotFoundError { message }
    ... on PythonError { message }
  }
}"""),
}
# A backfill not done: Dagster still launches its runs, or cancels or fails them.
OPEN_BACKFILL = ["REQUESTED", "CANCELING", "FAILING"]
# A Dagster backfill's id (dagster._core.execution.backfill make_new_backfill_id: eight lowercase letters).
BACKFILL_ID = re.compile(r"^[a-z]{8}$")


def training_query(context, name, variables, url):
    field, text = TRAINING_QUERIES[name]
    answer = graphql(context, text, variables, url).get(field) or {}
    if answer.get("__typename") == "PythonError" or not answer:
        raise Unfinished(f"Dagster did not answer {field}: {answer.get('message')}")
    return answer


def is_training(backfill):
    """Whether `backfill` selects the training's assets and nothing else."""
    return sorted(each["path"] for each in backfill.get("assetSelection") or []) == sorted(matching.ASSETS)


def launch_training(args, context):
    if "training" not in context.contract["checks"]["launch"]:
        raise Refused("no training is approved (contract checks.launch.training: its cost and approval)")
    reason = args.get("reason")
    if not isinstance(reason, str) or not LITERAL.match(reason) or not reason.strip():
        raise Refused("reason is why the training is launched, one line of 1-200 characters")
    retry = args.get("retry")
    if retry is not None and (not isinstance(retry, str) or not BACKFILL_ID.match(retry)):
        raise Refused("retry is the id of the training's backfill whose failed partitions run again")
    url = webserver(context)
    going = runs_of(context, {"tags": [{"key": collect_lane.KIND_TAG, "value": matching.KIND}], "statuses": GOING}, 1, url)
    if going:
        raise Refused(f"a training run is already {going[0]['status']} ({going[0]['runId']})")
    open_ = [each for each in training_query(context, "open", {"filters": {"statuses": OPEN_BACKFILL}}, url)["results"]
             if is_training(each)]
    if open_:
        raise Refused(f"the training backfill {open_[0]['id']} is still {open_[0]['status']}")
    if retry is not None:
        # Its runs take the training's role and size: only a backfill of the training's assets is retried here.
        parent = training_query(context, "one", {"id": retry}, url)
        if parent.get("__typename") != "PartitionBackfill" or not is_training(parent):
            raise Refused(f"{retry} is not a backfill of the training's assets ({parent.get('__typename')})")
    tags = {**matching.run_tags(context.contract), OPERATOR_REASON_TAG: reason.strip(),
            LAUNCHED_BY["key"]: LAUNCHED_BY["value"], "dagster/max_runtime": str(context.contract["matching"]["run_max_seconds"]),
            "dagster/max_retries": "1"}
    listed = [{"key": key, "value": value} for key, value in sorted(tags.items())]
    if retry is None:
        field, text = TRAINING_MUTATIONS["launch"]
        params = {"assetSelection": [{"path": path} for path in matching.ASSETS], "allPartitions": True,
                  "tags": listed, "title": "masked-lot training", "description": reason.strip()}
    else:
        field, text = TRAINING_MUTATIONS["retry"]
        params = {"parentRunId": retry, "strategy": "FROM_FAILURE", "extraTags": listed}
    answer = graphql(context, text, {"params": params}, url).get(field) or {}
    if answer.get("__typename") != "LaunchBackfillSuccess":
        raise Unfinished(f"Dagster did not start the training: {answer.get('__typename')} {answer.get('message')}")
    yield {"backfill": answer["backfillId"], "retry_of": retry, "tags": tags}


INSTIGATORS_QUERY = """query Instigators {
  repositoriesOrError {
    __typename
    ... on RepositoryConnection { nodes { name location { name }
      schedules { name defaultStatus scheduleState { id status } }
      sensors { name defaultStatus targets { pipelineName } assetSelection { assetSelectionString } sensorState { id status } } } }
    ... on PythonError { message }
  }
}"""
# The six mutations instigators sends, each with the field it answers in: start, stop or reset one schedule or sensor.
INSTIGATOR_MUTATIONS = {
    ("schedule", "start"): ("startSchedule", """mutation Start($selector: ScheduleSelector!) {
  startSchedule(scheduleSelector: $selector) {
    __typename ... on ScheduleStateResult { scheduleState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message } ... on ScheduleNotFoundError { message }
  }
}"""),
    ("schedule", "stop"): ("stopRunningSchedule", """mutation Stop($id: String!) {
  stopRunningSchedule(id: $id) {
    __typename ... on ScheduleStateResult { scheduleState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message } ... on ScheduleNotFoundError { message }
  }
}"""),
    ("sensor", "start"): ("startSensor", """mutation Start($selector: SensorSelector!) {
  startSensor(sensorSelector: $selector) {
    __typename ... on Sensor { sensorState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message } ... on SensorNotFoundError { message }
  }
}"""),
    ("sensor", "stop"): ("stopSensor", """mutation Stop($id: String!) {
  stopSensor(id: $id) {
    __typename ... on StopSensorMutationResult { instigationState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message }
  }
}"""),
    ("schedule", "reset"): ("resetSchedule", """mutation Reset($selector: ScheduleSelector!) {
  resetSchedule(scheduleSelector: $selector) {
    __typename ... on ScheduleStateResult { scheduleState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message } ... on ScheduleNotFoundError { message }
  }
}"""),
    ("sensor", "reset"): ("resetSensor", """mutation Reset($selector: SensorSelector!) {
  resetSensor(sensorSelector: $selector) {
    __typename ... on Sensor { sensorState { status } } ... on PythonError { message }
    ... on UnauthorizedError { message } ... on SensorNotFoundError { message }
  }
}"""),
}
INSTIGATOR_ACTIONS = ("list", "stop", "start", "reset")


def instigator_states(context, url):
    """(kind, name, its repository selector, its state id, status, code default, whether it can start a run) of each
    schedule and sensor in every repository the webserver holds: every schedule can, a sensor with a target can."""
    answer = graphql(context, INSTIGATORS_QUERY, {}, url).get("repositoriesOrError") or {}
    if not answer.get("nodes"):  # an empty list too: its code server is away (asset_nodes)
        raise Unfinished(f"Dagster did not list its repositories: {answer.get('message') or answer}")
    for node in answer["nodes"]:
        where = {"repositoryLocationName": node["location"]["name"], "repositoryName": node["name"]}
        for schedule in node.get("schedules") or []:
            state = schedule["scheduleState"]
            yield "schedule", schedule["name"], where, state["id"], state["status"], schedule["defaultStatus"], True
        for sensor in node.get("sensors") or []:
            state = sensor["sensorState"]
            yield ("sensor", sensor["name"], where, state["id"], state["status"], sensor["defaultStatus"],
                   bool(sensor.get("targets") or sensor.get("assetSelection")))


def runnable_instigators(context, url):
    """(kind, name, its repository selector, its state id, status, code default) of each instigator that can start a
    run (instigator_states)."""
    return [state[:6] for state in instigator_states(context, url) if state[6]]


def instigators(args, context):
    action = args.get("action", "list")
    if action not in INSTIGATOR_ACTIONS:
        raise Refused(f"action is one of {', '.join(INSTIGATOR_ACTIONS)}")
    only = args.get("name")
    if only is not None and (not isinstance(only, str) or not LITERAL.match(only)):
        raise Refused('name is one instigator\'s name, 1 to 200 characters with no ", \\ or line break')
    url = webserver(context)
    found = runnable_instigators(context, url)
    if only is not None and only not in {each[1] for each in found}:
        raise Refused(f"no schedule or sensor that can start a run is named {only}")
    # Reset takes each one whatever its state: a stored STOPPED reads the same as its code's STOPPED.
    wanted = {"stop": ("RUNNING",), "start": ("STOPPED",), "reset": ("RUNNING", "STOPPED")}.get(action, ())
    for kind, name, where, state_id, status, default in sorted(found, key=lambda each: each[:2]):
        if only is not None and name != only:
            continue
        row = {"kind": kind, "name": name, "status": status, "default": default}
        if status in wanted:
            variables = {"id": state_id} if action == "stop" else {"selector": {**where, f"{kind}Name": name}}
            field, text = INSTIGATOR_MUTATIONS[(kind, action)]
            answer = graphql(context, text, variables, url).get(field) or {}
            state = answer.get("scheduleState") or answer.get("sensorState") or answer.get("instigationState") or {}
            if not state.get("status"):
                raise Unfinished(f"Dagster did not {action} {kind} {name}: {answer.get('__typename')} {answer.get('message')}")
            row["status"] = state["status"]
        yield row


def logs_query_text(contains, stream, limit):
    """The one query logs-query runs: lines that contain the text, newest first."""
    match = f'@message like "{contains}"' + (f' and @logStream like "{stream}"' if stream else "")
    return f"fields @timestamp, @logStream, @message | filter {match} | sort @timestamp desc | limit {limit}"


def logs_query(args, context):
    groups = json.loads(READER_LOG_GROUPS.read_text(encoding="utf-8"))["log_groups"]
    group = args.get("log_group")
    if group not in groups:
        raise Refused(f"log_group is one of {', '.join(groups)}")
    contains, stream = args.get("contains"), args.get("stream")
    for key, value in (("contains", contains), ("stream", stream)):
        if (value is not None or key == "contains") and (not isinstance(value, str) or not LITERAL.match(value)):
            raise Refused(f'{key} is a text of 1 to 200 characters with no ", \\ or line break')
    minutes = bounded(args, "minutes", 1, 30 * 1440, 60)
    limit = bounded(args, "limit", 1, 1000, 100)
    logs, end = context.client("logs"), int(context.now())
    started = logs.start_query(logGroupName=group, startTime=end - minutes * 60, endTime=end,
                               queryString=logs_query_text(contains, stream, limit), limit=limit)
    deadline = context.now() + QUERY_WAIT_SECONDS
    while True:
        result = logs.get_query_results(queryId=started["queryId"])
        if result["status"] in DONE:
            break
        if context.now() > deadline:
            logs.stop_query(queryId=started["queryId"])
            raise Unfinished(f"the query ran past {QUERY_WAIT_SECONDS} seconds")
        context.sleep(2)
    if result["status"] != "Complete":
        raise Unfinished(f"the query ended {result['status']}")
    for row in result["results"]:
        yield {field["field"]: field["value"] for field in row if field["field"] != "@ptr"}


def fetch(context, request, what):
    """The JSON answer of one HTTP call, or Unfinished with its status: the call's headers and body are never printed."""
    try:
        with context.urlopen(request, timeout=60) as response:
            return json.loads(response.read())
    except urllib.error.HTTPError as error:
        raise Unfinished(f"{what} answered {error.code}") from None
    except OSError as error:
        raise Unfinished(f"{what} did not answer: {type(error).__name__}") from None


def catalog_token(context):
    """(catalog URI, warehouse, an access token) of the check task's reader principal (contract checks.catalog_principal),
    whose client the task role reads (infra/aws check.tf check_catalog)."""
    catalog = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))
    names = collect_lane.client_parameters(catalog["name"], context.contract["checks"]["catalog_principal"])
    answer = context.client("ssm").get_parameters(Names=list(names.values()), WithDecryption=True)
    found = {parameter["Name"]: parameter["Value"] for parameter in answer["Parameters"]}
    held = {field: found.get(name, "").strip() for field, name in names.items()}
    missing = sorted(field for field, value in held.items() if not value)
    if missing:
        raise Unfinished(f"the reader's catalog client lacks {missing} (applied by infra/aws-lakekeeper)")
    basic = base64.b64encode(f"{held['client_id']}:{held['client_secret']}".encode()).decode()
    request = urllib.request.Request(held["token_uri"], method="POST", data=urllib.parse.urlencode(
        {"grant_type": "client_credentials", "scope": held["scope"]}).encode(), headers={
        "Authorization": f"Basic {basic}", "Content-Type": "application/x-www-form-urlencoded"})
    return held["catalog_uri"], held["warehouse"], fetch(context, request, "the token endpoint")["access_token"]


def catalog_get(context, token, url, what):
    return fetch(context, urllib.request.Request(url, headers={"Authorization": f"Bearer {token}", "Accept": "application/json"}), what)


def moment(milliseconds):
    return datetime.datetime.fromtimestamp(milliseconds / 1000, tz=datetime.UTC).isoformat()


# A few of AWS's own names end in % (EBSIOBalance%).
METRIC_NAME = re.compile(r"^[A-Za-z0-9/_.#:%-]{1,255}$")
METRIC_STATISTICS = ("Average", "Sum", "SampleCount", "Minimum", "Maximum")
METRIC_PERCENTILE = re.compile(r"^p(?:[0-9]{1,2}(?:\.[0-9]{1,2})?|100)$")


def metric_stats(args, context):
    namespace, metric = args.get("namespace"), args.get("metric")
    for key, value in (("namespace", namespace), ("metric", metric)):
        if not isinstance(value, str) or not METRIC_NAME.match(value):
            raise Refused(f"{key} is a CloudWatch name of 1 to 255 letters, digits and / _ . # : % -")
    dimensions = args.get("dimensions", {})
    if not (isinstance(dimensions, dict) and len(dimensions) <= 30
            and all(isinstance(name, str) and METRIC_NAME.match(name) and isinstance(value, str) and LITERAL.match(value)
                    for name, value in dimensions.items())):
        raise Refused("dimensions is an object of at most 30 CloudWatch names to texts")
    stats = args.get("stats", ["Average"])
    if not (isinstance(stats, list) and 1 <= len(stats) <= 5
            and all(isinstance(stat, str) and (stat in METRIC_STATISTICS or METRIC_PERCENTILE.match(stat)) for stat in stats)):
        raise Refused(f"stats is 1 to 5 of {', '.join(METRIC_STATISTICS)} and pNN")
    minutes = bounded(args, "minutes", 1, 31 * 1440, 60)
    period = bounded(args, "period", 60, 86400, min(minutes * 60, 86400))
    if period % 60:
        raise Refused("period is a whole number of minutes, in seconds")
    if minutes * 60 // period > 1440:
        raise Refused("the window holds at most 1440 periods: a longer window takes a longer period")
    end = datetime.datetime.fromtimestamp(int(context.now()), datetime.timezone.utc)
    queries = [{"Id": f"m{at}", "Label": stat, "MetricStat": {
        "Metric": {"Namespace": namespace, "MetricName": metric,
                   "Dimensions": [{"Name": name, "Value": value} for name, value in sorted(dimensions.items())]},
        "Period": period, "Stat": stat}} for at, stat in enumerate(stats)]
    cloudwatch, token = context.client("cloudwatch"), None
    while True:
        page = cloudwatch.get_metric_data(MetricDataQueries=queries, StartTime=end - datetime.timedelta(minutes=minutes),
                                          EndTime=end, ScanBy="TimestampAscending", **({"NextToken": token} if token else {}))
        for result in page["MetricDataResults"]:
            for at, value in zip(result["Timestamps"], result["Values"], strict=True):
                yield {"stat": result["Label"], "at": str(at), "value": value}
        token = page.get("NextToken")
        if not token:
            return


def catalog_tables(context, missing_ok=False):
    """table -> its catalog metadata, as the check task's reader principal reads it, or, of tables at AWS Glue (contract
    lakehouse.catalog), its role; None of one not there if `missing_ok`."""
    if context.contract["lakehouse"]["catalog"] == "glue":
        glue, s3 = context.client("glue"), context.client("s3")

        def held(table):
            namespace, name = table.split(".", 1)
            try:
                entry = glue.get_table(DatabaseName=namespace, Name=name)["Table"]
            except glue.exceptions.EntityNotFoundException:
                if missing_ok:
                    return None
                raise Unfinished(f"AWS Glue holds no {table}") from None
            return collect_lane.metadata_at(s3, entry["Parameters"]["metadata_location"])
        return held
    uri, warehouse, token = catalog_token(context)
    config = catalog_get(context, token, f"{uri}/v1/config?{urllib.parse.urlencode({'warehouse': warehouse})}", "the catalog's config")
    prefix = (config.get("overrides") or {}).get("prefix") or (config.get("defaults") or {}).get("prefix")

    def load(table):
        namespace, name = table.split(".", 1)
        path = "/".join(urllib.parse.quote(part, safe="") for part in filter(None, (prefix, "namespaces", namespace, "tables", name)))
        try:
            return catalog_get(context, token, f"{uri}/v1/{path}", f"the catalog's {table}")["metadata"]
        except Unfinished as error:
            if missing_ok and str(error).endswith(" answered 404"):
                return None
            raise
    return load


def lake_snapshot(args, context):
    table = args.get("table")
    if table not in collect_lane.lakekeeper_declaration()["tables"]:
        raise Refused("table is one of the catalog's declared tables (config/lakekeeper-declaration.v1.json)")
    limit = bounded(args, "limit", 1, 100, 10)
    wanted = named(args, "property")
    load, first = catalog_tables(context), table_release.carriers([table])[table]
    metadata = load(table)
    marked = table_release.mark(metadata if first == table else load(first))
    current = metadata.get("current-snapshot-id")
    schema = next((schema for schema in metadata.get("schemas", []) if schema.get("schema-id") == metadata.get("current-schema-id")), {})
    snapshots = sorted(metadata.get("snapshots", []), key=lambda snapshot: snapshot["timestamp-ms"], reverse=True)
    yield {"table": table, "uuid": metadata.get("table-uuid"), "format_version": metadata.get("format-version"),
           "current_snapshot": current, "snapshots": len(snapshots), "schema_fields": len(schema.get("fields", [])),
           "updated": moment(metadata["last-updated-ms"]) if "last-updated-ms" in metadata else None,
           "read": table_release.read_at(table, marked)}
    shown = [snapshot for snapshot in snapshots if wanted is None or wanted in (snapshot.get("summary") or {})][:limit]
    for snapshot in shown:
        yield {"snapshot": snapshot["snapshot-id"], "parent": snapshot.get("parent-snapshot-id"), "current": snapshot["snapshot-id"] == current,
               "committed_at": moment(snapshot["timestamp-ms"]), "summary": snapshot.get("summary") or {}}


def r2_reader(context):
    """(bucket, an S3 client of R2 as the serving area's reader): the vendor's read-only alias for the checks."""
    platform = context.contract
    alias = platform["checks"]["r2_list"]["vend_alias"]
    answer = context.client("lambda").invoke(
        FunctionName=f"{platform['tags']['project']}-r2-vend", Qualifier=alias,
        Payload=json.dumps({"call": "credentials", "lane": alias, "run_id": f"prod-check-{int(context.now())}"}).encode())
    vended = json.loads(answer["Payload"].read())
    reader = vended.get("reader") if isinstance(vended, dict) else None
    if not reader:
        raise Unfinished(f"the vendor gave no reader: {vended.get('refused') or vended.get('inert') or 'no answer'}")
    return vended["bucket"], context.r2(vended["account_id"], reader)


def r2_list(args, context):
    prefix = args.get("prefix", R2_LIST_PREFIXES[0])
    if not (isinstance(prefix, str) and LITERAL.fullmatch(prefix) and prefix.startswith(R2_LIST_PREFIXES) and ".." not in prefix):
        raise Refused(f"prefix is a key prefix under one of {', '.join(R2_LIST_PREFIXES)}")
    depth = bounded(args, "depth", 1, 6, 2)
    limit = bounded(args, "limit", 1, 1000, 200)
    bucket, s3 = r2_reader(context)
    groups, classes = {}, collections.Counter()
    for page in s3.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
        for item in page.get("Contents", []):
            classes[item.get("StorageClass", "unsaid")] += 1
            rest = item["Key"][len(prefix):].split("/")
            group = prefix + "/".join(rest[:depth]) + ("/" if len(rest) > depth else "")
            count, size = groups.get(group, (0, 0))
            groups[group] = (count + 1, size + item["Size"])
    for group, (count, size) in sorted(groups.items(), key=lambda entry: (-entry[1][1], entry[0]))[:limit]:
        yield {"prefix": group, "objects": count, "bytes": size}
    yield {"prefix": prefix, "total": True, "groups": len(groups), "objects": sum(count for count, _ in groups.values()),
           "bytes": sum(size for _, size in groups.values()), "classes": dict(classes)}


def segment(instance, instances):
    """(this instance's k6 execution segment, the whole sequence): equal shares, instance i the i-th."""
    cut = ["0"] + [f"{at}/{instances}" for at in range(1, instances)] + ["1"]
    return f"{cut[instance]}:{cut[instance + 1]}", ",".join(cut)


def cpu_times():
    """(busy, total) jiffies of the task's CPUs, from /proc/stat's first line; None where there is none."""
    try:
        fields = [int(value) for value in pathlib.Path("/proc/stat").read_text().split("\n", 1)[0].split()[1:]]
    except (OSError, ValueError):
        return None
    idle = fields[3] + (fields[4] if len(fields) > 4 else 0)
    return sum(fields) - idle, sum(fields)


def run_k6(command, env=None, stop=None, sample_seconds=5):
    """(k6's exit code, its output, the busiest share of CPU in any sample): k6 runs while /proc/stat is sampled.

    ECS stops a task with SIGTERM to its first process, this one (a Spot reclaim gives two minutes, the task's stop
    timeout): it is passed on to k6, whose first one stops the test gracefully and still runs handleSummary. So is it when
    `stop()` says so, asked at each sample.
    """
    with tempfile.TemporaryFile(mode="w+") as output:
        process = subprocess.Popen(command, stdout=output, stderr=subprocess.STDOUT, text=True,
                                   env={**os.environ, "K6_AUTO_EXTENSION_RESOLUTION": "false", **(env or {})})
        previous = signal.signal(signal.SIGTERM, lambda number, frame: process.send_signal(signal.SIGTERM))
        try:
            busiest, before = 0.0, cpu_times()
            while process.poll() is None:
                time.sleep(sample_seconds)
                after = cpu_times()
                if before and after and after[1] > before[1]:
                    busiest = max(busiest, (after[0] - before[0]) / (after[1] - before[1]))
                before = after
                if stop and stop():
                    process.send_signal(signal.SIGTERM)
                    stop = None
        finally:
            signal.signal(signal.SIGTERM, previous)
        output.seek(0)
        return process.returncode, output.read(), round(busiest, 3)


def upload(files, run, instance, platform, context):
    """Put this instance's files under the run's prefix (checks.load.results); the keys written, and the error that
    stopped it if one did (the rows are printed either way)."""
    results = platform["checks"]["load"]["results"]
    keys = []
    try:
        s3 = context.client("s3")
        for name, path in files:
            key = f"{results['prefix']}{run}/{instance}/{name}"
            s3.upload_file(str(path), results["bucket"], key)
            keys.append(key)
    except Exception as error:  # noqa: BLE001 - an upload that fails is reported beside the rows, never instead of them
        return keys, f"{type(error).__name__}: {error}"[:300]
    return keys, None


def load_tokens(platform, context):
    """{gateway id: its Worker's load-test token} for every slot of checks.load.load_tokens that holds a value (W139b):
    k6 sends a host's token so that Worker does not count the run's requests as visitors'. The values go to k6's
    environment alone, never into a row."""
    project = platform["tags"]["project"]
    slots = platform["collect"]["source_secrets"]
    secrets = context.client("secretsmanager")
    tokens = {}
    for gateway, name in sorted(platform["checks"]["load"].get("load_tokens", {}).items()):
        try:
            value = secrets.get_secret_value(SecretId=f"{project}/source/{slots[name]}").get("SecretString")
        except Exception:  # noqa: BLE001 - a slot not minted yet: that Worker counts the run, and the verdict says so
            continue
        if value:
            tokens[gateway] = value
    return tokens


def identity_clients(platform, context):
    """The login flow's machine users' clients and the token endpoint, as the identity config task wrote them
    (contract identity.load_test, secret identity.secrets.load_clients), for k6's environment alone."""
    try:
        value = context.client("secretsmanager").get_secret_value(SecretId=platform["identity"]["secrets"]["load_clients"])["SecretString"]
    except Exception as error:  # noqa: BLE001 - no clients yet: the identity config task has not run since they were declared
        raise Unfinished(f"the load clients are not written yet ({type(error).__name__}; infra/aws identity-config.tf)") from None
    clients = json.loads(value)
    if not clients.get("clients"):
        raise Unfinished("the load clients' secret holds no client")
    return value


def sign_in_app(flow, platform, context):
    """The login page flow's app: the issuer and the member app's client id and redirect, from the sign-in probe's
    parameter the identity config task writes (infra/aws identity-config.tf), as the edge probe walks it."""
    owner, key = flow["app_from"].split(".")
    name = platform[owner][key].removesuffix("_client_id")
    value = context.client("ssm").get_parameter(Name=context.env["SIGN_IN_PARAMETER"])["Parameter"]["Value"]
    app = json.loads(value).get(name)
    if not app:
        raise Unfinished(f"the sign-in probe's parameter names no app {name} (infra/aws identity-config.tf)")
    return json.dumps({"issuer": context.env["SIGN_IN_ISSUER"], "client_id": app["client_id"], "redirect_uri": app["redirect_uri"]})


def gongzzang_members(flow, platform, context):
    """The signed-in Gongzzang flow's: the site (the member app's redirect's origin), the login names of the members
    it signs in (identity.synthetic_members, the load members unless the flow says whose: members_of) and their password
    (identity.secrets.load_members), for k6's environment alone."""
    secrets = context.client("secretsmanager")

    def held(name, what):
        try:
            return json.loads(secrets.get_secret_value(SecretId=name)["SecretString"])
        except Exception as error:  # noqa: BLE001 - not written yet: its stack has not run since it was declared
            raise Unfinished(f"{what} is not written yet ({type(error).__name__})") from None

    password = held(platform["identity"]["secrets"]["load_members"], "the load members' password")["password"]
    site = urllib.parse.urlsplit(json.loads(sign_in_app(flow, platform, context))["redirect_uri"])
    synthetic = platform["identity"]["synthetic_members"]
    names = [synthetic["check"]] if flow.get("members_of") == "check" else [
        f"{synthetic['load']['username_prefix']}{number + 1}" for number in range(flow["members"])]
    return json.dumps({"site": f"{site.scheme}://{site.netloc}", "members": names, "password": password})


def watch(spec, platform, started, context):
    """CloudWatch's minutes of the run (load-test watch): the database's and each watched service's metrics from
    before_minutes before `started` to now, after settle_seconds for the last points. A read that fails is reported
    beside the rows already read, never instead of the run's."""
    context.sleep(spec["settle_seconds"])
    minutes = -(-(context.now() - started) // 60) + spec["before_minutes"]
    cluster = platform["ecs"]["cluster"]
    targets = [({"ClusterName": cluster, "ServiceName": platform[name]["service"]["name"]}, metric)
               for name in spec["services"] for metric in spec["service_metrics"]]
    targets += [({"DBInstanceIdentifier": platform["database"]["identifier"]}, metric) for metric in spec["database_metrics"]]
    rows = []
    try:
        for dimensions, metric in targets:
            asked = {"namespace": metric["namespace"], "metric": metric["metric"], "dimensions": dimensions,
                     "stats": [metric["stat"]], "minutes": int(minutes), "period": spec["period_seconds"]}
            rows += [{"watch": f"{metric['namespace']} {metric['metric']}", **dimensions, **row} for row in metric_stats(asked, context)]
    except Exception as error:  # noqa: BLE001 - the run's rows stand without the metrics, and the verdict says why
        return rows, f"{type(error).__name__}: {error}"[:300]
    return rows, None


def low_memory(platform, context):
    """(stop, seen): `stop()` once the database's free memory is under its alarm's floor, or no value newer than
    MEMORY_UNREAD_SECONDS is to be had, read once a minute; `seen` holds what stopped it and why the last read failed."""
    floor = platform["alarms"]["database"]["freeable_memory_floor_mb"]
    asked = {"namespace": "AWS/RDS", "metric": "FreeableMemory", "stats": ["Minimum"], "minutes": 5, "period": 60,
             "dimensions": {"DBInstanceIdentifier": platform["database"]["identifier"]}}
    seen, due, known = {}, context.now() + 60, context.now()

    def stop():
        nonlocal due, known
        now = context.now()
        if now < due:
            return False
        due = now + 60
        seen.clear()
        try:
            for newest in list(metric_stats(asked, context))[-1:]:
                known = datetime.datetime.fromisoformat(newest["at"]).timestamp()
                if newest["value"] < floor * 1024**2:
                    seen["stopped"] = f"{round(newest['value'] / 1024**2)} MB free at {newest['at']}, under {floor} MB"
        except Exception as error:  # noqa: BLE001 - one minute unread is asked again the next
            seen["error"] = f"{type(error).__name__}: {error}"[:300]
        if "stopped" not in seen and now - known > MEMORY_UNREAD_SECONDS:
            seen["stopped"] = f"no value read for {round(now - known)} seconds"
        return "stopped" in seen

    return stop, seen


def load_test(args, context):
    load = json.loads(LOAD_CONTRACT.read_text(encoding="utf-8"))
    platform = context.contract
    name = args.get("scenario")
    if name not in load["scenarios"]:
        raise Refused(f"scenario is one of {', '.join(load['scenarios'])}")
    declared = load["scenarios"][name]["instances"]
    instances = bounded(args, "instances", 1, 64, declared)
    if instances != declared:
        raise Refused(f"{name} runs as {declared} instances (config/load-test.contract.json)")
    instance = bounded(args, "instance", 0, instances - 1, 0)
    run = args.get("run")
    if run is not None and not (isinstance(run, str) and RUN_NAME.fullmatch(run)):
        raise Refused("run is the launcher's execution name, prod-check-<digits>")
    now = context.now()
    start_at = bounded(args, "start_at", 0, 2**53, int(now * 1000)) / 1000
    if abs(start_at - now) > START_SKEW_SECONDS:
        raise Refused(f"start_at is within {START_SKEW_SECONDS} seconds of now")
    now = context.now()
    if start_at > now:
        context.sleep(start_at - now)
    own, sequence = segment(instance, instances)
    flow = load["flows"][load["scenarios"][name]["flow"]]
    script = LOAD_SCRIPTS / flow["script"] if "script" in flow else LOAD_SCRIPT
    tokens = load_tokens(platform, context)
    environment = {"LOAD_TOKENS": json.dumps(tokens)}
    if load["scenarios"][name]["flow"] == "catalog_read":
        # The catalog flow reads as the check task's reader principal (catalog_token); the token goes to k6 alone.
        uri, warehouse, token = catalog_token(context)
        environment |= {"CATALOG_URI": uri, "CATALOG_WAREHOUSE": warehouse, "CATALOG_TOKEN": token}
    if load["scenarios"][name]["flow"] == "identity_login":
        environment["IDENTITY_LOAD"] = identity_clients(platform, context)
    if load["scenarios"][name]["flow"] == "login_page":
        environment["SIGN_IN_APP"] = sign_in_app(flow, platform, context)
    if "members" in flow:
        environment["GONGZZANG_LOAD"] = gongzzang_members(flow, platform, context)
    with tempfile.TemporaryDirectory() as directory:
        summary = pathlib.Path(directory) / "summary.json"
        # Every sample as k6 takes it (its csv output, gzipped by the file's name), so an instance stopped part way
        # still has its samples up to the stop beside its summary.
        stream = pathlib.Path(directory) / f"{name}-{instance}.csv.gz"
        # k6's web dashboard, served to this task alone and exported as one HTML report at the end.
        dashboard = pathlib.Path(directory) / "dashboard.html"
        command = ["k6", "run", "--quiet", "--no-color", "--no-usage-report", "--execution-segment", own,
                   "--execution-segment-sequence", sequence, "--out", f"csv={stream}", "-e", f"SCENARIO={name}",
                   "-e", f"INSTANCES={instances}", "-e", f"SUMMARY_PATH={summary}"]
        command += [str(script)]
        # A run asked for by hand alone: the launcher names it. A deploy's own sign-in proof is never stopped.
        stop, memory = low_memory(platform, context) if run else (None, None)
        code, output, busiest = context.run(command, {"K6_WEB_DASHBOARD": "true", "K6_WEB_DASHBOARD_HOST": "127.0.0.1",
                                                      "K6_WEB_DASHBOARD_EXPORT": str(dashboard), **environment}, stop)
        files = [(path.name, path) for path in (summary, stream, dashboard) if path.is_file()]
        keys, upload_error = upload(files, run, instance, platform, context) if run else ([], None)
        if code not in K6_ENDED or not summary.is_file():
            raise Unfinished(f"k6 exited {code}: {' | '.join(output.strip().splitlines()[-3:])}")
        result = json.loads(summary.read_text(encoding="utf-8"))
        streamed = stream.stat().st_size if stream.is_file() else None
    for metric, value in sorted(result["metrics"].items()):
        yield {"instance": instance, "metric": metric, **value}
    # The first instance alone reads the services' and the database's minutes, once for the run.
    watched, watch_error = ([], None) if instance else watch(load["watch"], platform, start_at, context)
    yield from watched
    yield {"instance": instance, "scenario": name, "segment": own, "k6_exit": code, "ended": K6_ENDED[code],
           "slo_held": result["slo_held"], "duration_ms": result["state"].get("testRunDurationMs"), "cpu_busiest": busiest,
           "stream_bytes": streamed, "uploaded": keys, "upload_error": upload_error, "load_tokens": sorted(tokens),
           "stages": result.get("stages"), "watch_rows": len(watched), "watch_error": watch_error,
           "database_memory": memory,
           "k6_log": output.strip().splitlines()[-K6_LOG_LINES:]}


# The arguments each check takes; a key outside them is refused.
CHECKS = {
    "aws-describe": (aws_describe, ()),
    "ecs-events": (ecs_events, ("hours", "limit", "task")),
    "token-requests": (lambda args, context: token_requests.rows(bounded(args, "hours", 1, 168, 24), context,
                                                                 named(args, "client")), ("hours", "client")),
    "rightsizing": (rightsizing, ()),
    "secret-reads": (lambda args, context: secret_reads.rows(bounded(args, "hours", 1, 6, 1), context), ("hours",)),
    "alarm-history": (lambda args, context: alarm_checks.history(bounded(args, "days", 1, 14, 14), context), ("days",)),
    "alarm-drill": (lambda args, context: alarm_checks.drill(context), ()),
    "database-load": (lambda args, context: database_load.rows(bounded(args, "hours", 1, 168, 24), context), ("hours",)),
    "log-groups": (lambda args, context: log_groups.rows(bounded(args, "days", 1, 14, 7), context), ("days",)),
    "cost": (cost, ("days",)),
    "dagster-runs": (dagster_runs, ("limit", "job", "lane", "statuses", "hours")),
    "release-read": (release, ("image",)),
    "code-changed-lanes": (code_changed_lanes, ()),
    "launch-run": (launch_run, ("lane", "job", "sido", "last_sido", "reason", "approved", "verify_sido", "refetch", "count_only", "to", "dry_run",
                                "prefix", "release", "last_release", "edition", "past_editions", "erase_now", "ordered_by", "rows", *contract_check.ASKING,
                                "retry", *public_closing.WORDS, *serving_edition.WORDS)),
    "launch-training": (launch_training, ("reason", "retry")),
    "instigators": (instigators, ("action", "name")),
    "lanes-unproven": (lambda args, context: lanes_unproven.rows(context, asset_nodes, webserver, runnable_instigators, has_built), ()),
    "logs-query": (logs_query, ("log_group", "contains", "stream", "minutes", "limit")),
    "metric-stats": (metric_stats, ("namespace", "metric", "dimensions", "stats", "minutes", "period")),
    "asset-checks": (asset_checks, ("table", "lane", "check", "limit")),
    "lake-snapshot": (lake_snapshot, ("table", "limit", "property")),
    "r2-list": (r2_list, ("prefix", "depth", "limit")),
    "load-test": (load_test, ("scenario", "instance", "instances", "start_at", "run")),
}


class Context:
    """What a check reaches: AWS (the task role), R2 (a vended reader), the webserver, the clock, k6."""

    def __init__(self, env, platform, client=None, urlopen=urllib.request.urlopen, now=time.time, sleep=time.sleep, run=run_k6,
                 r2=None):
        self.env, self.contract, self.urlopen, self.now, self.sleep, self.run = env, platform, urlopen, now, sleep, run
        self._client, self._r2 = client, r2

    def r2(self, account, reader):
        """An S3 client of R2 with the vended temporary credentials."""
        if self._r2 is not None:
            return self._r2(account, reader)
        import boto3

        return boto3.client("s3", endpoint_url=f"https://{account}.r2.cloudflarestorage.com", region_name="auto",
                            aws_access_key_id=reader["access_key_id"], aws_secret_access_key=reader["secret_access_key"],
                            aws_session_token=reader["session_token"])

    def client(self, service, region=None):
        if self._client is None:
            import boto3

            self._client = lambda name, at=None: boto3.client(name, region_name=at or self.env["AWS_REGION"])
        return self._client(service, region) if region else self._client(service)


def arguments(argv, platform):
    """(name, its arguments), or Refused."""
    if len(argv) != 2:
        raise Refused("a check is its name and its arguments, one JSON object as a string")
    name, text = argv
    if name not in platform["checks"]["names"] or name not in CHECKS:
        raise Refused(f"{name!r} is not a declared check (contract checks.names)")
    try:
        args = json.loads(text)
    except json.JSONDecodeError as error:
        raise Refused(f"the arguments are not JSON: {error.msg}") from None
    if not isinstance(args, dict):
        raise Refused("the arguments are one JSON object")
    unknown = sorted(set(args) - set(CHECKS[name][1]))
    if unknown:
        raise Refused(f"{name} takes {list(CHECKS[name][1])}, not {unknown}")
    return name, args


def emit(out, value):
    out.write(redact(json.dumps(value, ensure_ascii=False, default=str)) + "\n")
    out.flush()


def main(argv, env=None, platform=None, out=sys.stdout, **reach):
    platform = platform or contract()
    name = argv[0] if argv else None
    try:
        name, args = arguments(argv, platform)
    except Refused as refused:
        emit(out, {"check": name, "ok": False, "refused": str(refused)})
        return REFUSED
    context = Context(os.environ if env is None else env, platform, **reach)
    rows = 0
    try:
        for row in CHECKS[name][0](args, context):
            emit(out, row)
            rows += 1
    except Refused as refused:
        emit(out, {"check": name, "ok": False, "refused": str(refused), "rows": rows})
        return REFUSED
    except Unfinished as unfinished:
        emit(out, {"check": name, "ok": False, "unfinished": str(unfinished), "rows": rows})
        return FAILED
    emit(out, {"check": name, "ok": True, "rows": rows})
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
