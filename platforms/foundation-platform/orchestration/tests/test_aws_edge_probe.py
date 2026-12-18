"""The edge probe on AWS (infra/aws/edge-probe.tf, edge-probe/handler.py; root ADR-0327, coordinator 2026-12-18)."""

from __future__ import annotations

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
    probes nothing."""

    CONTRACT = "unused"

    def __init__(self, workers, failing=()):
        self.workers, self.failing = workers, set(failing)
        probe = self

        class Probe:
            def __init__(self, contract, base_url):
                self.failures, self.probed = [], []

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

    def production_workers(self, contract):
        return [(lane, f"{lane}.example.test") for lane in self.workers]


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

    def test_a_failing_lane_is_one_and_a_lane_without_a_sample_puts_no_metric(self):
        probe = FakeProbe(["parcel", "building", "unit-price"], failing=["parcel"])
        results = handler.probe_lanes(probe, {"parcel": "/s/parcel.json", "building": "/s/building.json"})
        self.assertEqual(sorted(results), ["building", "parcel"], "unit-price has no gate sample: not cut over")
        cloudwatch = mock.Mock()
        with mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "test/edge-probe"}):
            handler.put_metrics(results, cloudwatch)
        sent = cloudwatch.put_metric_data.call_args.kwargs
        self.assertEqual(sent["Namespace"], "test/edge-probe")
        self.assertEqual({(m["MetricName"], m.get("Dimensions", [{}])[0].get("Value"), m["Value"]) for m in sent["MetricData"]},
                         {("LaneFailed", "building", 0.0), ("LaneFailed", "parcel", 1.0), ("LanesProbed", None, 2.0)})

    def test_no_gate_sample_at_all_puts_zero_lanes_probed(self):
        results = handler.probe_lanes(FakeProbe(["parcel"]), {})
        cloudwatch = mock.Mock()
        with mock.patch.dict(os.environ, {"METRIC_NAMESPACE": "test/edge-probe"}):
            handler.put_metrics(results, cloudwatch)
        self.assertEqual(cloudwatch.put_metric_data.call_args.kwargs["MetricData"], [{"MetricName": "LanesProbed", "Value": 0.0}])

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


class TheDataApiLane(unittest.TestCase):
    EDGE = "https://api.example.test"
    JSON = {"content-type": "application/json"}

    def test_the_regions_list_through_the_edge_passes(self):
        probe = TileProbe({f"{self.EDGE}/v1/regions": (200, self.JSON, b'{"parent": null, "regions": [{"code": "99"}]}')})
        self.assertEqual(handler.probe_data_api(probe, self.EDGE), [])
        self.assertEqual(probe.asked, [f"{self.EDGE}/v1/regions"])

    def test_no_task_an_empty_list_or_a_page_fails_the_lane(self):
        for answer in ((530, {}, b"<html>"), (200, self.JSON, b'{"regions": []}'), (200, self.JSON, b"<html>")):
            self.assertEqual(len(handler.probe_data_api(TileProbe({f"{self.EDGE}/v1/regions": answer}), self.EDGE)), 1, answer)

    def test_the_handler_reads_the_lane_only_when_the_stack_names_it(self):
        probe = mock.Mock()
        with mock.patch.object(handler, "load_probe", return_value=probe), \
                mock.patch.object(handler, "fetch_samples", return_value={}), \
                mock.patch.object(handler, "probe_lanes", return_value={}), \
                mock.patch.object(handler, "probe_tiles", return_value=[]), \
                mock.patch.object(handler, "probe_data_api", return_value=["down"]) as data_api, \
                mock.patch.object(handler, "put_metrics") as put:
            context = types.SimpleNamespace(aws_request_id="req-1")
            with mock.patch.dict(os.environ, {"TILE_LANE": "tiles"}):
                os.environ.pop("DATA_API_LANE", None)
                handler.handler({}, context)
                data_api.assert_not_called()
            with mock.patch.dict(os.environ, {"TILE_LANE": "tiles", "DATA_API_LANE": "data-api", "DATA_API_URL": self.EDGE}):
                handler.handler({}, context)
        data_api.assert_called_once_with(probe, self.EDGE)
        self.assertEqual(put.call_args.args[0], {"tiles": [], "data-api": ["down"]})


class TheStack(unittest.TestCase):
    def test_the_alarms_lanes_are_the_by_pnu_workers_the_probe_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        self.assertIn('worker.smoke.lane if worker.smoke.kind == "by-pnu"], [local.edge_probe_tile_lane], keys(local.edge_probe_data_api)', text)
        self.assertIn("local.contract.data_api.service.desired_count > 0 ?", text, "the data API lane and its alarm only while it runs")
        self.assertIn("DATA_API_LANE = lane, DATA_API_URL = url", text, "the handler names the data API lane the alarms watch")
        self.assertIn("TILE_LANE        = local.edge_probe_tile_lane", text, "the handler names the tile lane the alarms watch")
        self.assertIn("for_each            = local.edge_probe_lanes", text)
        self.assertIn('treat_missing_data  = "breaching"', text, "a probe that stops running alarms")
        self.assertIn("aws_lambda_alias.by_pnu_smoke.arn", text, "the samples come through the existing read-only alias")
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
        for relative in ("config/load-test.contract.json", "config/cdn-front-door.contract.json"):
            self.assertIn(f'"{relative}"', text)
            self.assertIn(relative, reads)


if __name__ == "__main__":
    unittest.main()
