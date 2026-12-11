"""A production check (root ADR-0648): one declared check of the platform, run in the check task, its result as JSON
lines in the check's log group.

The launcher (infra/aws check.tf) starts the task with this file as its entry point and two arguments, nothing else:
the check's name, one of the contract's checks.names, and its arguments, one JSON object as a string. This file checks
both again, runs the check with the task role's reads (the platform's one reader policy, contract reader) and prints
one JSON line per row, then the verdict `{"check": <name>, "ok": <bool>, "rows": <n>}`. It exits 0 when the check ran,
1 when it could not finish (the verdict says why) and 2 when it was refused. Every line passes through redact
(orchestration/dags/redact.py), so a credential's shape in a log line a query returns never leaves the task.

The private repository's collect run reads these lines (its role reads this group alone) into its run summary and
artifact, where a worker reads them with gh.

- aws-describe: the platform cluster's services (desired, running and pending counts, rollout states, task
  definition) and the CloudWatch alarms in ALARM. No arguments.
- service-metrics: each ECS service of one cluster (`cluster`: the platform's, the default, or Lakekeeper prod's) with its
  task size and the busiest its tasks' CPU and memory were, in percent of that size, over the last `days` (1-60, default
  14): AWS/ECS CPUUtilization and MemoryUtilization (free service metrics, no Container Insights), the Maximum of each
  hour, and when that busiest hour was and when the first hour with data was. A task size comes from this measurement.
- dagster-runs: the newest runs from the Dagster webserver's GraphQL (`limit` 1-100, `job`, `lane`, `statuses`,
  `hours` 1-720), with this file's one query text, which holds no mutation: it changes nothing.
- logs-query: the newest lines of one of the reader's log groups (contract reader.log_groups, by exact name) that
  contain a text (`log_group`, `contains`, `stream`: a text the line's stream name contains, `minutes` 1-1440,
  `limit` 1-1000), by this file's own Logs Insights query: a caller's query could reshape a secret past redact
  (replace, substr, concat), so none is taken.
- lake-snapshot: one declared table's metadata from the Lakekeeper catalog (`table`, one of the generated declaration's,
  `limit` 1-100 snapshots, `property`: only the snapshots whose summary has it), read as the check task's reader
  principal (contract checks.catalog_principal), which selects every declared table and writes none: the table's
  current snapshot and schema, then its snapshots newest first with their summaries. Nothing reads a row.
- load-test (root ADR-0649): one instance of a load test scenario of config/load-test.contract.json (`scenario`; the
  launcher adds `instance`, `instances`, `start_at` and `run`, its execution's name), run by k6 (the image's, pinned
  in tools/technology-versions.contract.json) on orchestration/load/read-paths.js as execution segment
  instance/instances, from start_at (epoch milliseconds, so every instance starts together). It prints each metric of
  k6's summary, the browser's rows on the browser's instance (contract checks.load.browser), then the instance's
  verdict: k6's exit, whether the SLO held, the busiest the task's CPU was (a load generator at its ceiling measures
  itself), the files it put under the run's prefix (checks.load.results: the summary, every sample, k6's web dashboard
  report, the browser's rows, video and trace) and the last lines k6 logged. It runs in its own task (contract
  checks.load: a role that only puts those files, a public address), so it reaches nothing else of the platform's.
"""

import base64
import datetime
import json
import math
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

# The shared redaction (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "dags"))
from redact import redact  # noqa: E402

# The lanes' Lakekeeper client names (parameters, the declaration), the same text the catalog's stack writes.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import collect_lane  # noqa: E402

