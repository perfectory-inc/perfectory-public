"""A production check: one declared check of the platform, run in the check task, its result as JSON
lines in the check's log group.

The launcher (infra/aws check.tf) starts the task with this file as its entry point and two arguments, nothing else:
the check's name, one of the contract's checks.names, and its arguments, one JSON object as a string. This file checks
both again, runs the check with the task role's reads (the platform's one reader policy, contract reader) and prints
one JSON line per row, then the verdict `{"check": <name>, "ok": <bool>, "rows": <n>}`. It exits 0 when the check ran,
1 when it could not finish (the verdict says why) and 2 when it was refused. Every line passes through redact
(orchestration/redaction/redact.py), so a credential's shape in a log line a query returns never leaves the task.

The private repository's collect run reads these lines (its role reads this group alone) into its run summary and
artifact, where a worker reads them with gh.

- aws-describe: the platform cluster's services (desired, running and pending counts, rollout states, task
  definition), and for a service short of its desired count or with a failed rollout its newest events and why its
  newest stopped tasks stopped (each container's exit code and reason), the CloudWatch alarms in ALARM and Cost Anomaly Detection's monitors and subscriptions (a subscriber
  by its kind alone). No arguments.
- ecs-events (coordinator 2026-12-20, Fargate's "Capacity is unavailable at this time"): the account's RunTask calls over
  the last `hours` (1-24, CloudTrail's event history), newest first, at most `limit` (1-200): when, who started it,
  its task definition, its capacity provider or launch type, its subnets, the zone ECS placed it in, and ECS's refusal
  (the call's error, or each failure's reason). With `task` (a task id): that task's times from creation to its stop,
  its zone and capacity, and why it stopped (ECS keeps a stopped task about an hour).
- token-requests (coordinator 2026-12-21, Cognito's M2M tokens billed daily): Token_POST calls (CloudTrail) over `hours`
  (1-168) by caller (client id when sent, user agent, source address, status), most first; then each hour's count.
  With `client`: that client's calls alone, each one's time.
- secret-reads (coordinator 2026-12-21): every secret's name and last read, then GetSecretValue calls over `hours` (1-6)
  by calling role and secret (secret_reads.py).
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
- launch-run (coordinator 2026-12-18): launches one Dagster run of a lane the contract lets a person start
  (checks.launch.lanes), with `lane`, `sido`, `reason` and `approved` (true adds collect_lane.APPROVED_TAG: a lane Dagster
  holds for its new code runs, and a current table never built gets its first build). A `sido` lane narrows to the 시도
  its run config names (sido_partitions.RunScope) and a `partition` lane, partitioned by 시도, runs that 시도's partition
  (`dagster/partition`): each takes one, two digits. A `whole` lane is small, its run cost approved
  (`max_cost_usd`, `approved`): it takes no 시도, succeeds at most once a day from here under each code version of its
  job (CODE_VERSION_TAG: a new version is built the day it lands, the same one not twice; a failed run is retried, up to
  checks.launch.whole_per_day), never retries and is failed at the
  time its cost allows (`dagster/max_runtime`). `verify_sido` (a 시도's two digits, or one 시군구's five: a smaller check
  that fits a small cost) asks a by-PNU bake to hold that area's Gold sample to what it serves, baking nothing, the only
  run of a bake launched here, and the industrial-complex profile export to hold that area's served documents to Gold,
  writing nothing (collect_lane.VERIFY_SIDO_TAG, the served_matches_gold check). A verifying lane checks.launch.lanes
  does not name is launched as a whole run for the January launch check (contract checks.acceptance: its 시도 alone, at
  its cost) once the acceptance names the owner's approval. Every run
  carries the reason (OPERATOR_REASON_TAG) and LAUNCHED_BY. A
  lane already queued or going is refused. Its one mutation (LAUNCH_MUTATION) is a launch: no national run of a 시도
  lane (owner 2026-12-17), no other write.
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
  reset hands each one's state back to its code (dagster.automation.paused: STOPPED while December's pause holds), so
  the commit that lowers the flag alone restarts them all. With `name` the action takes that one alone (owner 2026-12-21:
  a lane the pause holds runs once by its own automation, as a lane by edition must: its editions, each edition's
  export and the commit are three steps its sensors order). Its mutations (INSTIGATOR_MUTATIONS) are those six alone;
  with launch-run's, the only writes of this file.
- lanes-unproven (coordinator 2026-12-21: silver_refresh_juso_road_address never ran, its sensor stopped by default,
  and nobody saw it until the data API that reads it was raised): each lane of the contract that has never succeeded
  (no asset of its job was ever materialized, or Dagster holds no asset of it) or whose sensors that start it
  (LANE_SENSORS) are not all running, with their states and code defaults (dagster.automation.paused sets every
  default while December's pause holds), then the lists of both. It reads; no arguments.
- code-changed-lanes: the lanes Dagster holds stale for their own new code version, each with a national run's price
  estimated from its longest recent successful run (the owner's January list, 2026-12-17), and the preview of approving
  them all (coordinator 2026-12-19): the loads downstream of them, each lane's runs in Dagster's order, the totals and
  the deployment's sensors and schedules, then the launch check that follows the plan (contract checks.acceptance:
  each verifying lane once for one 시도, priced from its runs that verified it, else at its cost); january_preview.py
  renders it beside the code that will run. No arguments.
- logs-query: the newest lines of one of the reader's log groups (config/reader-log-groups.v1.json, generated from contract reader.reads, by exact name) that
  contain a text (`log_group`, `contains`, `stream`: a text the line's stream name contains, `minutes` 1-1440,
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
  current snapshot and schema, then its snapshots newest first with their summaries. Nothing reads a row. With `held`
  true it does not finish (exit 1) when the table holds no current snapshot: the launcher's exit is then the answer to
  "may a service read it" (scripts/deploy/aws-stack.py, before a service is raised to run; contract ci.inputs_check).
- r2-list (W134d): the objects and bytes under one prefix of one of its areas (`prefix`, under an area's prefix,
  config/naming.contract.json; contract checks.r2_list areas: serving first, the default, then Bronze and the tables), grouped by its first `depth` path segments past the prefix
  (1-6, default 2), the `limit` largest groups (1-1000, default 200) and then their total. Its R2 credentials are the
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
  services' CloudWatch minutes over the run (load-test watch: connections, CPU, tasks). It runs in its own task
  (contract checks.load: a role that only puts those files and reads those tokens, the sign-in apps' parameter and
  CloudWatch's metrics), so it reaches nothing else of the platform's.
"""

