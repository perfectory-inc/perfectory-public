"""The edge probe on AWS (infra/aws/edge-probe.tf, edge-probe/handler.py, coordinator 2026-12-18 and
2026-12-19): what it watches is the generated public services list, and each service fails on its health or its SLO."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import pathlib
import re
import sys
import tempfile
import types
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
STACK = PLATFORM / "infra/aws"

sys.modules.setdefault("boto3", types.ModuleType("boto3"))
sys.path.insert(0, str(STACK / "edge-probe"))
import walk  # noqa: E402

spec = importlib.util.spec_from_file_location("edge_probe_handler", STACK / "edge-probe/handler.py")
handler = importlib.util.module_from_spec(spec)
spec.loader.exec_module(handler)


class FakeProbe:
    """The probe script's surface the handler uses: a Worker passes unless its lane is in `failing`; one without a sample
    probes nothing; a path answers what `answers` gives it on its host (404 when absent)."""

    CONTRACT = "unused"

    def __init__(self, failing=(), answers=None):
        self.failing, self.answers = set(failing), answers or {}
        probe = self

        class Probe:
            def __init__(self, contract, base_url):
                self.base_url, self.failures, self.probed = base_url, [], []
                self.policy = {"scan_documents": 2}

            def fail(self, message):
                self.failures.append(message)

            def get(self, path):
                return probe.answers.get(self.base_url + path, 404), {}, b""

            def worker(self, lane):
                if os.environ.get(probe.sample_variable(lane)):
                    self.probed.append(lane)
                    if lane in probe.failing:
                        self.failures.append(f"{lane}: a read failed")

        self.Probe = Probe

    @staticmethod
    def sample_variable(lane):
        return f"TEST_EDGE_PROBE_{lane.upper()}_SAMPLE"

    def load(self, path):
        return {"sample": ["9999910101100010000", "9999910101100020000", "9999910101100030000"]}


def by_pnu(lane):
    return {"hostname": f"{lane}.example.test", "health": {"kind": "by-pnu", "lane": lane}, "enabled": True}


def http(hostname, path, status):
    return {"hostname": hostname, "health": {"kind": "http", "path": path, "status": status}, "enabled": True}


class TheHandler(unittest.TestCase):
    def setUp(self):
        saved = {k: v for k, v in os.environ.items() if k.startswith("TEST_EDGE_PROBE_")}
        self.addCleanup(lambda: [os.environ.pop(k) for k in list(os.environ) if k.startswith("TEST_EDGE_PROBE_")]
                        or os.environ.update(saved))

    def test_each_lane_s_newest_gate_sample_is_read(self):
        prefix = handler.GATE_SAMPLE_PREFIX
        keys = [f"{prefix}parcel/2026-12-01.json", f"{prefix}parcel/2026-12-17.json", f"{prefix}building/2026-12-02.json"]
        self.assertEqual(handler.newest_samples(keys),
                         {"parcel": f"{prefix}parcel/2026-12-17.json", "building": f"{prefix}building/2026-12-02.json"})

    def test_a_failing_service_is_one_and_a_worker_without_a_sample_puts_no_metric(self):
        services = {"parcel_gw": by_pnu("parcel"), "building_gw": by_pnu("building"), "price_gw": by_pnu("unit-price"),
                    "api.listing": http("api.example.test", "/v1/q", 200), "api.data": http("api.example.test", "/v1/d", 200)}
        probe = FakeProbe(failing=["parcel"], answers={"https://api.example.test/v1/q": 200})
        results = handler.probe_services(probe, services, {"parcel": "/s/parcel.json", "building": "/s/building.json"})
        self.assertEqual(sorted(results), ["api.data", "api.listing", "building_gw", "parcel_gw"],
                         "unit-price has no gate sample: not cut over")
        self.assertEqual(results["api.listing"], [])
        self.assertEqual(len(results["api.data"]), 1, "its declared path answered 404, not 200")
        cloudwatch = mock.Mock()
        with mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "test/edge-probe"}):
            handler.put_metrics(results, cloudwatch)
        sent = cloudwatch.put_metric_data.call_args.kwargs
        self.assertEqual(sent["Namespace"], "test/edge-probe")
        self.assertEqual({(m["MetricName"], m.get("Dimensions", [{}])[0].get("Value"), m["Value"]) for m in sent["MetricData"]},
                         {("ServiceFailed", "building_gw", 0.0), ("ServiceFailed", "parcel_gw", 1.0),
                          ("ServiceFailed", "api.listing", 0.0), ("ServiceFailed", "api.data", 1.0), ("ServicesProbed", None, 4.0)})

    def test_a_service_that_answers_pnus_is_asked_one_of_the_lane_s_sample(self):
        service = http("api.example.test", "/v1/d", 200)
        service["health"]["sampled"] = {"lane": "parcel", "prefix": "/v1/lookup?pnu="}
        host = "https://api.example.test"
        lookup = f"{host}/v1/lookup?pnu=99999101011000"

        def failures(samples=None, **answers):
            probe = FakeProbe(answers={f"{host}/v1/d": 200, **{f"{lookup}{key[1:]}": value for key, value in answers.items()}})
            return handler.probe_services(probe, {"api.data": service}, {"parcel": "/s"} if samples is None else samples)["api.data"]

        self.assertEqual(failures(_10000=200), [])
        self.assertEqual(failures(_20000=200), [], "a sampled PNU no place has is passed over")
        self.assertEqual(failures(_10000=503), ["GET /v1/lookup?pnu=9999910101100010000 answered 503, not 200"])
        self.assertEqual(len(failures(_30000=200)), 1, "404 for every one it scans")
        self.assertEqual(failures(samples={}), [], "no gate sample to ask with")

    def test_the_real_probe_reads_every_public_service_from_the_files_the_samples_are_in(self):
        """2026-12-22 a sample's path reached the real probe's load as text: every run died on it, and the fake passed."""
        with mock.patch.object(handler, "ROOT", PLATFORM), tempfile.TemporaryDirectory() as directory, \
                mock.patch.dict(os.environ):
            probe = handler.load_probe()
            services = json.loads((PLATFORM / "config/public-services.v1.json").read_text(encoding="utf-8"))["services"]
            samples = {}
            for lane in {found["lane"] for each in services.values()
                         for found in (each["health"], each["health"].get("sampled", {})) if "lane" in found}:
                samples[lane] = os.path.join(directory, f"{lane}.json")
                pathlib.Path(samples[lane]).write_text(json.dumps({"sample": ["9999910101100010000"]}), encoding="utf-8")
            asked = []
            with mock.patch.object(probe.Probe, "get", lambda one, path: asked.append(path) or (200, {}, b"{}")):
                results = handler.probe_services(probe, services, samples)
        self.assertEqual(set(results), set(services))
        for service in services.values():
            if "sampled" in service["health"]:
                self.assertIn(service["health"]["sampled"]["prefix"] + "9999910101100010000", asked)

    def test_no_gate_sample_at_all_puts_zero_services_probed(self):
        results = handler.probe_services(FakeProbe(), {"parcel_gw": by_pnu("parcel")}, {})
        cloudwatch = mock.Mock()
        with mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "test/edge-probe"}):
            handler.put_metrics(results, cloudwatch)
        self.assertEqual(cloudwatch.put_metric_data.call_args.kwargs["MetricData"], [{"MetricName": "ServicesProbed", "Value": 0.0}])

    def test_the_samples_come_through_the_vendor_s_alias_with_the_run_s_id(self):
        prefix = handler.GATE_SAMPLE_PREFIX
        lambda_client = mock.Mock()
        lambda_client.invoke.return_value = {"Payload": io.BytesIO(json.dumps({
            "reader": {"access_key_id": "a", "secret_access_key": "b", "session_token": "c"},
            "account_id": "acct", "bucket": "lake"}).encode())}
        s3 = mock.Mock()
        s3.get_paginator.return_value.paginate.return_value = [{"Contents": [{"Key": f"{prefix}parcel/1.json"},
                                                                             {"Key": f"{prefix}parcel/2.json"}]}]
        factory = mock.Mock(return_value=s3)
        with tempfile.TemporaryDirectory() as directory, mock.patch.dict(os.environ, {"VEND_FUNCTION": "p-r2-vend:by-pnu-smoke"}):
            samples = handler.fetch_samples("req-1", pathlib.Path(directory), lambda_client, factory)
        call = lambda_client.invoke.call_args.kwargs
        self.assertEqual(call["FunctionName"], "p-r2-vend:by-pnu-smoke")
        self.assertEqual(json.loads(call["Payload"]), {"call": "credentials", "lane": "by-pnu-smoke", "run_id": "req-1"})
        self.assertEqual(factory.call_args.kwargs["endpoint_url"], "https://acct.r2.cloudflarestorage.com")
        s3.download_file.assert_called_once_with("lake", f"{prefix}parcel/2.json", samples["parcel"])

    def test_a_vendor_refusal_fails_the_run_without_a_value(self):
        lambda_client = mock.Mock()
        lambda_client.invoke.return_value = {"Payload": io.BytesIO(b'{"refused": ["no-lane"]}')}
        with mock.patch.dict(os.environ, {"VEND_FUNCTION": "p-r2-vend:by-pnu-smoke"}), self.assertRaises(RuntimeError) as raised:
            handler.fetch_samples("req-1", pathlib.Path("."), lambda_client, mock.Mock())
        self.assertIn("no-lane", str(raised.exception))


class TileProbe:
    """The probe script's surface the tile lane uses: answers from `answers` by URL, holds as the script does."""

    PLATFORM = PLATFORM
    CONTRACT = PLATFORM / "config/r2-connections.contract.json"

    def __init__(self, answers):
        self.answers, self.asked = answers, []
        probe = self

        class Probe:
            def __init__(self, contract, base_url):
                self.base_url, self.failures = base_url, []

            def fail(self, message):
                self.failures.append(message)

            def get(self, path):
                probe.asked.append(self.base_url + path)
                return probe.answers.get(self.base_url + path, (404, {}, b""))

            def hold(self, path, content_type, judge):
                answer = self.get(path)
                if answer[0] != 200 or answer[1].get("content-type") != content_type or judge(answer):
                    self.fail(f"GET {path}: {answer[0]}")

        self.Probe = Probe

    @staticmethod
    def load(path):
        return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))