PLATFORM_ROOT = pathlib.Path(__file__).resolve().parents[3]
CONTRACT = PLATFORM_ROOT / "config" / "aws-platform.contract.json"
REFUSED = 2
FAILED = 1
NAME = re.compile(r"^[A-Za-z0-9_.-]{1,128}$")
# A text a log line or its stream's name contains: no quote, backslash or line break, so it stays one string literal.
LITERAL = re.compile(r'^[^"\\\r\n]{1,200}$')
# Dagster 1.13's DagsterRunStatus.
STATUSES = ("QUEUED", "NOT_STARTED", "MANAGED", "STARTING", "STARTED", "SUCCESS", "FAILURE", "CANCELING", "CANCELED")
LANE_TAG = "perfectory-platform/lane"
# The one GraphQL text this file sends: a query, never a mutation.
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
LAKEKEEPER_PROD_CONTRACT = PLATFORM_ROOT / "config" / "lakekeeper-prod.contract.json"
LOAD_CONTRACT = PLATFORM_ROOT / "config" / "load-test.contract.json"
LOAD_SCRIPT = PLATFORM_ROOT / "orchestration" / "load" / "read-paths.js"
BROWSER_SCRIPT = PLATFORM_ROOT / "orchestration" / "load" / "browser.cjs"
CONNECTIONS_CONTRACT = PLATFORM_ROOT / "config" / "r2-connections.contract.json"
DOORS_CONTRACT = PLATFORM_ROOT / "config" / "cdn-front-door.contract.json"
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


def aws_describe(args, context):
    ecs, cluster = context.client("ecs"), context.env["CHECK_CLUSTER"]
    services = [arn for page in ecs.get_paginator("list_services").paginate(cluster=cluster) for arn in page["serviceArns"]]
    for start in range(0, len(services), 10):
        for service in ecs.describe_services(cluster=cluster, services=services[start:start + 10])["services"]:
            yield {"service": service["serviceName"], "desired": service["desiredCount"], "running": service["runningCount"],
                   "pending": service["pendingCount"], "task_definition": service["taskDefinition"].rsplit("/", 1)[-1],
                   "rollouts": [deployment.get("rolloutState") for deployment in service.get("deployments", [])]}
    for page in context.client("cloudwatch").get_paginator("describe_alarms").paginate(StateValue="ALARM"):
        for alarm in page.get("MetricAlarms", []) + page.get("CompositeAlarms", []):
            yield {"alarm": alarm["AlarmName"], "since": str(alarm["StateUpdatedTimestamp"]), "reason": alarm.get("StateReason")}


METRICS = (("CPUUtilization", "cpu"), ("MemoryUtilization", "memory"))