import base64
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
from foundation_dagster import january_preview  # noqa: E402
from foundation_dagster import matching  # noqa: E402
from foundation_dagster import secret_reads  # noqa: E402
from foundation_dagster import token_requests  # noqa: E402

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
# k6's exit codes (k6 errext/exitcodes): the run ended, a threshold failed, a signal stopped it (the task's SIGTERM,
# passed on: k6 stops gracefully and still writes its summary), the script stopped itself (the budget).
K6_ENDED = {0: "finished", 99: "thresholds crossed", 105: "stopped by a signal", 108: "stopped itself"}
K6_LOG_LINES = 20


class Refused(Exception):
    """A check this file does not run, or arguments it does not take."""


class Unfinished(Exception):
    """A check that started and could not finish."""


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
    forecast = ce.get_cost_forecast(TimePeriod={"Start": today.isoformat(), "End": following.isoformat()},
                                    Metric="UNBLENDED_COST", Granularity="MONTHLY")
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
    """The webserver task's address: a running task of its service (no DNS name of its own; contract scaling may run several)."""
    ecs, cluster = context.client("ecs"), context.env["CHECK_CLUSTER"]
    tasks = ecs.list_tasks(cluster=cluster, serviceName=context.env["CHECK_WEBSERVER_SERVICE"], desiredStatus="RUNNING")["taskArns"]
    if not tasks:
        raise Unfinished("the Dagster webserver has no running task")
    [task] = ecs.describe_tasks(cluster=cluster, tasks=tasks[:1])["tasks"]
    for attachment in task.get("attachments", []):
        for detail in attachment.get("details", []):
            if detail["name"] == "privateIPv4Address":
                return f"http://{detail['value']}:{context.env['CHECK_WEBSERVER_PORT']}/graphql"
    raise Unfinished("the Dagster webserver's task has no private address")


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


def runs_of(context, run_filter, limit, url=None):
    data = graphql(context, RUNS_QUERY, {"filter": run_filter, "limit": limit}, url)
    runs = data.get("runsOrError") or {}
    if runs.get("__typename") != "Runs":
        raise Unfinished(f"the Dagster webserver answered {runs.get('__typename')}: {runs.get('message') or data.get('errors')}")
    return runs["results"]


