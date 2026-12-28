"""The quarter-hourly edge probe from outside Cloudflare (coordinator 2026-12-19, edge-probe.tf), and every few minutes
the sign-in of every web app and the members' API reads of the sign-up (event {"sign_in": true}, contract
edge_probe.sign_in: `sign_in_all`).

What it watches is config/public-services.v1.json, generated from the contracts (scripts/catalog/declared_definitions.py
`public_services`): every public service of the platform with its one health declaration. No service is named here.

Each run, for every enabled service, its health: a by-PNU Worker is read with the unchanged scripts/ops/by-pnu-edge-probe.py (its lanes' newest gate
  samples through the credential vendor's read-only alias, GET twice, as a user reads; a Worker with no sample is not
  cut over and gives no metric), any other service is asked its declared path and held to its declared status, then the
  path it answers PNUs at, when it declares one (probe_sampled), and the tile gateway's current tiles are read as the web
  app reads them (probe_tiles). Then a few towns whose code changed are opened the way a visitor opens a parcel, search
  to place to document to tile (probe_renumbered), on the parcel documents' metric, and every answer on that way must
  be of the edition that serves now (other_editions).
It puts one metric per service (1 failing, 0 not) and the number it probed; CloudWatch alarms judge the change and tell
the alarm topic. No state is kept here, and no PNU leaves this function (the metrics name services).
"""

from __future__ import annotations

import importlib.util
import datetime
import functools
import json
import math
import os
import pathlib
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

import boto3

ROOT = pathlib.Path(__file__).resolve().parent
GATE_SAMPLE_PREFIX = "control/by-pnu-gate-sample/"
SERVICES = ROOT / "config/public-services.v1.json"
# The service whose current tiles are read as well as its health (probe_tiles reads its block of the connection contract).
TILE_GATEWAY = "vector_tile_gateway"
# The service whose documents a visitor to a renumbered town ends at, and how many towns a run opens.
PARCEL_DOCUMENTS = "parcel_by_pnu_gateway"
TOWNS_A_RUN = 3
# Codes one /v1/regions:lookup takes, and the lot numbers looked for in a town: not every town has a lot 1.
LOOKUP_CODES = 200
LOT_NUMBERS = (1, 10, 100, 200, 300)
TILE_ZOOM = 16
# The one edition that serves, the header each answer made from it says it in, the addresses that say it, and how long
# after a switch the copies kept at the edge may still say the one before.
EDITION = "/v1/parcels/edition"
EDITION_HEADER = "foundation-parcel-edition"
SAY_THEIR_EDITION = ("/v1/search", "/v1/places/", "/v1/deals", "/v1/parcels/by-pnu/", "/v1/tiles/")
SWITCH_SECONDS = 600
# The sign-in check's service (contract edge_probe.sign_in) and RFC 7636's example challenge: a public client must send
# one, and the walk stops at the login page, so no code is ever redeemed.
SIGN_IN = "identity.sign_in"
PKCE_CHALLENGE = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
MAX_LOGIN_REDIRECTS = 5


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def sign_in(issuer: str, app: dict, within: float, opener=None, clock=time.monotonic) -> list[str]:
    """The sign-in as a browser starts it: the issuer's authorize for `app` must redirect into its own Login V2 page
    (an authRequest), that page must answer 200, and both within `within` seconds. Its failures (none: it signed in)."""
    opener = opener or urllib.request.build_opener(_NoRedirect)
    query = urllib.parse.urlencode({"response_type": "code", "scope": "openid", "client_id": app.get("client_id", ""),
                                    "redirect_uri": app.get("redirect_uri", ""), "code_challenge": PKCE_CHALLENGE,
                                    "code_challenge_method": "S256"})
    authorize = f"https://{issuer}/oauth/v2/authorize?{query}"
    started = clock()

    def get(url):
        try:
            with opener.open(urllib.request.Request(url, headers={"User-Agent": "perfectory-edge-probe"}), timeout=within) as response:
                return response.status, response.headers.get("Location")
        except urllib.error.HTTPError as error:
            return error.code, error.headers.get("Location")
        except (urllib.error.URLError, TimeoutError, OSError) as error:
            return None, str(error)

    status, location = get(authorize)
    if status not in (302, 303) or "authRequest=" not in (location or ""):
        return [f"authorize answered {status}, not a redirect into the login page"]
    # A member app signs in on the product's own pages (its login_version's base URI), which sit behind the site's
    # staff gate until launch: the walk holds Zitadel to sending the browser there and stops.
    login = app.get("login") or ""
    if login and urllib.parse.urlsplit(login).hostname != issuer:
        if not location.startswith(f"{login}/login?"):
            return [f"authorize sent the browser to {location.split('?')[0]}, not {login}/login"]
        elapsed = clock() - started
        return [f"the redirect took {elapsed:.1f} s, over {within:g} s"] if elapsed > within else []
    # Login V2 moves the request on within itself (307 to the page that asks for the name), as a browser follows.
    url = authorize
    for _ in range(MAX_LOGIN_REDIRECTS):
        url = urllib.parse.urljoin(url, location)
        if urllib.parse.urlsplit(url).hostname != issuer:
            return ["authorize redirected off the issuer"]
        status, location = get(url)
        if status not in (301, 302, 303, 307, 308):
            break
    if status != 200:
        return [f"the login page answered {status}, not 200"]
    elapsed = clock() - started
    return [f"the login page took {elapsed:.1f} s, over {within:g} s"] if elapsed > within else []