def service_metrics(args, context):
    ecs, platform = context.client("ecs"), context.env["CHECK_CLUSTER"]
    clusters = (platform, json.loads(LAKEKEEPER_PROD_CONTRACT.read_text(encoding="utf-8"))["name"])
    cluster = args.get("cluster", platform)
    if cluster not in clusters:
        raise Refused(f"cluster is one of {', '.join(clusters)}")
    days = bounded(args, "days", 1, 60, 14)
    end = datetime.datetime.fromtimestamp(int(context.now()) // 3600 * 3600, datetime.timezone.utc)
    services = [arn for page in ecs.get_paginator("list_services").paginate(cluster=cluster) for arn in page["serviceArns"]]
    cloudwatch = context.client("cloudwatch")
    for start in range(0, len(services), 10):
        for service in ecs.describe_services(cluster=cluster, services=services[start:start + 10])["services"]:
            name = service["serviceName"]
            task = ecs.describe_task_definition(taskDefinition=service["taskDefinition"])["taskDefinition"]
            # A query's Id starts with a lower-case letter (GetMetricData), so it is the row's key, not the metric's name.
            queries = [{"Id": key, "ReturnData": True, "MetricStat": {"Stat": "Maximum", "Period": 3600, "Metric": {
                "Namespace": "AWS/ECS", "MetricName": metric,
                "Dimensions": [{"Name": "ClusterName", "Value": cluster}, {"Name": "ServiceName", "Value": name}]}}}
                       for metric, key in METRICS]
            points = {key: [] for _, key in METRICS}
            request = {"MetricDataQueries": queries, "StartTime": end - datetime.timedelta(days=days), "EndTime": end}
            while True:
                answer = cloudwatch.get_metric_data(**request)
                for result in answer["MetricDataResults"]:
                    points[result["Id"]] += zip(result["Timestamps"], result["Values"], strict=True)
                if not answer.get("NextToken"):
                    break
                request["NextToken"] = answer["NextToken"]
            row = {"service": name, "task_definition": task["family"] + ":" + str(task["revision"]),
                   "cpu": task.get("cpu"), "memory": task.get("memory"), "days": days,
                   "first_hour": min((str(when) for when, _ in points["cpu"]), default=None)}
            for _, key in METRICS:
                busiest = max(points[key], key=lambda point: point[1], default=(None, None))
                row[f"{key}_max_percent"], row[f"{key}_max_at"] = busiest[1], busiest[0] and str(busiest[0])
            yield row


def webserver(context):
    """The webserver task's address: the one running task of its service (no DNS name of its own)."""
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
    body = json.dumps({"query": RUNS_QUERY, "variables": {"filter": run_filter, "limit": limit}}).encode()
    request = urllib.request.Request(webserver(context), data=body, headers={"Content-Type": "application/json"})
    try:
        with context.urlopen(request, timeout=60) as response:
            answer = json.loads(response.read())
    except OSError as error:
        raise Unfinished(f"the Dagster webserver did not answer: {error}") from None
    runs = (answer.get("data") or {}).get("runsOrError") or {}
    if runs.get("__typename") != "Runs":
        raise Unfinished(f"the Dagster webserver answered {runs.get('__typename')}: {runs.get('message') or answer.get('errors')}")
    for run in runs["results"]:
        yield {"run": run["runId"], "job": run["jobName"], "status": run["status"], "started": run["startTime"],
               "ended": run["endTime"], "tags": {tag["key"]: tag["value"] for tag in run["tags"]}}


def logs_query_text(contains, stream, limit):
    """The one query logs-query runs: lines that contain the text, newest first."""
    match = f'@message like "{contains}"' + (f' and @logStream like "{stream}"' if stream else "")
    return f"fields @timestamp, @logStream, @message | filter {match} | sort @timestamp desc | limit {limit}"


def logs_query(args, context):
    groups = context.contract["reader"]["log_groups"]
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


def lake_snapshot(args, context):
    table = args.get("table")
    if table not in collect_lane.lakekeeper_declaration()["tables"]:
        raise Refused("table is one of the catalog's declared tables (config/lakekeeper-declaration.v1.json)")
    limit = bounded(args, "limit", 1, 100, 10)
    wanted = named(args, "property")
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


def k6_seconds(text):
    """A k6 duration ("1m", "15s", "1m30s", "500ms") in seconds, as the k6 script reads it."""
    units = {"ms": 0.001, "s": 1, "m": 60, "h": 3600}
    return sum(float(value) * units[unit] for value, unit in re.findall(r"(\d+(?:\.\d+)?)(ms|s|m|h)", str(text)))


def stage_ends(scenario):
    """Where each stage ends, in seconds from the scenario's start (one stage for a scenario of one rate)."""
    ends, total = [], 0.0
    for stage in scenario.get("stages") or [{"duration": scenario["duration"]}]:
        total += k6_seconds(stage["duration"])
        ends.append(total)
    return ends


def browser_plan(load, platform, name, instance, start_at, out):
    """The browser's plan when this instance runs it (checks.load.browser), else None.

    Everything the browser script needs, from the contracts: the page, our hosts (the gateways and the page's door),
    the scenario's start, stages and end, and the look's steps by their journey names.
    """
    browser = platform["checks"]["load"]["browser"]
    if name not in browser["scenarios"] or instance != browser["instance"]:
        return None
    look = load["browser"]
    connections = json.loads(CONNECTIONS_CONTRACT.read_text(encoding="utf-8"))
    doors = json.loads(DOORS_CONTRACT.read_text(encoding="utf-8"))
    page_host = doors["doors"][load["tile_manifest"]["door"]]["public_hostname"]
    # What the browser waits for: the gateways, and the page's door where the preview relays them (the relay's first
    # segment: tiles, parcels and buildings alike) and serves the manifest; not the preview's own API, which has no
    # backend there.
    relay = "/" + load["tile_manifest"]["relay_prefix"].strip("/").split("/")[0] + "/"
    watch = [f"https://{connections[gateway]['public_hostname']}/"
             for gateway in ("vector_tile_gateway", "parcel_by_pnu_gateway", "building_by_pnu_gateway")]
    watch += [f"https://{page_host}{relay}", f"https://{page_host}{load['tile_manifest']['path']}"]
    expected = sorted({status for kind in load["slo"]["kinds"].values() for status in kind["expected_statuses"]})
    ends = stage_ends(load["scenarios"][name])
    names = load["flows"]["journey"]["steps"]
    return {"scenario": name, "url": f"https://{page_host}{look['page_path']}", "watch": watch, "expected_statuses": expected,
            "start_at_ms": int(start_at * 1000), "end_at_ms": int((start_at + ends[-1]) * 1000),
            "stage_ends_ms": [int(end * 1000) for end in ends], "steps": [[key, names[key]] for key in look["steps"]],
            "viewport": look["viewport"], "zoom_in": look["zoom_in"], "zoom_out_levels": look["zoom_out_levels"],
            "pan_share": look["pan_share"], "think_seconds": look["think_seconds"], "settle_ms": look["settle_ms"],
            "step_timeout_ms": look["step_timeout_ms"], "out": str(out), "stop": str(out.parent / "stop")}


def share(shared, plan, context):
    """Hand the browser container its script and its plan, or tell it to skip (checks.load.browser).

    The volume is root's until the browser container opens it (it runs as root, this one as dagster): wait for that.
    """
    deadline = context.now() + 60
    while not os.access(shared, os.W_OK):
        if context.now() >= deadline:
            raise Unfinished(f"the shared volume {shared} is not writable")
        context.sleep(1)
    if plan is not None:
        (shared / BROWSER_SCRIPT.name).write_text(BROWSER_SCRIPT.read_text(encoding="utf-8"), encoding="utf-8")
    written = shared / "browse.json.part"
    written.write_text(json.dumps(plan if plan is not None else {"skip": True}), encoding="utf-8")
    written.replace(shared / "browse.json")


def browser_rows(out, wait_seconds, context):
    """The browser's rows once it is done (its done.json), waiting at most wait_seconds; and what done.json says."""
    deadline = context.now() + wait_seconds
    done = out / "done.json"
    while not done.is_file() and context.now() < deadline:
        context.sleep(5)
    ended = json.loads(done.read_text(encoding="utf-8")) if done.is_file() else {"error": f"not done within {wait_seconds} s"}
    rows = []
    if (out / "rows.jsonl").is_file():
        rows = [json.loads(line) for line in (out / "rows.jsonl").read_text(encoding="utf-8").splitlines() if line.strip()]
    return rows, ended


def percentile(values, share):
    """The nearest-rank percentile of a list of numbers."""
    ordered = sorted(values)
    return ordered[max(0, min(len(ordered) - 1, math.ceil(len(ordered) * share) - 1))] if ordered else None


def browser_table(rows):
    """The browser's rows of the owner's table: per step and stage, how many, the median, p95, p99 and the ok share."""
    groups = {}
    for row in rows:
        groups.setdefault((row["step"], row["stage"]), []).append(row)
    for (step, stage), group in sorted(groups.items(), key=lambda item: (int(item[0][1]), item[0][0])):
        times = [row["ms"] for row in group]
        yield {"browser": step, "stage": stage, "count": len(group), "p50_ms": percentile(times, 0.5),
               "p95_ms": percentile(times, 0.95), "p99_ms": percentile(times, 0.99),
               "ok_rate": round(sum(1 for row in group if row["ok"]) / len(group), 4)}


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
    # The load task's shared volume (its task definition's LOAD_SHARED): the browser container waits on it.
    shared = pathlib.Path(context.env["LOAD_SHARED"]) if context.env.get("LOAD_SHARED") else None
    browser_out = shared / "browser" if shared else None
    plan = browser_plan(load, platform, name, instance, start_at, browser_out) if shared else None
    if shared:
        share(shared, plan, context)
    now = context.now()
    if start_at > now:
        context.sleep(start_at - now)
    own, sequence = segment(instance, instances)
    with tempfile.TemporaryDirectory() as directory:
        summary = pathlib.Path(directory) / "summary.json"
        # Every sample as k6 takes it (its csv output, gzipped by the file's name), so an instance stopped part way
        # still has its samples up to the stop beside its summary.
        stream = pathlib.Path(directory) / f"{name}-{instance}.csv.gz"
        # k6's web dashboard, served to this task alone and exported as one HTML report at the end.
        dashboard = pathlib.Path(directory) / "dashboard.html"
        command = ["k6", "run", "--quiet", "--no-color", "--no-usage-report", "--execution-segment", own,
                   "--execution-segment-sequence", sequence, "--out", f"csv={stream}", "-e", f"SCENARIO={name}",
                   "-e", f"INSTANCES={instances}", "-e", f"SUMMARY_PATH={summary}", str(LOAD_SCRIPT)]
        code, output, busiest = context.run(command, {"K6_WEB_DASHBOARD": "true", "K6_WEB_DASHBOARD_HOST": "127.0.0.1",
                                                      "K6_WEB_DASHBOARD_EXPORT": str(dashboard)})
        if plan is not None:
            # k6 has ended (its scenario's end, its budget or a stop): the browser ends its look too.
            (shared / "stop").write_text("k6 ended", encoding="utf-8")
        browsed, ended = (browser_rows(browser_out, platform["checks"]["load"]["browser"]["wait_seconds"], context)
                          if plan is not None else ([], None))
        files = [(path.name, path) for path in (summary, stream, dashboard) if path.is_file()]
        if plan is not None:
            files += [(f"browser/{path.relative_to(browser_out).as_posix()}", path)
                      for path in sorted(browser_out.rglob("*")) if path.is_file()]
        keys, upload_error = upload(files, run, instance, platform, context) if run else ([], None)
        if code not in K6_ENDED or not summary.is_file():
            raise Unfinished(f"k6 exited {code}: {' | '.join(output.strip().splitlines()[-3:])}")
        result = json.loads(summary.read_text(encoding="utf-8"))
        streamed = stream.stat().st_size if stream.is_file() else None
    for metric, value in sorted(result["metrics"].items()):
        yield {"instance": instance, "metric": metric, **value}
    for row in browser_table(browsed):
        yield {"instance": instance, **row}
    yield {"instance": instance, "scenario": name, "segment": own, "k6_exit": code, "ended": K6_ENDED[code],
           "slo_held": result["slo_held"], "duration_ms": result["state"].get("testRunDurationMs"), "cpu_busiest": busiest,
           "stream_bytes": streamed, "uploaded": keys, "upload_error": upload_error, "browser": ended,
           "k6_log": output.strip().splitlines()[-K6_LOG_LINES:]}


# The arguments each check takes; a key outside them is refused.
CHECKS = {
    "aws-describe": (aws_describe, ()),
    "service-metrics": (service_metrics, ("cluster", "days")),
    "dagster-runs": (dagster_runs, ("limit", "job", "lane", "statuses", "hours")),
    "logs-query": (logs_query, ("log_group", "contains", "stream", "minutes", "limit")),
    "lake-snapshot": (lake_snapshot, ("table", "limit", "property")),
    "load-test": (load_test, ("scenario", "instance", "instances", "start_at", "run")),
}


class Context:
    """What a check reaches: AWS (the task role), the webserver, the clock, k6."""

    def __init__(self, env, platform, client=None, urlopen=urllib.request.urlopen, now=time.time, sleep=time.sleep, run=run_k6):
        self.env, self.contract, self.urlopen, self.now, self.sleep, self.run = env, platform, urlopen, now, sleep, run
        self._client = client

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