# The assets with their own stale causes (Dagster's: CODE is "has a new code version" against the latest materialization)
# and their latest materialization's labels: a probe of one 시도 that found another result (definitions.PROBE), a run
# that left its new code version unread (outcome code_change.NOT_REBUILT).
STALE_QUERY = """query Stale {
  assetNodes { assetKey { path } jobNames opVersion dependencyKeys { path } partitionKeys
    staleCauses { key { path } category dependency { path } }
    assetMaterializations(limit: 1) { metadataEntries { label ... on TextMetadataEntry { text } } } }
}"""
PROBE_LABEL = "perfectory-platform/probe"
# The lane's successful runs a national run's price is read from: the longest of them, as most runs of a held lane
# hold and end in seconds (2026-12-19: silver_refresh_land_use_plan priced 0.00 USD from a held run, its national
# load took 387 minutes).
PRICED_RUNS = 30
# The memory each run's command peaked at (collect_lane.memory_facts), over the asset's latest PRICED_RUNS
# materializations: the size a lane needs is read from its runs, a held run's few MiB beside the national one's.
PEAK_QUERY = """query Peak($key: AssetKeyInput!, $limit: Int!) {
  assetNodeOrError(assetKey: $key) { ... on AssetNode { assetMaterializations(limit: $limit) {
    metadataEntries { label ... on IntMetadataEntry { intValue } } } } }
}"""
# A task's memory holds 1.5 times its runs' measured peak, the rule the contract's size_reason sizes by.
SIZE_MARGIN = 1.5


def peak_rss_mib(context, paths, url):
    """The highest peak_rss_mib the latest materializations of the assets at `paths` record; None when none does."""
    peaks = []
    for path in paths:
        node = graphql(context, PEAK_QUERY, {"key": {"path": path}, "limit": PRICED_RUNS}, url).get("assetNodeOrError") or {}
        for event in node.get("assetMaterializations") or []:
            peaks += [entry["intValue"] for entry in event.get("metadataEntries") or []
                      if entry.get("label") == "peak_rss_mib" and entry.get("intValue") is not None]
    return max(peaks, default=None)


def fitting_size(classes, peak):
    """The size class of least memory that holds SIZE_MARGIN times `peak`; None without a peak or a class that holds it."""
    if peak is None:
        return None
    fits = [(size["memory"], size["cpu"], name) for name, size in classes.items() if size["memory"] >= SIZE_MARGIN * peak]
    return min(fits)[2] if fits else None


def run_usd(size, hours, price):
    """A run's on-demand Fargate price: `hours` at a size class (cpu units, memory MiB) and the contract's prices."""
    return round(hours * (size["cpu"] / 1024 * price["vcpu_hour_usd"] + size["memory"] / 1024 * price["gb_hour_usd"]), 2)