class TheTileLane(unittest.TestCase):
    """The rule itself is tile_edge.py's (test_tile_edge.py); here, that the probe reads what it names."""

    def setUp(self):
        gateway = TileProbe.load(TileProbe.CONTRACT)["vector_tile_gateway"]
        host = f"https://{gateway['public_hostname']}"
        self.tiles = host + gateway["request_path"]["prefix"]
        self.manifest, self.proof_tile = host + gateway["runtime_manifest"]["path"], gateway["proof_tile"]
        self.content_type = gateway["content_type"]

    def manifest_of(self, *names):
        return json.dumps({"publication_units": {name: {
            "source": {"tiles_url_template": f"{self.tiles}/{name}-release-1/{{z}}/{{x}}/{{y}}"}} for name in names}}).encode()

    def tile(self, name):
        return f"{self.tiles}/{name}-release-1/{self.proof_tile}"

    def test_each_unit_s_current_release_is_read_on_the_tile_host(self):
        probe = TileProbe({self.manifest: (200, {}, self.manifest_of("admin", "parcels")),
                           self.tile("admin"): (200, {"content-type": self.content_type}, b"mvt"),
                           self.tile("parcels"): (200, {"content-type": self.content_type}, b"mvt")})
        self.assertEqual(handler.probe_tiles(probe), [])
        self.assertEqual(probe.asked, [self.manifest, self.tile("admin"), self.tile("parcels")])

    def test_an_empty_or_missing_tile_fails_the_lane(self):
        probe = TileProbe({self.manifest: (200, {}, self.manifest_of("admin", "parcels")),
                           self.tile("admin"): (204, {}, b""),
                           self.tile("parcels"): (200, {"content-type": self.content_type}, b"")})
        self.assertEqual(len(handler.probe_tiles(probe)), 2)

    def test_a_unit_named_elsewhere_or_no_manifest_fails_the_lane(self):
        outside = self.manifest_of("admin").replace(self.tiles.encode(), b"https://gone.example.test")
        for answers in ({self.manifest: (200, {}, outside)}, {self.manifest: (200, {}, b"<html>")}, {}):
            with self.subTest(answers=answers):
                self.assertEqual(len(handler.probe_tiles(TileProbe(answers))), 1)


