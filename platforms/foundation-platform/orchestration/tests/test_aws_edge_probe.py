"""The edge probe on AWS (infra/aws/edge-probe.tf, edge-probe/handler.py; root ADR-0327, coordinator 2026-12-18 and
2026-12-19): what it watches is the generated public services list, and each service fails on its health or its SLO."""

from __future__ import annotations

import datetime
import importlib.util
import io
import json
import os
import pathlib
import sys
import tempfile
import types
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
STACK = PLATFORM / "infra/aws"

sys.modules.setdefault("boto3", types.ModuleType("boto3"))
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
        return {}


def by_pnu(lane, door=None):
    return {"hostname": f"{lane}.example.test", "health": {"kind": "by-pnu", "lane": lane}, "enabled": True,
            **({"door": door} if door else {})}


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
    def setUp(self):
        load = TileProbe.load(PLATFORM / "config/load-test.contract.json")
        door = TileProbe.load(PLATFORM / "config/cdn-front-door.contract.json")["doors"][load["tile_manifest"]["door"]]
        gateway = TileProbe.load(TileProbe.CONTRACT)["vector_tile_gateway"]
        self.page = f"https://{door['public_hostname']}"
        self.manifest = self.page + load["tile_manifest"]["path"]
        self.relay = self.page + load["tile_manifest"]["relay_prefix"]
        self.tiles = f"https://{gateway['public_hostname']}"
        self.content_type = gateway["content_type"]
        west, south, east, north = load["sampling"]["bbox"]
        self.middle = ((west + east) / 2, (south + north) / 2)

    def manifest_of(self, **zooms):
        return json.dumps({"publication_units": {name: {
            "source": {"tiles_url_template": f"{self.relay}/{name}-release-1/{{z}}/{{x}}/{{y}}"},
            "layers": {name: {"tile_min_zoom": z}}} for name, z in zooms.items()}}).encode()

    def tile(self, name, z):
        x, y = handler.tile_of(*self.middle, z)
        return f"{self.tiles}/{name}-release-1/{z}/{x}/{y}"

    def test_each_unit_s_current_release_is_read_on_the_tile_host_at_its_lowest_zoom(self):
        probe = TileProbe({self.manifest: (200, {}, self.manifest_of(admin=5, parcels=14)),
                           self.tile("admin", 5): (200, {"content-type": self.content_type}, b"mvt"),
                           self.tile("parcels", 14): (200, {"content-type": self.content_type}, b"mvt")})
        self.assertEqual(handler.probe_tiles(probe), [])
        self.assertEqual(probe.asked, [self.manifest, self.tile("admin", 5), self.tile("parcels", 14)])

    def test_an_empty_or_missing_tile_fails_the_lane(self):
        probe = TileProbe({self.manifest: (200, {}, self.manifest_of(admin=5, parcels=14)),
                           self.tile("admin", 5): (204, {}, b""),
                           self.tile("parcels", 14): (200, {"content-type": self.content_type}, b"")})
        self.assertEqual(len(handler.probe_tiles(probe)), 2)

    def test_a_manifest_without_units_fails_the_lane(self):
        self.assertEqual(len(handler.probe_tiles(TileProbe({self.manifest: (200, {}, b"<html>")}))), 1)
        self.assertEqual(len(handler.probe_tiles(TileProbe({}))), 1)

    def test_the_middle_of_the_box_is_the_web_mercator_tile_under_it(self):
        self.assertEqual(handler.tile_of(0.0, 0.0, 1), (1, 1))
        self.assertEqual(handler.tile_of(-180.0, 85.0, 3), (0, 0))


NOW = datetime.datetime(2026, 12, 19, 6, 0, tzinfo=datetime.UTC)
SLO = {"objective": 0.999, "min_requests": 100, "windows": [{"hours": 1, "burn_rate": 14.4}, {"hours": 6, "burn_rate": 6}]}


