"""The quarter-hourly edge probe from outside Cloudflare (root ADR-0327; coordinator 2026-12-19, edge-probe.tf).

What it watches is config/public-services.v1.json, generated from the contracts (scripts/catalog/declared_definitions.py
`public_services`): every public service of the platform with its one health declaration. No service is named here.

Each run, for every enabled service, its health: a by-PNU Worker is read with the unchanged scripts/ops/by-pnu-edge-probe.py (its lanes' newest gate
  samples through the credential vendor's read-only alias, GET twice, as a user reads; a Worker with no sample is not
  cut over and gives no metric), any other service is asked its declared path and held to its declared status, and the
  tile gateway's current tiles are read as the web app reads them (probe_tiles).
It puts one metric per service (1 failing, 0 not) and the number it probed; CloudWatch alarms judge the change and tell
the alarm topic. No state is kept here, and no PNU leaves this function (the metrics name services).
"""

from __future__ import annotations

import importlib.util
import json
import math
import os
import pathlib
import tempfile

import boto3

ROOT = pathlib.Path(__file__).resolve().parent
GATE_SAMPLE_PREFIX = "control/by-pnu-gate-sample/"
SERVICES = ROOT / "config/public-services.v1.json"
# The service whose current tiles are read as well as its health (probe_tiles reads its block of the connection contract).
TILE_GATEWAY = "vector_tile_gateway"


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


def put_metrics(results: dict[str, list[str]], cloudwatch=None) -> None:
    namespace = os.environ["METRIC_NAMESPACE"]
    data = [{"MetricName": "ServiceFailed", "Dimensions": [{"Name": "Service", "Value": name}], "Value": 1.0 if failures else 0.0}
            for name, failures in sorted(results.items())]
    data.append({"MetricName": "ServicesProbed", "Value": float(len(results))})
    (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=namespace, MetricData=data)


def handler(event, context):
    probe = load_probe()
    with tempfile.TemporaryDirectory(prefix="edge-probe-") as directory:
        samples = fetch_samples(context.aws_request_id, pathlib.Path(directory))
        results = probe_services(probe, enabled_services(), samples)
    put_metrics(results)
    # The health failures are counted, not printed: a by-PNU read's path holds a PNU.
    for name, failures in sorted(results.items()):
        print(json.dumps({"service": name, "failed": bool(failures), "failures": len(failures)}, ensure_ascii=False), flush=True)
    return {"probed": len(results), "failed": sorted(name for name, failures in results.items() if failures)}