class ARenumberedTown(unittest.TestCase):
    """A parcel of a town whose code changed opens from the search and from the map, whichever number each holds."""

    OLD, NEW, TOWN = "9999910100100010000", "9999920100100010000", "9999920100"

    def answers(self, tile=None, gone=(), found_at=10, edition=None, named="one"):
        gateway = TileProbe.load(TileProbe.CONTRACT)["vector_tile_gateway"]
        tiles = f"{gateway['request_path']['prefix']}/parcels-1"
        place = {"lat": 36.123, "lon": 127.123, "current_code": self.NEW,
                 "history": [{"code": self.OLD}, {"code": self.NEW}]}
        town = {"code": "99999201", "legal_dong_code": self.TOWN, "full_name": "T"}
        said = {
            gateway["runtime_manifest"]["path"]: {"publication_units": {"parcels": {
                "source": {"tiles_url_template": f"https://api.example.test{tiles}/{{z}}/{{x}}/{{y}}"}}}},
            "/v1/regions": {"regions": [{"code": "99"}]},
            "/v1/regions?parent=99": {"regions": [{"code": "99999"}]},
            "/v1/regions?parent=99999": {"regions": [town, {"code": "99999301", "legal_dong_code": "9999930100", "full_name": "U"}]},
            f"/v1/regions:lookup?codes={self.TOWN},9999930100": {"found": [
                {"asked": self.TOWN, "former_code": "9999910100"}, {"asked": "9999930100", "former_code": None}]},
            "/v1/regions?parent=99999201": {"regions": []},
            **{f"/v1/search?q=T%20{lot}": {"lots": [{"pnu": self.NEW, "place_id": "p"}] if lot == found_at else []}
               for lot in handler.LOT_NUMBERS},
            "/v1/places/p": place,
            f"/v1/parcels/by-pnu/{self.OLD}": {}, f"/v1/parcels/by-pnu/{self.NEW}": {},
            f"/v1/deals?kind=land&legal_dong_code={self.TOWN}": {},
            **({handler.EDITION: edition} if edition else {}),
        }
        headers = {handler.EDITION_HEADER: named}
        answers = {handler.base_url() + path: (200, headers, json.dumps(body).encode())
                   for path, body in said.items() if path.rpartition("/")[2] not in gone}
        answers[f"{handler.base_url()}{tiles}/{handler.tile_at(36.123, 127.123, handler.TILE_ZOOM)}"] = (
            200, {handler.EDITION_HEADER: "one"}, b"mvt " + (self.OLD if tile is None else tile).encode())
        return answers

    def failures(self, **given):
        with mock.patch.object(handler, "SERVICES", PLATFORM / "config/public-services.v1.json"):
            handler.renumbered_towns.cache_clear()
            return handler.probe_renumbered(TileProbe(self.answers(**given)), 0.0)

    def test_every_answer_is_of_the_edition_that_serves(self):
        long_ago, just_now = ({"edition": "one", "switched_at_utc": at} for at in ("1969-12-31T00:00:00Z", "1969-12-31T23:55:00Z"))
        self.assertEqual(self.failures(edition=long_ago), [])
        self.assertEqual(self.failures(edition=just_now, named="before"), [])
        for named in ("before", None):
            failures = self.failures(edition=long_ago, named=named)
            self.assertEqual(len(failures), 4, failures)
            self.assertNotIn("/v1/tiles/", " ".join(failures))

    def test_it_opens_under_the_number_of_the_search_and_of_the_tile(self):
        self.assertEqual(self.failures(), [])
        self.assertEqual(self.failures(tile=self.NEW), [])

    def test_a_number_without_a_document_fails_and_no_parcel_is_named(self):
        for given, why in (({"gone": (self.NEW,)}, "the search gives"), ({"gone": (self.OLD,)}, "the tile holds"),
                           ({"tile": "another"}, "holds none"), ({"gone": ("p",)}, "names no number"),
                           ({"found_at": None}, "finds no lot"), ({"gone": ("regions",)}, "answered 404")):
            with self.subTest(given=given):
                failures = self.failures(**given)
                self.assertIn(why, " ".join(failures))
                self.assertNotRegex(" ".join(failures), r"\d{19}")


