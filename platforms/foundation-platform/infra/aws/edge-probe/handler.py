"""The quarter-hourly edge probe from outside Cloudflare (root ADR-0327; coordinator 2026-12-19, edge-probe.tf).

What it watches is config/public-services.v1.json, generated from the contracts (scripts/catalog/declared_definitions.py
`public_services`): every public service of the platform with its one health declaration. No service is named here.

Each run, for every enabled service:
- its health: a by-PNU Worker is read with the unchanged scripts/ops/by-pnu-edge-probe.py (its lanes' newest gate
  samples through the credential vendor's read-only alias, GET twice, as a user reads; a Worker with no sample is not
  cut over and gives no metric), any other service is asked its declared path and held to its declared status, and the
  tile gateway's current tiles are read as the web app reads them (probe_tiles);
- what its real requests met: the share of 5xx answers over the last hour and the last six against the contract's
  SLO (a multi-window burn rate), from CloudFront's own metrics for a service behind a front door and from Cloudflare's
  HTTP analytics for one that is not (when the analytics token slot holds a value).
It puts one metric per service (1 failing, 0 not) and the number it probed; CloudWatch alarms judge the change and tell
the alarm topic. No state is kept here, and no PNU leaves this function (the metrics name services).
"""

from __future__ import annotations

import datetime
import importlib.util
import json
import math
import os
import pathlib
import tempfile
import urllib.request

import boto3

ROOT = pathlib.Path(__file__).resolve().parent
GATE_SAMPLE_PREFIX = "control/by-pnu-gate-sample/"
SERVICES = ROOT / "config/public-services.v1.json"
POLICY = ROOT / "config/aws-platform.contract.json"
# The service whose current tiles are read as well as its health (probe_tiles reads its block of the connection contract).
TILE_GATEWAY = "vector_tile_gateway"
GRAPHQL = "https://api.cloudflare.com/client/v4/graphql"


