"""The tile edge's one rule (tile_edge.py)."""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import pathlib
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("tile_edge_under_test",
                                              PLATFORM / "orchestration/foundation_dagster/tile_edge.py")
tile_edge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(tile_edge)
GATEWAY = {"public_hostname": "new.example.test", "public_hostname_aliases": ["old.example.test"],
           "request_path": {"prefix": "/v1/tiles"}, "runtime_manifest": {"path": "/v1/tiles/runtime-manifest"},
           "proof_tile": "14/1/2"}
CLOSED = {**GATEWAY, "public_hostname_aliases": []}


def manifest(**bases):
    return {"manifest_generation": 7, "publication_units": {
        unit: {"source": {"tiles_url_template": f"{base}/{unit}-r1/{{z}}/{{x}}/{{y}}"}} for unit, base in bases.items()}}


class TheRule(unittest.TestCase):
    def test_every_unit_s_proof_tile_is_at_the_served_address_its_manifest_names(self):
        served = manifest(admin="https://new.example.test/v1/tiles", parcels="https://old.example.test/v1/tiles")
        self.assertEqual(tile_edge.tiles(GATEWAY, served),
                         ({"admin": "https://new.example.test/v1/tiles/admin-r1/14/1/2",
                           "parcels": "https://old.example.test/v1/tiles/parcels-r1/14/1/2"}, []))
        self.assertEqual(tile_edge.tiles(GATEWAY, served, read_on="origin.example.test")[0]["parcels"],
                         "https://origin.example.test/v1/tiles/parcels-r1/14/1/2")

    def test_an_address_the_contract_does_not_serve_is_named(self):
        for base in ("https://gone.example.test/v1/tiles", "https://new.example.test", "https://new.example.test/v1/tilesx"):
            with self.subTest(base=base):
                urls, failures = tile_edge.tiles(GATEWAY, manifest(admin=base))
                self.assertEqual((urls, len(failures)), ({}, 1))
                self.assertIn(base, failures[0])
        for nothing in (None, [], {}, {"publication_units": {}}):
            self.assertEqual(len(tile_edge.tiles(GATEWAY, nothing)[1]), 1)

    def test_an_address_opens_then_is_readdressed_then_its_old_one_goes(self):
        old, new = (manifest(admin=f"https://{host}.example.test/v1/tiles") for host in ("old", "new"))
        self.assertIsNone(tile_edge.refusal(GATEWAY, 200, old), "the new address opens beside the old")
        self.assertIn("old.example.test", tile_edge.refusal(CLOSED, 200, old), "2026-12-22: the old went first")
        self.assertIsNone(tile_edge.refusal(CLOSED, 200, new))
        # The serving gateway has another path: the new prefix was never opened beside it.
        self.assertIn("opens beside", tile_edge.refusal(CLOSED, 404, None))
        # No answer or a broken edge: the apply may be what mends it, and the smoke judges after it.
        for status in (0, 500, 530):
            self.assertIsNone(tile_edge.refusal(CLOSED, status, None))

    def test_the_gate_reads_the_serving_manifest_behind_the_front_door(self):
        connections = json.loads(tile_edge.CONNECTIONS.read_text(encoding="utf-8"))
        gateway = connections[tile_edge.GATEWAY]
        for base, code in ((f"https://{gateway['public_hostname']}{gateway['request_path']['prefix']}", 0),
                           ("https://gone.example.test", 1)):
            body = json.dumps(manifest(admin=base)).encode()
            with mock.patch.object(tile_edge, "get", return_value=(200, body)) as get, \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(tile_edge.main(), code)
            self.assertRegex(get.call_args.args[0], r"^https://tiles-origin\..*/runtime-manifest$")
        workflow = (PLATFORM.parents[1] / ".github/workflows/cloudflare-apply.yml").read_text(encoding="utf-8")
        cdn = workflow[workflow.index("name: Apply cdn"):workflow.index("name: Deploy the Workers")]
        self.assertLess(cdn.index("foundation_dagster/tile_edge.py"), cdn.index("name: Plan and apply"))


if __name__ == "__main__":
    unittest.main()