spec = importlib.util.spec_from_file_location("declared_definitions_for_edge_probe",
                                              PLATFORM.parents[1] / "scripts/catalog/declared_definitions.py")
declared = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = declared
spec.loader.exec_module(declared)


class ThePublicServices(unittest.TestCase):
    """What the probe watches is generated from the contracts, never a hand list (coordinator 2026-12-19)."""

    HOSTS = {"public": {"a_gw": "a.example.test", "b_gw": "b.example.test", "api_edge": "api.example.test"}}
    DEPLOYS = {"workers": [{"gateway": "a_gw", "smoke": {"kind": "by-pnu", "lane": "a"}},
                           {"gateway": "b_gw", "smoke": {"kind": "http", "path": "/x", "status": 404, "reason": "why"}}]}
    AWS = {"api_edge": {"apis": {"one_api": "x.json", "two_api": "y.json"}},
           "one_api": {"health": {"path": "/v1/one", "status": 200, "sampled": {"lane": "a", "prefix": "/v1/l?pnu="}}, "service": {"desired_count": 1}},
           "two_api": {"health": {"path": "/v1/two", "status": 200}, "service": {"desired_count": 0}}}

    def test_every_public_hostname_is_a_service_with_its_health(self):
        services = declared.public_services(self.HOSTS, self.DEPLOYS, self.AWS)["services"]
        self.assertEqual(services["a_gw"], {"hostname": "a.example.test", "health": {"kind": "by-pnu", "lane": "a"},
                                            "enabled": True})
        self.assertEqual(services["b_gw"], {"hostname": "b.example.test", "enabled": True,
                                            "health": {"kind": "http", "path": "/x", "status": 404}}, "the smoke's reason is left out")
        self.assertEqual(services["api_edge.one_api"]["health"],
                         {"kind": "http", "path": "/v1/one", "status": 200, "sampled": {"lane": "a", "prefix": "/v1/l?pnu="}})
        self.assertFalse(services["api_edge.two_api"]["enabled"], "an API with no task is not watched yet")

    def test_a_public_service_without_a_health_read_is_refused(self):
        with self.assertRaises(declared.DefinitionError):
            declared.public_services({"public": {**self.HOSTS["public"], "c_gw": "c.example.test"}}, self.DEPLOYS, self.AWS)
        with self.assertRaises(declared.DefinitionError):
            declared.public_services(self.HOSTS, self.DEPLOYS, {**self.AWS, "two_api": {"service": {"desired_count": 0}}})