def load_probe():
    return load_module("by_pnu_edge_probe", ROOT / "scripts/ops/by-pnu-edge-probe.py")


def load_module(name: str, path: pathlib.Path):
    spec = importlib.util.spec_from_file_location(name, path)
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
            sampled = health.get("sampled")
            if sampled and sampled["lane"] in samples:
                probe_sampled(one, sampled["prefix"], probe.load(pathlib.Path(samples[sampled["lane"]]))["sample"])
        if name == TILE_GATEWAY:
            one.failures.extend(probe_tiles(probe))
        results[name] = one.failures
    return results


def probe_sampled(one, prefix: str, sample: list[str]) -> None:
    """The service's answer for a PNU: the first of the lane's gate sample it does not answer 404 must end in a 200 (the
    lookup's redirect is followed to the place). No PNU is in the failure."""

    scanned = sample[: one.policy["scan_documents"]]
    for pnu in scanned:
        status = one.get(f"{prefix}{pnu}")[0]
        if status != 404:
            if status != 200:
                one.fail(f"GET {prefix}<a sampled PNU> answered {status or 'nothing'}, not 200")
            return
    one.fail(f"GET {prefix}<a sampled PNU> answered 404 for each of {len(scanned)}")


def probe_tiles(probe) -> list[str]:
    """The tile gateway's current tiles, as the web app reads them: the served manifest's units and each one's proof tile
    (tile_edge.py, the one rule), on the public address."""

    # Beside the probe, in the package as in the tree.
    tile_edge = load_module("tile_edge", probe.PLATFORM / "orchestration/foundation_dagster/tile_edge.py")
    contract = probe.load(probe.CONTRACT)
    gateway = contract[TILE_GATEWAY]
    host = f"https://{gateway['public_hostname']}"
    tiles = probe.Probe(contract, host)
    status, _, body = tiles.get(gateway["runtime_manifest"]["path"])
    urls, failures = tile_edge.tiles(gateway, tile_edge.document(body) if status == 200 else None,
                                     read_on=gateway["public_hostname"])
    for failure in failures:
        tiles.fail(f"{failure} (the manifest answered {status or body.decode(errors='replace')})")
    for url in urls.values():
        tiles.hold(url.removeprefix(host), gateway["content_type"], lambda answer: None if answer[2] else "an empty body")
    return tiles.failures


def answered(one, path: str) -> dict:
    """The JSON of a 200; anything else is a failure, named without its query."""

    status, _, body = one.get(path)
    if status != 200:
        raise LookupError(f"GET {path.partition('?')[0]} answered {status or 'nothing'}, not 200")
    return json.loads(body)


@functools.lru_cache(maxsize=1)
def renumbered_towns(probe, day: int) -> tuple[dict, ...]:
    """Every town in force whose code was another town's, whole: the API's own list, read once a `day` for as long as
    this process lives (some 300 reads), for no code says by itself that it is new."""

    one = probe.Probe(probe.load(probe.CONTRACT), base_url())

    def below(code):
        return answered(one, f"/v1/regions?parent={code}")["regions"]

    towns = [town for province in answered(one, "/v1/regions")["regions"] for district in below(province["code"])
             for town in below(district["code"])]
    codes = [town["legal_dong_code"] for town in towns]
    changed = {found["asked"] for at in range(0, len(codes), LOOKUP_CODES)
               for found in answered(one, f"/v1/regions:lookup?codes={','.join(codes[at:at + LOOKUP_CODES])}")["found"]
               if found["former_code"]}
    return tuple(town for town in towns if town["legal_dong_code"] in changed)