def load_probe():
    spec = importlib.util.spec_from_file_location("by_pnu_edge_probe", ROOT / "scripts/ops/by-pnu-edge-probe.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def enabled_services() -> dict[str, dict]:
    return {name: service for name, service in json.loads(SERVICES.read_text(encoding="utf-8"))["services"].items()
            if service["enabled"]}


def newest_samples(keys: list[str]) -> dict[str, str]:
    """{lane: its newest gate sample's key}: the keys are control/by-pnu-gate-sample/<lane>/<sortable name>."""

    newest: dict[str, str] = {}
    for key in keys:
        lane = key.removeprefix(GATE_SAMPLE_PREFIX).partition("/")[0]
        if lane:
            newest[lane] = max(newest.get(lane, ""), key)
    return newest


def fetch_samples(run_id: str, directory: pathlib.Path, lambda_client=None, s3_factory=None) -> dict[str, str]:
    """{lane: local file} of every lane's newest gate sample, read with the vendor's temporary read-only credentials."""

    lambda_client = lambda_client or boto3.client("lambda")
    function, _, alias = os.environ["VEND_FUNCTION"].rpartition(":")
    answer = json.loads(lambda_client.invoke(
        FunctionName=f"{function}:{alias}",
        Payload=json.dumps({"call": "credentials", "lane": alias, "run_id": run_id}).encode(),
    )["Payload"].read())
    reader = answer.get("reader")
    if not reader:
        # A refusal names codes, an inert answer the slot's name: never a value.
        raise RuntimeError(f"the vendor's {alias} alias gave no reader: {answer.get('refused') or answer.get('inert') or sorted(answer)}")
    s3 = (s3_factory or boto3.client)(
        "s3", endpoint_url=f"https://{answer['account_id']}.r2.cloudflarestorage.com", region_name="auto",
        aws_access_key_id=reader["access_key_id"], aws_secret_access_key=reader["secret_access_key"],
        aws_session_token=reader["session_token"])
    keys = [item["Key"] for page in s3.get_paginator("list_objects_v2").paginate(Bucket=answer["bucket"], Prefix=GATE_SAMPLE_PREFIX)
            for item in page.get("Contents", [])]
    samples = {}
    for lane, key in sorted(newest_samples(keys).items()):
        samples[lane] = str(directory / f"{lane}.json")
        s3.download_file(answer["bucket"], key, samples[lane])
    return samples


def probe_services(probe, services: dict[str, dict], samples: dict[str, str]) -> dict[str, list[str]]:
    """{service: its health failures} for every service given; a by-PNU Worker none of whose lanes has a sample is not
    cut over and is left out (no metric, so its alarm stays as it was)."""

    for lane, path in samples.items():
        os.environ[probe.sample_variable(lane)] = path
    contract = probe.load(probe.CONTRACT)
    results = {}
    for name, service in sorted(services.items()):
        health = service["health"]
        one = probe.Probe(contract, f"https://{service['hostname']}")
        if health["kind"] == "by-pnu":
            one.worker(health["lane"])
            if not (one.probed or one.failures):
                continue
        else:
            status, _, body = one.get(health["path"])
            if status != health["status"]:
                one.fail(f"GET {health['path']} answered {status or body.decode(errors='replace')}, not {health['status']}")
        if name == TILE_GATEWAY:
            one.failures.extend(probe_tiles(probe))
        results[name] = one.failures
    return results


def tile_of(lon: float, lat: float, z: int) -> tuple[int, int]:
    """The web-mercator tile under a point (the load test's tileOf)."""

    scale = 2 ** z
    return int((lon + 180) / 360 * scale), int((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * scale)


def probe_tiles(probe) -> list[str]:
    """The tile gateway's current tiles: the hosts, the manifest's place and the box come from the contracts the load
    test reads."""

    contract = probe.load(probe.CONTRACT)
    load = probe.load(probe.PLATFORM / "config/load-test.contract.json")
    door = probe.load(probe.PLATFORM / "config/cdn-front-door.contract.json")["doors"][load["tile_manifest"]["door"]]
    gateway = contract[TILE_GATEWAY]
    page = probe.Probe(contract, f"https://{door['public_hostname']}")
    tiles = probe.Probe(contract, f"https://{gateway['public_hostname']}")
    status, _, body = page.get(load["tile_manifest"]["path"])
    try:
        units = json.loads(body)["publication_units"] if status == 200 else None
    except (ValueError, KeyError):
        units = None
    if not units:
        tiles.fail(f"the runtime manifest answered {status or body.decode(errors='replace')} without publication units")
        return tiles.failures
    relay = f"https://{door['public_hostname']}{load['tile_manifest']['relay_prefix']}"
    west, south, east, north = load["sampling"]["bbox"]
    for name, unit in sorted(units.items()):
        template = unit["source"]["tiles_url_template"]
        if not template.startswith(f"{relay}/"):
            tiles.fail(f"unit {name}'s tiles are not behind the relay {relay}: {template}")
            continue
        z = next(iter(unit["layers"].values()))["tile_min_zoom"]
        x, y = tile_of((west + east) / 2, (south + north) / 2, z)
        path = template.removeprefix(relay).replace("{z}", str(z)).replace("{x}", str(x)).replace("{y}", str(y))
        tiles.hold(path, gateway["content_type"], lambda answer: None if answer[2] else "an empty body")
    return tiles.failures


def burn_failures(totals: dict[str, dict[int, tuple[float, float]]], slo: dict) -> dict[str, list[str]]:
    """{service: the windows it burns its error budget too fast in}, from {service: {window hours: (requests, 5xx)}}.
    A window with fewer than min_requests requests says nothing (a quiet hour's one 5xx is not an outage)."""

    budget = 1 - slo["objective"]
    failures = {}
    for name, windows in totals.items():
        failures[name] = []
        for window in slo["windows"]:
            requests, errors = windows.get(window["hours"], (0.0, 0.0))
            if requests < slo["min_requests"]:
                continue
            rate = errors / requests / budget
            if rate >= window["burn_rate"]:
                failures[name].append(f"{errors:.0f} of {requests:.0f} requests answered 5xx in {window['hours']} h: "
                                      f"burn rate {rate:.1f}, at most {window['burn_rate']}")
    return failures


def cloudfront_totals(services: dict[str, dict], hours: list[int], now: datetime.datetime,
                      cloudfront=None, cloudwatch=None) -> dict[str, dict[int, tuple[float, float]]]:
    """{service: {hours: (requests, 5xx)}} of every service behind a front door, from the distribution's own minute
    metrics (CloudFront's default metrics, in us-east-1 only: Requests and 5xxErrorRate, a percent)."""

    doors = {service["hostname"]: name for name, service in services.items() if service.get("door")}
    if not doors:
        return {}
    cloudfront = cloudfront or boto3.client("cloudfront")
    distributions = {}
    for page in cloudfront.get_paginator("list_distributions").paginate():
        for item in page.get("DistributionList", {}).get("Items", []):
            for alias in item.get("Aliases", {}).get("Items", []):
                if alias in doors:
                    distributions[doors[alias]] = item["Id"]
    queries = []
    for index, (name, distribution) in enumerate(sorted(distributions.items())):
        dimensions = [{"Name": "DistributionId", "Value": distribution}, {"Name": "Region", "Value": "Global"}]
        for metric, stat in (("Requests", "Sum"), ("5xxErrorRate", "Average")):
            queries.append({"Id": f"{'r' if stat == 'Sum' else 'e'}{index}", "Label": name, "ReturnData": True,
                            "MetricStat": {"Metric": {"Namespace": "AWS/CloudFront", "MetricName": metric,
                                                      "Dimensions": dimensions}, "Period": 60, "Stat": stat}})
    if not queries:
        return {}
    cloudwatch = cloudwatch or boto3.client("cloudwatch", region_name="us-east-1")
    series: dict[str, dict] = {}
    for page in cloudwatch.get_paginator("get_metric_data").paginate(
            MetricDataQueries=queries, StartTime=now - datetime.timedelta(hours=max(hours)), EndTime=now):
        for result in page["MetricDataResults"]:
            series.setdefault(result["Id"], {}).update(zip(result["Timestamps"], result["Values"], strict=True))
    totals = {}
    for index, name in enumerate(sorted(distributions)):
        requests, rates = series.get(f"r{index}", {}), series.get(f"e{index}", {})
        totals[name] = {window: (sum(count for at, count in requests.items() if at >= now - datetime.timedelta(hours=window)),
                                 sum(count * rates.get(at, 0.0) / 100 for at, count in requests.items()
                                     if at >= now - datetime.timedelta(hours=window)))
                        for window in hours}
    return totals


ANALYTICS = """query($zone: string, %s) { viewer { zones(filter: {zoneTag: $zone}) { %s } } }"""


def cloudflare_totals(services: dict[str, dict], hours: list[int], now: datetime.datetime, credential: str,
                      post=None) -> dict[str, dict[int, tuple[float, float]]]:
    """{service: {hours: (requests, 5xx)}} of every service not behind a front door, from Cloudflare's HTTP analytics
    (httpRequestsAdaptiveGroups, every plan) of the visitors' requests to its hostname. `credential` is
    "<zone id>:<token>", the token holding Analytics Read alone."""

    hosts = {service["hostname"]: name for name, service in services.items() if not service.get("door")}
    if not hosts:
        return {}
    zone, _, token = credential.partition(":")
    variables = {"zone": zone}
    for window in hours:
        variables[f"w{window}"] = {"datetime_geq": (now - datetime.timedelta(hours=window)).strftime("%Y-%m-%dT%H:%M:%SZ"),
                                   "datetime_lt": now.strftime("%Y-%m-%dT%H:%M:%SZ"), "requestSource": "eyeball",
                                   "clientRequestHTTPHost_in": sorted(hosts)}
    query = ANALYTICS % (", ".join(f"$w{w}: filter" for w in hours), " ".join(
        f"w{w}: httpRequestsAdaptiveGroups(limit: 5000, filter: $w{w}) "
        "{ count dimensions { clientRequestHTTPHost edgeResponseStatus } }" for w in hours))
    request = urllib.request.Request(GRAPHQL, data=json.dumps({"query": query, "variables": variables}).encode(),
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    answer = (post or (lambda r: json.loads(urllib.request.urlopen(r, timeout=30).read())))(request)
    if answer.get("errors"):
        raise RuntimeError(f"Cloudflare analytics refused the query: {[e.get('message') for e in answer['errors']]}")
    zone_data = answer["data"]["viewer"]["zones"][0]
    totals = {name: {} for name in hosts.values()}
    for window in hours:
        for name in hosts.values():
            totals[name][window] = (0.0, 0.0)
        for group in zone_data[f"w{window}"]:
            name = hosts.get(group["dimensions"]["clientRequestHTTPHost"])
            if name is None:
                continue
            requests, errors = totals[name][window]
            totals[name][window] = (requests + group["count"],
                                    errors + (group["count"] if group["dimensions"]["edgeResponseStatus"] >= 500 else 0))
    return totals


def analytics_credential(secrets=None) -> str | None:
    """The analytics token slot's value, None while the slot is empty (the services not behind a door then give their
    health alone)."""

    secrets = secrets or boto3.client("secretsmanager")
    try:
        return secrets.get_secret_value(SecretId=os.environ["ANALYTICS_SECRET"])["SecretString"] or None
    except secrets.exceptions.ResourceNotFoundException:
        return None


def put_metrics(results: dict[str, list[str]], cloudwatch=None) -> None:
    namespace = os.environ["METRIC_NAMESPACE"]
    data = [{"MetricName": "ServiceFailed", "Dimensions": [{"Name": "Service", "Value": name}], "Value": 1.0 if failures else 0.0}
            for name, failures in sorted(results.items())]
    data.append({"MetricName": "ServicesProbed", "Value": float(len(results))})
    (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=namespace, MetricData=data)


def handler(event, context):
    probe = load_probe()
    services = enabled_services()
    slo = json.loads(POLICY.read_text(encoding="utf-8"))["edge_probe"]["slo"]
    with tempfile.TemporaryDirectory(prefix="edge-probe-") as directory:
        samples = fetch_samples(context.aws_request_id, pathlib.Path(directory))
        results = probe_services(probe, services, samples)
    now = datetime.datetime.now(datetime.UTC).replace(second=0, microsecond=0)
    hours = [window["hours"] for window in slo["windows"]]
    totals = cloudfront_totals(services, hours, now)
    if credential := analytics_credential():
        totals.update(cloudflare_totals(services, hours, now, credential))
    burns = burn_failures(totals, slo)
    for name, failures in burns.items():
        results.setdefault(name, []).extend(failures)
    put_metrics(results)
    # The health failures are counted, not printed: a by-PNU read's path holds a PNU.
    for name, failures in sorted(results.items()):
        print(json.dumps({"service": name, "failed": bool(failures), "failures": len(failures),
                          "burn": burns.get(name, [])}, ensure_ascii=False), flush=True)
    return {"probed": len(results), "failed": sorted(name for name, failures in results.items() if failures)}