class TheStack(unittest.TestCase):
    def test_the_alarms_watch_the_generated_services_the_probe_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        self.assertIn('file("${path.module}/../../config/public-services.v1.json")).services', text)
        self.assertIn("for_each            = local.edge_probe_services", text)
        self.assertIn('treat_missing_data  = "breaching"', text, "a probe that stops running alarms")
        self.assertIn("aws_lambda_alias.by_pnu_smoke.arn", text, "the samples come through the existing read-only alias")
        self.assertNotIn("secretsmanager", text, "no SLO: the probe reads no analytics (owner's decision 5)")
        self.assertNotIn("edge_probe_lanes", text, "no hand list")
        self.assertFalse((PLATFORM.parents[1] / ".github/workflows/edge-probe.yml").exists())

    def test_the_package_holds_the_probe_and_what_it_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        probe = (PLATFORM / "scripts/ops/by-pnu-edge-probe.py").read_text(encoding="utf-8")
        for relative in ("config/r2-connections.contract.json", "config/worker-deploys.contract.json",
                         "datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"):
            self.assertIn(f'"{relative}"', text)
            self.assertIn(relative, probe)
        self.assertIn('"scripts/ops/by-pnu-edge-probe.py"', text)
        self.assertIn('toset(["handler.py", "walk.py"])', text)
        reads = (STACK / "edge-probe/handler.py").read_text(encoding="utf-8")
        for relative in ("orchestration/foundation_dagster/tile_edge.py", "config/public-services.v1.json"):
            self.assertIn(f'"{relative}"', text)
            self.assertIn(relative, reads)


class SignInOpener:
    """Answers each URL by the first matching prefix in `answers`: (status, Location, the page); a missing one raises
    URLError. A form that does not say it is from the site's own page is refused, as the site refuses one."""

    def __init__(self, answers, clock=None, step=0.0):
        self.answers, self.opened, self.clock, self.step = answers, [], clock, step

    def open(self, request, timeout):
        self.opened.append(request.full_url)
        if self.clock is not None:
            self.clock.now += self.step
        if request.data is not None and request.get_header("Sec-fetch-site") != "same-origin":
            raise walk.urllib.error.HTTPError(request.full_url, 403, "", {}, None)
        for prefix, (status, location, *page) in self.answers.items():
            if request.full_url.startswith(prefix):
                headers = {"Location": location} if location else {}
                if status >= 300:
                    raise walk.urllib.error.HTTPError(request.full_url, status, "", headers, None)
                return mock.MagicMock(**{"__enter__.return_value": mock.Mock(
                    status=status, headers=headers, **{"read.return_value": "".join(page).encode()})})
        raise walk.urllib.error.URLError("unreachable")


class Clock:
    now = 0.0

    def __call__(self):
        return self.now