def base_url() -> str:
    return f"https://{enabled_services()[PARCEL_DOCUMENTS]['hostname']}"


def tile_at(lat: float, lon: float, zoom: int) -> str:
    across = 2**zoom
    y = (1 - math.asinh(math.tan(math.radians(lat))) / math.pi) / 2
    return f"{zoom}/{int((lon + 180) / 360 * across)}/{int(y * across)}"


def open_as_a_visitor(one, town: dict, turn: int, tiles: str) -> bool:
    """One parcel of `town` opened as a visitor does: the number a search says and the number the map's tile holds must
    both end in a document. False when the town has none of the lots looked for. No parcel's number is in a failure."""

    villages = answered(one, f"/v1/regions?parent={town['code']}")["regions"]
    where = villages[turn % len(villages)] if villages else town
    for lot in LOT_NUMBERS:
        lots = [hit for hit in answered(one, f"/v1/search?q={urllib.parse.quote(where['full_name'] + ' ' + str(lot))}")["lots"]
                if hit["pnu"].startswith(where["legal_dong_code"])]
        if lots:
            break
    else:
        return False
    place = json.loads(one.get(f"/v1/places/{lots[0]['place_id']}")[2] or b"{}")
    if not place.get("current_code"):
        one.fail(f"{where['legal_dong_code']}: the place of a lot the search found names no number")
        return True
    for says, number in (("the search", lots[0]["pnu"]), ("the place", place["current_code"])):
        status = one.get(f"/v1/parcels/by-pnu/{number}")[0]
        if status != 200:
            one.fail(f"{where['legal_dong_code']}: the document under the number {says} gives answered {status}, not 200")
    status, _, tile = one.get(f"{tiles}/{tile_at(place['lat'], place['lon'], TILE_ZOOM)}")
    held = [number for number in {place["current_code"], *(was["code"] for was in place["history"])}
            if number and number.encode() in tile]
    if status != 200 or not held:
        one.fail(f"{where['legal_dong_code']}: the tile at the parcel answered {status} and holds none of its numbers")
    for number in held:
        status = one.get(f"/v1/parcels/by-pnu/{number}")[0]
        if status != 200:
            one.fail(f"{where['legal_dong_code']}: the document under the number the tile holds answered {status}, not 200")
    return True


def other_editions(one, said: dict[str, str | None], now: float) -> list[str]:
    """Whose answers were not of the edition that serves: `said` is {address: the edition its answers named}. None
    before the first edition is written (404) and while a switch reaches the edge."""

    status, _, body = one.get(EDITION)
    if status == 404:
        return []
    if status != 200:
        return [f"GET {EDITION} answered {status or 'nothing'}, not 200"]
    serving = json.loads(body)
    if now - datetime.datetime.fromisoformat(serving["switched_at_utc"]).timestamp() < SWITCH_SECONDS:
        return []
    return [f"{address} answers from edition {edition}, not {serving['edition']}"
            for address, edition in sorted(said.items()) if edition != serving["edition"]]


