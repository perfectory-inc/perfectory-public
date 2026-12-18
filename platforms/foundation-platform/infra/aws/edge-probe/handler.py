"""The quarter-hourly edge probe from outside Cloudflare (root ADR-0327; coordinator 2026-12-18, edge-probe.tf).

Each run takes the newest gate sample of every cut-over by-PNU lane through the credential vendor's read-only alias
(the one the Worker deploy's smoke reads them through), reads every by-PNU Worker on its production hostname with the
unchanged scripts/ops/by-pnu-edge-probe.py (GET twice, as a user reads), and puts one metric per lane (1 failed, 0
passed) and the number of lanes probed. One more lane, TILE_LANE, reads the map's current tiles on the tile gateway's
public host as the web app does: the runtime manifest from the page that serves it, then one tile of every publication
unit's active release, at its layer's lowest tile zoom under the middle of the load test's sampling box (a sampling
input, not a place), each held to 200, the gateway's content type and a body. While the data API is on, DATA_API_LANE
reads its 시도 list through the API edge (DATA_API_URL) as a product's BFF asks it. CloudWatch alarms judge the change and
tell the alarm topic: no state is kept here, and no PNU leaves this function (the metrics name lanes).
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


def load_probe():
    spec = importlib.util.spec_from_file_location("by_pnu_edge_probe", ROOT / "scripts/ops/by-pnu-edge-probe.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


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


def probe_lanes(probe, samples: dict[str, str]) -> dict[str, list[str]]:
    """{worker lane: its failures} for every by-PNU Worker with a cut-over lane; a Worker none of whose lanes has a
    sample is not cut over and is left out (no metric, so its alarm stays as it was)."""

    for lane, path in samples.items():
        os.environ[probe.sample_variable(lane)] = path
    contract = probe.load(probe.CONTRACT)
    results = {}
    for lane, hostname in probe.production_workers(contract):
        one = probe.Probe(contract, f"https://{hostname}")
        one.worker(lane)
        if one.probed or one.failures:
            results[lane] = one.failures
    return results


def tile_of(lon: float, lat: float, z: int) -> tuple[int, int]:
    """The web-mercator tile under a point (the load test's tileOf)."""

    scale = 2 ** z
    return int((lon + 180) / 360 * scale), int((1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2 * scale)


def probe_tiles(probe) -> list[str]:
    """The tile lane's failures: the hosts, the manifest's place and the box come from the contracts the load test reads."""

    contract = probe.load(probe.CONTRACT)
    load = probe.load(probe.PLATFORM / "config/load-test.contract.json")
    door = probe.load(probe.PLATFORM / "config/cdn-front-door.contract.json")["doors"][load["tile_manifest"]["door"]]
    gateway = contract["vector_tile_gateway"]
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
    data = [{"MetricName": "LaneFailed", "Dimensions": [{"Name": "Lane", "Value": lane}], "Value": 1.0 if failures else 0.0}
            for lane, failures in sorted(results.items())]
    data.append({"MetricName": "LanesProbed", "Value": float(len(results))})
    (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=namespace, MetricData=data)


def regions_problem(answer) -> str | None:
    """Why a /v1/regions answer lists no 시도, or None."""

    try:
        regions = json.loads(answer[2]).get("regions")
    except (ValueError, AttributeError):
        regions = None
    return None if regions else "no regions in the answer"


def probe_data_api(probe, base_url: str) -> list[str]:
    """The data API lane's failures: the 시도 list with no parent, which reads the task's registry copy behind the edge, the
    tunnel and Access, so a task that is down or has no copy fails it too."""

    one = probe.Probe(probe.load(probe.CONTRACT), base_url)
    one.hold("/v1/regions", "application/json", regions_problem)
    return one.failures


def handler(event, context):
    probe = load_probe()
    with tempfile.TemporaryDirectory(prefix="edge-probe-") as directory:
        samples = fetch_samples(context.aws_request_id, pathlib.Path(directory))
        results = probe_lanes(probe, samples)
    results[os.environ["TILE_LANE"]] = probe_tiles(probe)
    if os.environ.get("DATA_API_LANE"):
        results[os.environ["DATA_API_LANE"]] = probe_data_api(probe, os.environ["DATA_API_URL"])
    put_metrics(results)
    for lane, failures in sorted(results.items()):
        print(json.dumps({"lane": lane, "failed": bool(failures), "failures": len(failures)}), flush=True)
    return {"probed": len(results), "failed": sorted(lane for lane, failures in results.items() if failures)}