def lane_price(context, lane_id, assets, url, partitions=1):
    """A lane's national run priced from the longest of its recent successful runs (PRICED_RUNS) at its size class, and
    at the size its runs' peak memory needs (`fits`). A lane cut into `partitions` 시도 runs once a 시도: one run is its
    longest national run (no partition tag) over the 시도, else its median run of one 시도 (`per_sido` says which)."""
    price, classes = context.contract["checks"]["code_changed"], context.contract["collect"]["size_classes"]
    size_name = context.contract["collect"]["lanes"][lane_id]["size"]
    runs = runs_of(context, {"tags": [{"key": LANE_TAG, "value": lane_id}], "statuses": ["SUCCESS"]}, PRICED_RUNS, url)
    spans = {}
    for run in runs:
        if run.get("endTime") and run.get("startTime") is not None:
            sido = any(tag["key"] == PARTITION_TAG for tag in run.get("tags") or [])
            spans.setdefault(sido, []).append((run["endTime"] - run["startTime"]) / 3600)
    basis = {}
    if partitions == 1:
        hours = max(spans[False] + spans.get(True, [])) if spans else None
    elif spans.get(False):
        hours, basis = max(spans[False]) / partitions, {"per_sido": f"national run / {partitions}"}
    elif spans.get(True):
        hours = sorted(spans[True])[len(spans[True]) // 2]
        basis = {"per_sido": f"median of {len(spans[True])} 시도 runs"}
    else:
        hours = None
    peak = peak_rss_mib(context, [asset.split("/") for asset in assets], url)
    fits = fitting_size(classes, peak)
    return {"longest_run_hours": None if hours is None else round(hours, 2), "cpu": classes[size_name]["cpu"],
            "memory": classes[size_name]["memory"],
            "usd_estimate": None if hours is None else run_usd(classes[size_name], hours, price), "size": size_name,
            "peak_rss_mib": peak, "fits": fits,
            "usd_at_fits": None if hours is None or fits is None else run_usd(classes[fits], hours, price), **basis}


def estimate(rows, lanes, price, classes):
    """Prices each row with no recent successful run from the lanes like it (owner's preview, coordinator 2026-12-19):
    the median longest run of the priced rows whose lanes run the same command, else the same size class, marked
    `estimated_from`; a row with neither stays unpriced."""
    priced = [row for row in rows.values() if row["longest_run_hours"] is not None and not row.get("estimated_from")]
    for row in rows.values():
        if row["longest_run_hours"] is not None:
            continue
        lane = lanes[row["lane"]]
        for field in ("command", "size"):
            peers = sorted(other["longest_run_hours"] for other in priced if lanes[other["lane"]].get(field) == lane.get(field))
            if peers:
                hours = peers[len(peers) // 2]
                row.update(longest_run_hours=hours, usd_estimate=run_usd(classes[row["size"]], hours, price),
                           usd_at_fits=None, estimated_from=f"{field} {lane.get(field)} median of {len(peers)}")
                break


def code_changed_lanes(args, context):
    """The January list (owner 2026-12-17): each lane whose assets Dagster holds stale for their own new code version
    (code_change.held keeps such a load from running without the owner's approval), with the price of a national run
    (lane_price). A lane whose latest materialization is a probe that found another result (PROBE_LABEL "differs ...")
    or a run that left its new code version unread (code_change.NOT_REBUILT) is on it too, as Dagster takes that run's
    code as the asset's. Then the preview of approving them all (january_preview.py, coordinator 2026-12-19): each load
    downstream of one, priced the same way (`downstream_of`), every lane's step and runs in Dagster's order (`plan`), the
    plan's totals on the summary, and the deployment's sensors and schedules with their states (`instigators`)."""
    lanes = context.contract["collect"]["lanes"]
    url = webserver(context)
    nodes = (graphql(context, STALE_QUERY, {}, url).get("assetNodes")) or []
    changed, assets_of, partitions = {}, {}, {}
    for node in nodes:
        path = node["assetKey"]["path"]
        for job in node.get("jobNames") or []:
            if job.endswith("_job") and job.removesuffix("_job") in lanes:
                assets_of.setdefault(job.removesuffix("_job"), set()).add("/".join(path))
                # A lane cut into 시도 runs once a 시도 (approved_rebuilds.py asks for each partition).
                partitions[job.removesuffix("_job")] = max(partitions.get(job.removesuffix("_job"), 1),
                                                           len(node.get("partitionKeys") or []))
        latest = (node.get("assetMaterializations") or [{}])[0].get("metadataEntries") or []
        unsettled = any(entry.get("label") == PROBE_LABEL and str(entry.get("text", "")).startswith("differs")
                      or entry.get("label") == "outcome" and entry.get("text") == code_change.NOT_REBUILT
                      for entry in latest)
        if not unsettled and not any(cause["category"] == "CODE" and cause["dependency"] is None
                                   and cause["key"]["path"] == path for cause in node.get("staleCauses") or []):
            continue
        for job in node.get("jobNames") or []:
            lane = job.removesuffix("_job")
            if job.endswith("_job") and lane in lanes:
                changed.setdefault(lane, []).append((path, node.get("opVersion")))
    rows = {}
    for lane_id, nodes_of in sorted(changed.items()):
        # The code version an approval names (checks.code_changed.approved; code_change.changed takes the least).
        versions = sorted({version for _, version in nodes_of if version})
        assets = sorted({"/".join(path) for path, _ in nodes_of})
        rows[lane_id] = {"lane": lane_id, "assets": assets, "version": versions[0] if versions else None,
                         **lane_price(context, lane_id, assets, url, partitions.get(lane_id, 1))}
    upstream = january_preview.lane_graph(nodes, lanes)
    # What starts a lane is its job's definition (collect_lane.contract fills it in; the contract does not state it).
    loads = {lane_id for lane_id, lane in collect_lane.contract()["collect"]["lanes"].items()
             if collect_lane.started_by_inputs(lane)}
    below = january_preview.downstream(set(changed) & loads, upstream, loads)
    for lane_id in sorted(below):
        assets = sorted(assets_of.get(lane_id, ()))
        rows[lane_id] = {"lane": lane_id, "assets": assets, "version": None,
                         "downstream_of": sorted(upstream.get(lane_id, set()) & (below | set(changed))),
                         **lane_price(context, lane_id, assets, url, partitions.get(lane_id, 1))}
    estimate(rows, lanes, context.contract["checks"]["code_changed"], context.contract["collect"]["size_classes"])
    # A lane's runs take turns (one run of a lane at a time: its op's pool), so its 시도 add up on the chain.
    steps, hours = january_preview.plan(set(changed), upstream, loads, {
        lane_id: row["longest_run_hours"] and row["longest_run_hours"] * partitions.get(lane_id, 1)
        for lane_id, row in rows.items()})
    totals = {"usd": 0.0, "usd_at_fits": 0.0, "runs": 0}
    for lane_id, row in sorted(rows.items()):
        if lane_id in steps:
            runs = partitions.get(lane_id, 1)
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


def acceptance_plan(context, url):
    """The January launch check (contract checks.acceptance, coordinator 2026-12-19), after every lane of the plan has
    ended: each lane whose command verifies, run once for the acceptance's 시도, priced from its longest successful run
    that verified that 시도, else at the cost each such run is held to, its hours then the time that cost allows
    (`measured` false). The lanes are different jobs, so they run side by side: the hours are the longest one's."""
    acceptance = context.contract["checks"]["acceptance"]
    price, classes = context.contract["checks"]["code_changed"], context.contract["collect"]["size_classes"]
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
            hours, usd = round(max(spans), 2), run_usd(classes[lane["size"]], max(spans), price)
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
# The one mutation this file sends (launch-run): the run of one job with the given tags, nothing else.
LAUNCH_MUTATION = """mutation Launch($params: ExecutionParams!) {
  launchRun(executionParams: $params) {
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
SIDO = re.compile(r"^[0-9]{2}$")
# What a verifying run takes: a 시도, or one 시군구 of it.
VERIFY_AREA = re.compile(r"^[0-9]{2}([0-9]{3})?$")
# Why a person launched the run (launch-run's `reason`), on the run; and that launch-run launched it, which the day's
# limit on a whole lane counts.
OPERATOR_REASON_TAG = "perfectory-platform/operator-reason"
LAUNCHED_BY = {"key": "perfectory-platform/launched-by", "value": "launch-run"}
# The code version of the job a run built (its assets' Dagster code versions): the day's limit on a whole lane counts the
# runs of one version, so a new version is built the day it lands and the same one not twice.
CODE_VERSION_TAG = "perfectory-platform/code-version"
# Dagster's tag of the partition a run builds (dagster._core.storage.tags.PARTITION_NAME_TAG); this file imports no dagster.
PARTITION_TAG = "dagster/partition"
GOING = ["QUEUED", "NOT_STARTED", "STARTING", "STARTED"]
FAILED_STATUSES = ("FAILURE", "CANCELED")
DAY_SECONDS = 86400


def whole_run_seconds(lane, entry, platform):
    """How long a whole lane's run may run: its approved cost over its task's on-demand hourly price (contract
    checks.code_changed, its size class), so Dagster's run monitoring (`dagster/max_runtime`) fails it before it costs
    more, with the hourly price of the database a lane restores for its run. The run worker's own small task is not
    counted."""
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


def launch_run(args, context):
    lanes = context.contract["checks"]["launch"]["lanes"]
    lane = args.get("lane")
    entry = (lanes.get(lane) or acceptance_entry(lane, args, context)) if isinstance(lane, str) else None
    if entry is None:
        raise Refused(f"lane is one of {sorted(lanes)} (contract checks.launch.lanes), or a verifying lane for the "
                      "approved launch check's 시도 (checks.acceptance)")
    if entry["scope"] != "whole" and (not isinstance(args.get("sido"), str) or not SIDO.match(args["sido"])):
        raise Refused("sido is one 시도's two digits: this lane's whole-country run is not launched here (owner 2026-12-17)")
    if entry["scope"] == "whole" and "sido" in args:
        raise Refused(f"{lane} runs whole (contract checks.launch.lanes): it takes no sido")
    reason = args.get("reason")
    if not isinstance(reason, str) or not LITERAL.match(reason) or not reason.strip():
        raise Refused("reason is why the run is launched, one line of 1-200 characters")
    approved = args.get("approved", False)
    if not isinstance(approved, bool):
        raise Refused("approved is true or false")
    verify = args.get("verify_sido")
    if verify is not None and (not isinstance(verify, str) or not VERIFY_AREA.match(verify)):
        raise Refused("verify_sido is one 시도's two digits or one 시군구's five")
    if context.contract["collect"]["lanes"][lane]["command"] == collect_lane.BAKE_COMMAND and verify is None:
        raise Refused(f"{lane} is launched here only to verify a 시도 (verify_sido), which bakes nothing: a by-PNU "
                      "lane's first publish is the operator's cutover")
    job = f"{lane}_job"
    url = webserver(context)
    going = runs_of(context, {"pipelineName": job, "statuses": GOING}, 1, url)
    if going:
        raise Refused(f"{job} already has run {going[0]['runId']} {going[0]['status']}")
    data = graphql(context, JOBS_QUERY, {}, url)
    repositories = (data.get("repositoriesOrError") or {}).get("nodes")
    if repositories is None:
        raise Unfinished(f"the Dagster webserver did not list its repositories: {data}")
    holding = [repo for repo in repositories if any(found["name"] == job for found in repo["jobs"])]
    if len(holding) != 1:
        raise Unfinished(f"{len(holding)} repositories hold {job}, not one")
    found = next(each for each in holding[0]["jobs"] if each["name"] == job)
    tags = {tag["key"]: tag["value"] for tag in found.get("runTags") or []}
    if not tags:
        raise Unfinished(f"Dagster lists no run tags of {job}: its run would take the default role")
    version = ",".join(sorted({node["opVersion"] for node in holding[0].get("assetNodes") or []
                               if job in node["jobNames"] and node.get("opVersion")}))
    if entry["scope"] == "whole":
        # Contract checks.launch.whole_per_day: the runs that succeeded under the job's code version spend its day (a
        # job with none: every run that succeeded); those that failed, under any version, are retried, a few.
        limit = context.contract["checks"]["launch"]["whole_per_day"]
        today = runs_of(context, {"pipelineName": job, "tags": [LAUNCHED_BY], "updatedAfter": context.now() - DAY_SECONDS},
                        limit["succeeded"] + limit["failed"] + 1, url)
        succeeded = [run["runId"] for run in today if run["status"] == "SUCCESS"
                     and (not version or {"key": CODE_VERSION_TAG, "value": version} in run["tags"])]
        failed = [run["runId"] for run in today if run["status"] in FAILED_STATUSES]
        if len(succeeded) >= limit["succeeded"]:
            raise Refused(f"{job} succeeded here in the last day under its code version ({', '.join(succeeded)}): a "
                          f"whole lane {limit['succeeded']} time(s) a day at most under each")
        if len(failed) >= limit["failed"]:
            raise Refused(f"{job} failed here {len(failed)} times in the last day ({', '.join(failed)}): at most "
                          f"{limit['failed']} failed runs a day; ask the coordinator")
    tags |= {OPERATOR_REASON_TAG: reason.strip(), LAUNCHED_BY["key"]: LAUNCHED_BY["value"]}
    if version:
        tags[CODE_VERSION_TAG] = version
    config = {}
    if entry["scope"] == "sido":
        config = {"ops": {lane: {"config": {"sido": args["sido"]}}}}
    elif entry["scope"] == "partition":
        tags[PARTITION_TAG] = args["sido"]
    if "max_cost_usd" in entry:
        # The approved cost (every whole lane's, a partition lane's when given) is a ceiling on its run's time, and a
        # retry would spend it again.
        tags["dagster/max_runtime"] = str(whole_run_seconds(lane, entry, context.contract))
        tags["dagster/max_retries"] = "0"
    if approved:
        tags[collect_lane.APPROVED_TAG] = reason.strip()
    if verify is not None:
        tags[collect_lane.VERIFY_SIDO_TAG] = verify
    params = {"selector": {"repositoryLocationName": holding[0]["location"]["name"], "repositoryName": holding[0]["name"],
                           "jobName": job},
              "runConfigData": config,
              "executionMetadata": {"tags": [{"key": key, "value": value} for key, value in sorted(tags.items())]}}
    launched = graphql(context, LAUNCH_MUTATION, {"params": params}, url).get("launchRun") or {}
    if launched.get("__typename") != "LaunchRunSuccess":
        raise Unfinished(f"Dagster did not launch {job}: {launched.get('__typename')} "
                         f"{launched.get('message') or launched.get('errors')}")
    run = launched["run"]
    yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "tags": tags, "config": config}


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
    if answer.get("__typename") != "RepositoryConnection":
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


# Each lane's materializations, newest first: the one query lanes-unproven reads.
LANES_QUERY = """query Lanes {
  assetNodes { assetKey { path } jobNames assetMaterializations(limit: 1) { timestamp } }
}"""
# The sensors that start a lane, by the names lanes.py and tile_lane.py give them.
LANE_SENSORS = ("_automation", "_files_automation", "_inputs")


def lanes_unproven(args, context):
    url = webserver(context)
    lanes = context.contract["collect"]["lanes"]
    assets, done = {}, set()
    for node in graphql(context, LANES_QUERY, {}, url).get("assetNodes") or []:
        for job in node.get("jobNames") or []:
            lane = job.removesuffix("_job")
            if job.endswith("_job") and lane in lanes:
                assets[lane] = assets.get(lane, 0) + 1
                if node.get("assetMaterializations"):
                    done.add(lane)
    sensors = {name: (status, default) for kind, name, _, _, status, default in runnable_instigators(context, url)
               if kind == "sensor"}
    unproven, stopped = [], []
    for lane in sorted(lanes):
        its = {lane + suffix: sensors[lane + suffix] for suffix in LANE_SENSORS if lane + suffix in sensors}
        idle = sorted(name for name, (status, _) in its.items() if status != "RUNNING")
        if lane in done and not idle:
            continue
        if lane not in done:
            unproven.append(lane)
        if idle:
            stopped.append(lane)
        yield {"lane": lane, "assets": assets.get(lane, 0), "succeeded": lane in done,
               "sensors": {name: {"status": status, "default": default} for name, (status, default) in sorted(its.items())}}
    yield {"lanes": len(lanes), "unproven": unproven, "stopped": stopped}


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
    minutes = bounded(args, "minutes", 1, 1440, 60)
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


METRIC_NAME = re.compile(r"^[A-Za-z0-9/_.#:-]{1,255}$")
METRIC_STATISTICS = ("Average", "Sum", "SampleCount", "Minimum", "Maximum")
METRIC_PERCENTILE = re.compile(r"^p(?:[0-9]{1,2}(?:\.[0-9]{1,2})?|100)$")


def metric_stats(args, context):
    namespace, metric = args.get("namespace"), args.get("metric")
    for key, value in (("namespace", namespace), ("metric", metric)):
        if not isinstance(value, str) or not METRIC_NAME.match(value):
            raise Refused(f"{key} is a CloudWatch name of 1 to 255 letters, digits and / _ . # : -")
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


def lake_snapshot(args, context):
    table = args.get("table")
    if table not in collect_lane.lakekeeper_declaration()["tables"]:
        raise Refused("table is one of the catalog's declared tables (config/lakekeeper-declaration.v1.json)")
    limit = bounded(args, "limit", 1, 100, 10)
    wanted = named(args, "property")
    held = args.get("held", False)
    if not isinstance(held, bool):
        raise Refused("held is true or false")
    uri, warehouse, token = catalog_token(context)
    config = catalog_get(context, token, f"{uri}/v1/config?{urllib.parse.urlencode({'warehouse': warehouse})}", "the catalog's config")
    prefix = (config.get("overrides") or {}).get("prefix") or (config.get("defaults") or {}).get("prefix")
    namespace, name = table.split(".", 1)
    path = "/".join(urllib.parse.quote(part, safe="") for part in filter(None, (prefix, "namespaces", namespace, "tables", name)))
    metadata = catalog_get(context, token, f"{uri}/v1/{path}", f"the catalog's {table}")["metadata"]
    current = metadata.get("current-snapshot-id")
    schema = next((schema for schema in metadata.get("schemas", []) if schema.get("schema-id") == metadata.get("current-schema-id")), {})
    snapshots = sorted(metadata.get("snapshots", []), key=lambda snapshot: snapshot["timestamp-ms"], reverse=True)
    yield {"table": table, "uuid": metadata.get("table-uuid"), "format_version": metadata.get("format-version"),
           "current_snapshot": current, "snapshots": len(snapshots), "schema_fields": len(schema.get("fields", [])),
           "updated": moment(metadata["last-updated-ms"]) if "last-updated-ms" in metadata else None}
    shown = [snapshot for snapshot in snapshots if wanted is None or wanted in (snapshot.get("summary") or {})][:limit]
    for snapshot in shown:
        yield {"snapshot": snapshot["snapshot-id"], "parent": snapshot.get("parent-snapshot-id"), "current": snapshot["snapshot-id"] == current,
               "committed_at": moment(snapshot["timestamp-ms"]), "summary": snapshot.get("summary") or {}}
    if held and current is None:
        raise Unfinished(f"{table} holds no current snapshot: its lane has not loaded it")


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
    groups = {}
    for page in s3.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
        for item in page.get("Contents", []):
            rest = item["Key"][len(prefix):].split("/")
            group = prefix + "/".join(rest[:depth]) + ("/" if len(rest) > depth else "")
            count, size = groups.get(group, (0, 0))
            groups[group] = (count + 1, size + item["Size"])
    for group, (count, size) in sorted(groups.items(), key=lambda entry: (-entry[1][1], entry[0]))[:limit]:
        yield {"prefix": group, "objects": count, "bytes": size}
    yield {"prefix": prefix, "total": True, "groups": len(groups), "objects": sum(count for count, _ in groups.values()),
           "bytes": sum(size for _, size in groups.values())}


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


def run_k6(command, env=None, sample_seconds=5):
    """(k6's exit code, its output, the busiest share of CPU in any sample): k6 runs while /proc/stat is sampled.

    ECS stops a task with SIGTERM to its first process, this one (a Spot reclaim gives two minutes, the task's stop
    timeout): it is passed on to k6, whose first one stops the test gracefully and still runs handleSummary.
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
    """The signed-in Gongzzang flow's: the site (the member app's redirect's origin) and the issuer, the login client's
    token and the load members' ids (the load clients' secret), their password (identity.secrets.load_members) and the
    site's Access service token (gongzzang_app.load_access_secret), for k6's environment alone."""
    secrets = context.client("secretsmanager")

    def held(name, what):
        try:
            return json.loads(secrets.get_secret_value(SecretId=name)["SecretString"])
        except Exception as error:  # noqa: BLE001 - not written yet: its stack has not run since it was declared
            raise Unfinished(f"{what} is not written yet ({type(error).__name__})") from None

    clients = held(platform["identity"]["secrets"]["load_clients"], "the load clients' secret")
    if not clients.get("login_token") or not clients.get("members"):
        raise Unfinished("the load clients' secret holds no login client or load member (infra/identity-zitadel)")
    password = held(platform["identity"]["secrets"]["load_members"], "the load members' password")["password"]
    access = held(platform["gongzzang_app"]["load_access_secret"], "the site's Access service token")
    app = json.loads(sign_in_app(flow, platform, context))
    site = urllib.parse.urlsplit(app["redirect_uri"])
    return json.dumps({"site": f"{site.scheme}://{site.netloc}", "issuer": app["issuer"], "login_token": clients["login_token"],
                       "members": clients["members"], "password": password,
                       "access": {"client_id": access["client_id"], "client_secret": access["client_secret"]}})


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
    if load["scenarios"][name]["flow"] == "gongzzang_member":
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
        code, output, busiest = context.run(command, {"K6_WEB_DASHBOARD": "true", "K6_WEB_DASHBOARD_HOST": "127.0.0.1",
                                                      "K6_WEB_DASHBOARD_EXPORT": str(dashboard), **environment})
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
           "k6_log": output.strip().splitlines()[-K6_LOG_LINES:]}


# The arguments each check takes; a key outside them is refused.
CHECKS = {
    "aws-describe": (aws_describe, ()),
    "ecs-events": (ecs_events, ("hours", "limit", "task")),
    "token-requests": (lambda args, context: token_requests.rows(bounded(args, "hours", 1, 168, 24), context,
                                                                 named(args, "client")), ("hours", "client")),
    "rightsizing": (rightsizing, ()),
    "secret-reads": (lambda args, context: secret_reads.rows(bounded(args, "hours", 1, 6, 1), context), ("hours",)),
    "cost": (cost, ("days",)),
    "dagster-runs": (dagster_runs, ("limit", "job", "lane", "statuses", "hours")),
    "code-changed-lanes": (code_changed_lanes, ()),
    "launch-run": (launch_run, ("lane", "sido", "reason", "approved", "verify_sido")),
    "launch-training": (launch_training, ("reason", "retry")),
    "instigators": (instigators, ("action", "name")),
    "lanes-unproven": (lanes_unproven, ()),
    "logs-query": (logs_query, ("log_group", "contains", "stream", "minutes", "limit")),
    "metric-stats": (metric_stats, ("namespace", "metric", "dimensions", "stats", "minutes", "period")),
    "asset-checks": (asset_checks, ("table", "lane", "check", "limit")),
    "lake-snapshot": (lake_snapshot, ("table", "limit", "property", "held")),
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

    def client(self, service):
        if self._client is None:
            import boto3

            self._client = lambda name: boto3.client(name, region_name=self.env["AWS_REGION"])
        return self._client(service)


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