def probe_renumbered(probe, now: float) -> list[str]:
    """A few towns whose code changed, others each run (2026-12-28: the map gave such a parcel's old number, the page
    asked under its new one, and each service answered its own health all along)."""

    one = probe.Probe(probe.load(probe.CONTRACT), base_url())
    said, ask = {}, one.get

    def get(path):
        answer = ask(path)
        address = next((start for start in SAY_THEIR_EDITION if path.startswith(start)), None)
        if address and answer[0] == 200 and path != gateway["runtime_manifest"]["path"]:
            said[address] = answer[1].get(EDITION_HEADER)
        return answer

    one.get = get
    try:
        gateway = probe.load(probe.CONTRACT)[TILE_GATEWAY]
        parcels = answered(one, gateway["runtime_manifest"]["path"])["publication_units"]["parcels"]
        tiles = urllib.parse.urlsplit(parcels["source"]["tiles_url_template"].removesuffix("/{z}/{x}/{y}")).path
        towns, turn, opened = renumbered_towns(probe, int(now // 86400)), int(now // 900), 0
        # A town without the lots looked for gives its turn to the next.
        for step in range(min(len(towns), TOWNS_A_RUN * 4)):
            opened += open_as_a_visitor(one, towns[(turn * TOWNS_A_RUN * 7 + step * 31) % len(towns)], turn, tiles)
            if opened == TOWNS_A_RUN:
                break
        if towns and not opened:
            one.fail("a search finds no lot in any of the renumbered towns asked for")
        if towns:
            answered(one, f"/v1/deals?kind=land&legal_dong_code={towns[0]['legal_dong_code']}")
        for failure in other_editions(one, said, now):
            one.fail(failure)
    except (LookupError, ValueError) as error:
        one.fail(str(error))
    return one.failures


def service_data(results: dict[str, list[str]]) -> list[dict]:
    return [{"MetricName": "ServiceFailed", "Dimensions": [{"Name": "Service", "Value": name}], "Value": 1.0 if failures else 0.0}
            for name, failures in sorted(results.items())]


def put_metrics(results: dict[str, list[str]], cloudwatch=None) -> None:
    data = [*service_data(results), {"MetricName": "ServicesProbed", "Value": float(len(results))}]
    (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=os.environ["METRIC_NAMESPACE"], MetricData=data)


def put_services(results: dict[str, list[str]], cloudwatch=None) -> None:
    """The services' own metrics alone: ServicesProbed stays the quarter-hourly probe's heartbeat."""
    if results:
        (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=os.environ["METRIC_NAMESPACE"],
                                                                   MetricData=service_data(results))


def put_sign_in(failures: list[str], cloudwatch=None) -> None:
    # Not ServicesProbed: the quarter-hourly probe's heartbeat stays its own; this one's is its alarm's missing data.
    (cloudwatch or boto3.client("cloudwatch")).put_metric_data(Namespace=os.environ["METRIC_NAMESPACE"], MetricData=[
        {"MetricName": "ServiceFailed", "Dimensions": [{"Name": "Service", "Value": SIGN_IN}], "Value": 1.0 if failures else 0.0}])


def sign_in_all(issuer: str, apps: dict[str, dict], within: float, walk=sign_in) -> list[str]:
    """Every web app's sign-in (`apps`, identity-zitadel output sign_in_probe: name -> client id and redirect), each
    failure named by its app; none to walk is a failure, as the parameter before the identity configuration wrote it."""
    if not apps:
        return ["no web app to walk: the identity configuration has not written the parameter"]
    return [f"{name}: {failure}" for name, app in sorted(apps.items()) for failure in walk(issuer, app, within)]


def handler(event, context):
    if (event or {}).get("sign_in"):
        apps = json.loads(boto3.client("ssm").get_parameter(Name=os.environ["SIGN_IN_PARAMETER"])["Parameter"]["Value"])
        failures = sign_in_all(os.environ["SIGN_IN_ISSUER"], apps, float(os.environ["SIGN_IN_WITHIN_SECONDS"]))
        put_sign_in(failures)
        print(json.dumps({"service": SIGN_IN, "failed": bool(failures), "failures": failures}, ensure_ascii=False), flush=True)
        # The members' API reads of the sign-up (contract edge_probe.sign_in.services) by their declared health, on the
        # services' own metrics and alarms: no PNU is in their paths.
        wanted = set(filter(None, os.environ.get("SIGN_IN_SERVICES", "").split(",")))
        results = probe_services(load_probe(), {name: service for name, service in enabled_services().items()
                                                if name in wanted}, {})
        put_services(results)
        for name, service_failures in sorted(results.items()):
            print(json.dumps({"service": name, "failed": bool(service_failures), "failures": service_failures},
                             ensure_ascii=False), flush=True)
        return {"failed": ([SIGN_IN] if failures else []) + sorted(name for name, found in results.items() if found)}
    probe = load_probe()
    with tempfile.TemporaryDirectory(prefix="edge-probe-") as directory:
        samples = fetch_samples(context.aws_request_id, pathlib.Path(directory))
        results = probe_services(probe, enabled_services(), samples)
    renumbered = probe_renumbered(probe, time.time())
    if renumbered:
        print(json.dumps({"renumbered_towns": renumbered}, ensure_ascii=False), flush=True)
        results.setdefault(PARCEL_DOCUMENTS, []).extend(renumbered)
    put_metrics(results)
    # The health failures are counted, not printed: a by-PNU read's path holds a PNU.
    for name, failures in sorted(results.items()):
        print(json.dumps({"service": name, "failed": bool(failures), "failures": len(failures)}, ensure_ascii=False), flush=True)
    return {"probed": len(results), "failed": sorted(name for name, failures in results.items() if failures)}