class TheSlo(unittest.TestCase):
    def test_a_service_fails_when_a_window_burns_its_budget_too_fast(self):
        failures = handler.burn_failures({
            "quiet": {1: (50.0, 40.0), 6: (99.0, 90.0)},
            "fine": {1: (10000.0, 10.0), 6: (60000.0, 50.0)},
            "fast": {1: (1000.0, 15.0), 6: (6000.0, 15.0)},
            "slow": {1: (1000.0, 1.0), 6: (6000.0, 40.0)},
        }, SLO)
        self.assertEqual(failures["quiet"], [], "fewer than min_requests says nothing")
        self.assertEqual(failures["fine"], [])
        self.assertEqual(len(failures["fast"]), 1, "1.5% of an hour burns 15 times as fast")
        self.assertEqual(len(failures["slow"]), 1, "0.67% of six hours burns its budget more than 6 times as fast")

    def test_a_door_s_requests_come_from_its_distribution_s_own_metrics(self):
        services = {"tiles_gw": {**http("tiles.example.test", "/x", 404), "door": "tiles"},
                    "api.listing": http("api.example.test", "/v1/q", 200)}
        cloudfront = mock.Mock()
        cloudfront.get_paginator.return_value.paginate.return_value = [{"DistributionList": {"Items": [
            {"Id": "E1", "Aliases": {"Items": ["tiles.example.test"]}}, {"Id": "E2", "Aliases": {"Items": ["other.test"]}}]}}]
        recent, old = NOW - datetime.timedelta(minutes=30), NOW - datetime.timedelta(hours=3)
        cloudwatch = mock.Mock()
        cloudwatch.get_paginator.return_value.paginate.return_value = [{"MetricDataResults": [
            {"Id": "r0", "Timestamps": [recent, old], "Values": [100.0, 300.0]},
            {"Id": "e0", "Timestamps": [recent, old], "Values": [10.0, 0.0]}]}]
        totals = handler.cloudfront_totals(services, [1, 6], NOW, cloudfront, cloudwatch)
        self.assertEqual(totals, {"tiles_gw": {1: (100.0, 10.0), 6: (400.0, 10.0)}}, "the API is not behind a door")
        queries = cloudwatch.get_paginator.return_value.paginate.call_args.kwargs["MetricDataQueries"]
        self.assertEqual({q["MetricStat"]["Metric"]["MetricName"] for q in queries}, {"Requests", "5xxErrorRate"})
        self.assertIn({"Name": "DistributionId", "Value": "E1"}, queries[0]["MetricStat"]["Metric"]["Dimensions"])

    def test_a_service_without_a_door_is_counted_from_cloudflare_s_analytics(self):
        services = {"tiles_gw": {**http("tiles.example.test", "/x", 404), "door": "tiles"},
                    "api.listing": http("api.example.test", "/v1/q", 200)}
        asked = []

        def post(request):
            asked.append(request)
            groups = [{"count": 90, "dimensions": {"clientRequestHTTPHost": "api.example.test", "edgeResponseStatus": 200}},
                      {"count": 10, "dimensions": {"clientRequestHTTPHost": "api.example.test", "edgeResponseStatus": 502}}]
            return {"data": {"viewer": {"zones": [{"w1": groups, "w6": groups + groups}]}}}

        totals = handler.cloudflare_totals(services, [1, 6], NOW, "zone-1:token-1", post)
        self.assertEqual(totals, {"api.listing": {1: (100.0, 10.0), 6: (200.0, 20.0)}})
        body = json.loads(asked[0].data)
        self.assertEqual(body["variables"]["zone"], "zone-1")
        self.assertEqual(body["variables"]["w1"]["clientRequestHTTPHost_in"], ["api.example.test"])
        self.assertEqual(asked[0].get_header("Authorization"), "Bearer token-1")
        with self.assertRaises(RuntimeError):
            handler.cloudflare_totals(services, [1], NOW, "z:t", lambda request: {"errors": [{"message": "no"}]})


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
    DOORS = {"doors": {"a": {"gateway": "a_gw", "answered_by": "cloudfront"}, "b": {"gateway": "b_gw", "answered_by": "cloudflare"},
                       "web_preview": {"public_hostname": "w.example.test", "answered_by": "cloudfront",
                                       "health": {"path": "/", "status": 200}}}}
    AWS = {"api_edge": {"apis": {"one_api": "x.json", "two_api": "y.json"}},
           "one_api": {"health": {"path": "/v1/one", "status": 200}, "service": {"desired_count": 1}},
           "two_api": {"health": {"path": "/v1/two", "status": 200}, "service": {"desired_count": 0}}}

    def test_every_public_hostname_is_a_service_with_its_health(self):
        services = declared.public_services(self.HOSTS, self.DEPLOYS, self.DOORS, self.AWS)["services"]
        self.assertEqual(services["a_gw"], {"hostname": "a.example.test", "health": {"kind": "by-pnu", "lane": "a"},
                                            "enabled": True, "door": "a"})
        self.assertEqual(services["b_gw"], {"hostname": "b.example.test", "enabled": True,
                                            "health": {"kind": "http", "path": "/x", "status": 404}}, "no CloudFront door")
        self.assertEqual(services["api_edge.one_api"]["health"], {"kind": "http", "path": "/v1/one", "status": 200})
        self.assertFalse(services["api_edge.two_api"]["enabled"], "an API with no task is not watched yet")
        self.assertEqual(services["web_preview"]["door"], "web_preview")

    def test_a_public_service_without_a_health_read_is_refused(self):
        with self.assertRaises(declared.DefinitionError):
            declared.public_services({"public": {**self.HOSTS["public"], "c_gw": "c.example.test"}}, self.DEPLOYS, self.DOORS, self.AWS)
        with self.assertRaises(declared.DefinitionError):
            declared.public_services(self.HOSTS, self.DEPLOYS, self.DOORS, {**self.AWS, "two_api": {"service": {"desired_count": 0}}})


class TheStack(unittest.TestCase):
    def test_the_alarms_watch_the_generated_services_the_probe_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        self.assertIn('file("${path.module}/../../config/public-services.v1.json")).services', text)
        self.assertIn("for_each            = local.edge_probe_services", text)
        self.assertIn('treat_missing_data  = "breaching"', text, "a probe that stops running alarms")
        self.assertIn("aws_lambda_alias.by_pnu_smoke.arn", text, "the samples come through the existing read-only alias")
        self.assertIn("aws_iam_role.edge_probe.arn", text, "the analytics slot's policy admits the probe alone")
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
        reads = (STACK / "edge-probe/handler.py").read_text(encoding="utf-8")
        for relative in ("config/load-test.contract.json", "config/cdn-front-door.contract.json",
                         "config/public-services.v1.json", "config/aws-platform.contract.json"):
            self.assertIn(f'"{relative}"', text)
            self.assertIn(relative, reads)


if __name__ == "__main__":
    unittest.main()