class TheSignIn(unittest.TestCase):
    """2026-12-21: a Zitadel pool of 5 hung every authorize behind Cloudflare's 524 while every health read answered.
    The sign-in is walked as a browser starts it, into the login page, against the clock."""

    ISSUER = "auth.example.invalid"
    APP = {"client_id": "111111111111111111", "redirect_uri": "https://app.example.invalid/api/auth/callback"}
    AUTHORIZE = f"https://{ISSUER}/oauth/v2/authorize"
    LOGIN = f"https://{ISSUER}/ui/v2/login/login?authRequest=V2_1"
    SITE = "https://app.example.invalid"
    BUTTON = {f"{SITE}/api/auth/login": (302, f"{AUTHORIZE}?scope=openid+org")}

    def test_a_redirect_into_the_login_page_that_answers_in_time_signs_in(self):
        opener = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (200, None)})
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=opener), [])
        self.assertIn("client_id=111111111111111111", opener.opened[0])
        self.assertIn("code_challenge_method=S256", opener.opened[0])
        self.assertEqual(opener.opened[1], self.LOGIN)

    def test_login_v2_s_own_redirects_are_followed_on_the_issuer(self):
        name = f"https://{self.ISSUER}/ui/v2/login/loginname?authRequest=V2_1"
        opener = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (307, "/ui/v2/login/loginname?authRequest=V2_1"), name: (200, None)})
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=opener), [])
        self.assertEqual(opener.opened[2], name)
        loop = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (307, "/ui/v2/login/login?authRequest=V2_1")})
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=loop), [f"GET {self.LOGIN.split('?')[0]} answered 307, not 200"])

    def test_a_hang_an_error_or_a_slow_walk_fails(self):
        self.assertEqual(len(walk.sign_in(self.ISSUER, self.APP, 10, opener=SignInOpener({}))), 1)
        opener = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (502, None)})
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=opener), [f"GET {self.LOGIN.split('?')[0]} answered 502, not 200"])
        error = SignInOpener({self.AUTHORIZE: (400, None)})
        self.assertIn("authorize answered 400", walk.sign_in(self.ISSUER, self.APP, 10, opener=error)[0])
        elsewhere = SignInOpener({self.AUTHORIZE: (302, "https://evil.example.invalid/x?authRequest=1")})
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=elsewhere), ["authorize redirected off the issuer"])
        clock = Clock()
        slow = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (200, None)}, clock, 6.0)
        self.assertEqual(walk.sign_in(self.ISSUER, self.APP, 10, opener=slow, clock=clock), ["the login page took 12.0 s, over 10 s"])

    def test_a_member_app_signs_in_on_the_product_s_own_page_once_it_asks_for_a_password(self):
        member = {**self.APP, "login": self.SITE}
        there = (302, f"{self.SITE}/login?authRequest=V2_1")
        asks = SignInOpener({**self.BUTTON, self.AUTHORIZE: there, f"{self.SITE}/login": (200, None, '<input name="password"/>')})
        self.assertEqual(walk.sign_in(self.ISSUER, member, 10, opener=asks), [])
        self.assertEqual(asks.opened, [f"{self.SITE}/api/auth/login", f"{self.AUTHORIZE}?scope=openid+org", there[1]],
                         "the request the product makes, not one of the walk's own")
        hidden = "200 without 'name=\"password\"'"
        for page, why in (((500, None), "500, not 200"), ((200, None, '<script>name="password"</script>'), hidden),
                          ((200, None, '<SCRIPT>"<b>" + name="password"</SCRIPT\n>'), hidden), ((200, None, '<script>name="password"'), hidden)):
            opener = SignInOpener({**self.BUTTON, self.AUTHORIZE: there, f"{self.SITE}/login": page})
            self.assertEqual(walk.sign_in(self.ISSUER, member, 10, opener=opener), [f"GET {self.SITE}/login answered {why}"])
        broken = SignInOpener({f"{self.SITE}/api/auth/login": (303, "/login?error=unavailable")})
        self.assertEqual(walk.sign_in(self.ISSUER, member, 10, opener=broken),
                         [f"POST {self.SITE}/api/auth/login answered 303, not a redirect to the issuer's authorize"])
        issuer_s = SignInOpener({**self.BUTTON, self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1")})
        self.assertEqual(walk.sign_in(self.ISSUER, member, 10, opener=issuer_s),
                         [f"authorize sent the browser to https://{self.ISSUER}/ui/v2/login/login, not {self.SITE}/login"])
        # A staff app's login on the issuer is walked into the page as before.
        staff = {**self.APP, "login": f"https://{self.ISSUER}/ui/v2/login"}
        opener = SignInOpener({self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (200, None)})
        self.assertEqual(walk.sign_in(self.ISSUER, staff, 10, opener=opener), [])

    PNU = "9999910101100010000"
    API = "https://api.example.invalid"
    TILES = "/v1/tiles/parcels-1"

    def browse(self, data="/manifest", **broken):
        """What `browse` finds on a member site and an API that serve all it opens but for `broken`."""
        photo = "media/listing-photo/sha256/aa.png"
        items = [{"address": "T 1", "listing": {"listing_id": "01", "parcels": [{"place_id": "p", "pnu": self.PNU}]}},
                 {"address": "T 2", "listing": {"listing_id": "02", "parcels": [], "photos": ["media/display/sha256/bb.png", photo]}}]
        place = {"lat": 36.123, "lon": 127.123, "current_code": self.PNU, "history": [{"code": "9999920100100010000"}]}
        served = {"code": (f"{self.SITE}/_next/static/chunks/a.js", (200, None)),
                  "listing": (f"{self.SITE}/listings/01", (200, None, "<title>공장 매매 1억 원 — 공짱</title>")),
                  "parcel": (f"{self.SITE}/listings?p=parcel:{self.PNU}.summary", (200, None, "<nav>매물</nav>")),
                  "first": (f"{self.SITE}/listings", (200, None, '<nav>매물</nav><script src="/_next/static/chunks/a.js"></script>')),
                  "root": (f"{self.SITE}/", (307, "/listings")),
                  "list": (f"{self.API}/v1/listings", (200, None, json.dumps({"items": items}))),
                  "manifest": (f"{self.API}/manifest", (200, None, json.dumps({"publication_units": {"parcels": {
                      "source": {"tiles_url_template": f"{self.API}{self.TILES}/{{z}}/{{x}}/{{y}}"}}}}))),
                  "search": (f"{self.API}/v1/search?q=T%201", (200, None, '{"lots": [{"place_id": "p"}]}')),
                  "place": (f"{self.API}/v1/places/p", (200, None, json.dumps(place))),
                  "document": (f"{self.API}/v1/parcels/by-pnu/{self.PNU}", (200, None)),
                  "tile": (f"{self.API}{self.TILES}/{walk.tile_at(36.123, 127.123, walk.TILE_ZOOM)}", (200, None, f"mvt {self.PNU}")),
                  "photo": (f"{self.API}{walk.PHOTO}{photo}", (200, None))}
        self.opener = SignInOpener({at: broken.get(name, answer) for name, (at, answer) in served.items()})
        return walk.browse(self.SITE, "api.example.invalid", data, walk.getter(10, self.opener))

    def test_a_visitor_s_way_fails_by_its_address_and_what_it_answered(self):
        self.assertEqual(self.browse(), [])
        self.assertEqual(self.browse(tile=(200, None, "mvt 9999920100100010000")), [], "the number the parcel had")
        for name, page, why in (
                ("first", (500, None), f"{self.SITE}/listings answered 500, not 200"),
                ("first", (200, None, '<script src="/_next/static/chunks/a.js">매물</script>'), f"{self.SITE}/listings answered 200 without '매물'"),
                ("first", (200, None, "<nav>매물</nav>"), f"{self.SITE}/ answered 200 without the code it runs"),
                ("code", (404, None), f"{self.SITE}/_next/static/chunks/a.js answered 404, not 200"),
                ("listing", (200, None, "<title>공짱 — 산업용 부동산 정보</title>"), f"{self.SITE}/listings/01 answered 200 without ' — 공짱</title>'"),
                ("parcel", (502, None), f"{self.SITE}/listings?p=parcel:{self.PNU}.summary answered 502, not 200"),
                ("manifest", (200, None, "{}"), f"{self.API}/manifest answered 200 without 'publication_units'"),
                ("search", (503, None), f"{self.API}/v1/search?q=T%201 answered 503, not 200"),
                ("search", (200, None, '{"lots": []}'), f"{self.API}/v1/search?q=T%201 answered 200 without a lot"),
                ("place", (404, None), f"{self.API}/v1/places/p answered 404, not 200"),
                ("document", (404, None), f"{self.API}/v1/parcels/by-pnu/{self.PNU} answered 404, not 200"),
                ("tile", (200, None, "mvt"), f"{self.API}{self.TILES}/{walk.tile_at(36.123, 127.123, 16)} answered 200 without the parcel on it"),
                ("photo", (404, None), f"{self.API}{walk.PHOTO}media/listing-photo/sha256/aa.png answered 404, not 200")):
            with self.subTest(name, why=why):
                self.assertEqual(self.browse(**{name: page}), [f"GET {why}"])
        for answer in ((503, None), (200, None, '{"items": []}'), (200, None, "<html>")):
            self.assertEqual(len(self.browse(list=answer)), 1, "no listing to open is a failure, not a pass")

    def test_a_stack_without_the_map_s_data_is_walked_by_its_screens_alone(self):
        self.assertEqual(self.browse(data=None), [])
        self.assertEqual([url for url in self.opener.opened if url.startswith(self.API)], [f"{self.API}/v1/listings"])

    def test_the_staff_door_is_walked_through_the_button_before_it(self):
        console, access = "https://console.example.invalid", f"https://team{walk.ACCESS}/cdn-cgi/access/login"
        app = {"client_id": "1", "redirect_uri": f"{console}/auth/callback"}
        button = f'<a href="{self.AUTHORIZE}?client_id=2&amp;state=s">'
        served = {f"{console}/": (302, f"{access}?meta=long"), access: (200, None, button),
                  self.AUTHORIZE: (302, "/ui/v2/login/login?authRequest=V2_1"), self.LOGIN: (200, None)}
        opener = SignInOpener(served)
        self.assertEqual(walk.staff_door(self.ISSUER, app, walk.getter(10, opener)), [])
        self.assertEqual(opener.opened[2:], [f"{self.AUTHORIZE}?client_id=2&state=s", self.LOGIN])
        for broken, why in (({access: (200, None, "<p>no way in</p>")}, f"GET {access} answered 200 without the button of the issuer's sign-in"),
                            ({f"{console}/": (502, None)}, f"GET {console}/ answered 502 without the button of the issuer's sign-in"),
                            ({self.LOGIN: (500, None)}, f"GET {self.LOGIN.split('?')[0]} answered 500, not 200")):
            self.assertEqual(walk.staff_door(self.ISSUER, app, walk.getter(10, SignInOpener({**served, **broken}))), [why])

    def test_every_web_app_is_walked_on_its_way_in_and_a_failure_names_its_app(self):
        apps = {"gongzzang": {"client_id": "2", "login": self.SITE},
                "dawneer": {"client_id": "1", "redirect_uri": "https://console.example.invalid/auth/callback"},
                "access": {"client_id": "3", "redirect_uri": f"https://team{walk.ACCESS}/callback"}}
        with mock.patch.object(walk, "sign_in", side_effect=lambda _issuer, app, _within: ["slow"] if app["client_id"] != "1" else []), \
                mock.patch.object(walk, "browse", return_value=["no map"]) as browse, \
                mock.patch.object(walk, "staff_door", return_value=["no button"]) as door:
            self.assertEqual(walk.walk(self.ISSUER, apps, "api", 10, "/manifest"),
                             {"staff": ["access: slow", "dawneer: no button"], "sign_in": ["gongzzang: slow"], "browse": ["gongzzang: no map"]})
        self.assertEqual(browse.call_args.args[:3], (self.SITE, "api", "/manifest"))
        door.assert_called_once()

    def test_the_sign_in_run_reads_the_members_api_onto_its_own_metric(self):
        services = {"api_edge.listing_api": {"hostname": "api.example.invalid"},
                    "api_edge.member_api": {"hostname": "api.example.invalid", "enabled": True,
                                            "health": {"kind": "http", "path": "/v1/terms", "status": 200}},
                    "b_gw": {"hostname": "b.example.invalid", "enabled": True,
                             "health": {"kind": "http", "path": "/", "status": 200}}}
        ssm = mock.Mock(**{"get_parameter.return_value": {"Parameter": {"Value": json.dumps({"gongzzang": {**self.APP, "login": self.SITE}})}}})
        site = SignInOpener({**self.BUTTON, self.AUTHORIZE: (302, f"{self.SITE}/login?authRequest=V2_1"), f"{self.SITE}/": (500, None)})
        cloudwatch = mock.Mock()
        probed, log = {}, io.StringIO()
        with contextlib.redirect_stdout(log), mock.patch.object(walk.urllib.request, "build_opener", return_value=site), \
                mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "ns", "SIGN_IN_PARAMETER": "p", "SIGN_IN_ISSUER": self.ISSUER,
                                          "SIGN_IN_WITHIN_SECONDS": "10", "SIGN_IN_SERVICES": "api_edge.member_api"}), \
                mock.patch.object(handler.boto3, "client", create=True, side_effect=lambda name: ssm if name == "ssm" else cloudwatch), \
                mock.patch.object(handler, "enabled_services", return_value=services), \
                mock.patch.object(handler, "load_probe", return_value=TileProbe({})), \
                mock.patch.object(handler, "probe_services",
                                  side_effect=lambda _probe, wanted, _samples: probed.update(wanted) or {"api_edge.member_api": []}):
            answer = handler.handler({"sign_in": True}, None)
        said = {line["service"]: line["failures"] for line in map(json.loads, log.getvalue().splitlines())}
        self.assertEqual(said["journey.sign_in"], [f"gongzzang: GET {self.SITE}/login answered 500, not 200"])
        self.assertIn(f"gongzzang: GET {self.SITE}/ answered 500, not 200", said["journey.browse"])
        self.assertEqual(len(said["journey.staff"]), 1, "no staff app in the parameter: a way in nobody walked is a failure")
        self.assertEqual(said["identity.sign_in"], said["journey.sign_in"] + said["journey.staff"])
        self.assertEqual(sorted(probed), ["api_edge.member_api"], "only the services the contract names")
        self.assertEqual(answer, {"failed": ["journey.browse", "journey.sign_in", "journey.staff", "identity.sign_in"]})
        data = [(one["MetricName"], one["Dimensions"][0]["Value"], one["Value"]) for call in cloudwatch.put_metric_data.call_args_list
                for one in call.kwargs["MetricData"]]
        self.assertEqual(data, [("ServiceFailed", name, value) for name, value in (
            ("journey.browse", 1.0), ("journey.sign_in", 1.0), ("journey.staff", 1.0), ("identity.sign_in", 1.0),
            ("api_edge.member_api", 0.0))], "no ServicesProbed: the quarter-hourly heartbeat stays its own")

    def test_the_sign_in_run_puts_its_own_metric_alone(self):
        cloudwatch = mock.Mock()
        with mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "ns"}):
            handler.put_sign_in(["slow"], cloudwatch)
        data = cloudwatch.put_metric_data.call_args.kwargs["MetricData"]
        self.assertEqual(data, [{"MetricName": "ServiceFailed", "Dimensions": [{"Name": "Service", "Value": "identity.sign_in"}], "Value": 1.0}])

    def test_the_stack_walks_it_on_its_own_schedule_and_alarms_on_a_failure_or_silence(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        schedule = text.split('resource "aws_scheduler_schedule" "edge_probe_sign_in"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn("input    = jsonencode({ sign_in = true })", schedule)
        self.assertIn("local.edge_probe.sign_in.schedule", schedule)
        alarm = text.split('resource "aws_cloudwatch_metric_alarm" "edge_probe_sign_in"', 1)[1].split("\n}\n", 1)[0]
        self.assertIn('dimensions          = { Service = "identity.sign_in" }', alarm)
        self.assertIn('treat_missing_data  = "breaching"', alarm)
        journeys = text.split('resource "aws_cloudwatch_metric_alarm" "edge_probe_journey"', 1)[1].split("\n}\n", 1)[0]
        self.assertEqual(set(re.findall(r'^    (\w+) += "', journeys, re.MULTILINE)), set(walk.JOURNEYS))
        self.assertIn('treat_missing_data  = "breaching"', journeys)
        self.assertIn('actions   = ["ssm:GetParameter"]', text)
        config = (STACK / "identity-config.tf").read_text(encoding="utf-8")
        self.assertIn("tofu output -json sign_in_probe > /results/sign_in_probe.json", config)
        self.assertIn('--name \\"$SIGN_IN_PARAMETER\\" --type String --overwrite', config)
        main = (PLATFORM / "infra/identity-zitadel/main.tf").read_text(encoding="utf-8")
        output = main.split('output "sign_in_probe"', 1)[1].split("\n}\n", 1)[0]
        self.assertNotIn("secret", output)
        for apps in ("zitadel_application_oidc.console", "zitadel_application_oidc.member", "zitadel_application_oidc.access"):
            self.assertIn(apps, output, "every web app a person signs in through is walked")
        self.assertIn("terraform_data.identity_config", text.split('resource "aws_lambda_function" "edge_probe"', 1)[1].split("\n}\n", 1)[0])
        contract = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
        sign_in = contract["edge_probe"]["sign_in"]
        self.assertLessEqual(sign_in["within_seconds"], 30)
        self.assertGreaterEqual(sign_in["period_seconds"], 60)


if __name__ == "__main__":
    unittest.main()
