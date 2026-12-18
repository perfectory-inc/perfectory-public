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


class TheStack(unittest.TestCase):
    def test_the_alarms_lanes_are_the_by_pnu_workers_the_probe_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        self.assertIn('worker.smoke.lane if worker.smoke.kind == "by-pnu"', text)
        self.assertIn("for_each            = local.edge_probe_lanes", text)
        self.assertIn('treat_missing_data  = "breaching"', text, "a probe that stops running alarms")
        self.assertIn("aws_lambda_alias.by_pnu_smoke.arn", text, "the samples come through the existing read-only alias")
        self.assertFalse((PLATFORM.parents[1] / ".github/workflows/edge-probe.yml").exists())

    def test_the_package_holds_the_probe_and_what_it_reads(self):
        text = (STACK / "edge-probe.tf").read_text(encoding="utf-8")
        probe = (PLATFORM / "scripts/ops/by-pnu-edge-probe.py").read_text(encoding="utf-8")
        for relative in ("config/r2-connections.contract.json", "config/worker-deploys.contract.json",
                         "infra/lakehouse/contracts/data-go-kr-onbid.contract.json"):
            self.assertIn(f'"{relative}"', text)
            self.assertIn(relative, probe)
        self.assertIn('"scripts/ops/by-pnu-edge-probe.py"', text)


if __name__ == "__main__":
    unittest.main()
