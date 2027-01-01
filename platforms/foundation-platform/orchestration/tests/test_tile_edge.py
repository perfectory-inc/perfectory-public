"""The tile edge's one rule (tile_edge.py), and the manifest asset that writes what it judges (tile_manifest.py)."""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import pathlib
import sys
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "tests"))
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
        workflow = (PLATFORM.parents[1] / ".github/workflows/aws-apply.yml").read_text(encoding="utf-8")
        self.assertIn("if: ${{ inputs.stack == 'cdn' }}\n        run: python3 platforms/foundation-platform/orchestration/foundation_dagster/tile_edge.py\n", workflow)
        self.assertLess(workflow.index("foundation_dagster/tile_edge.py"), workflow.index("name: Plan and apply"))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheManifestAsset(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        cls.module, cls.collect_lane = load()
        from foundation_dagster import tile_lane, tile_manifest

        cls.tile_lane, cls.tile_manifest = tile_lane, tile_manifest
        cls.platform = cls.collect_lane.contract()
        cls.lanes = tile_lane.tile_lanes(cls.platform["collect"]["lanes"])
        cls.repository = cls.module.defs.get_repository_def()
        cls.graph = cls.repository.asset_graph

    def test_it_is_below_every_step_that_moves_an_active_release_and_in_each_one_s_job(self):
        moved = {self.tile_lane.key(lane, part) for lane in self.lanes.values() for part in ("release", "address")}
        self.assertEqual(set(self.graph.get(self.tile_manifest.KEY).parent_keys), moved)
        for job_id in self.lanes:
            for job in (f"{job_id}_job", f"{job_id}_address"):
                with self.subTest(job=job):
                    keys = set(self.repository.get_job(job).asset_layer.executable_asset_keys)
                    self.assertIn(self.tile_manifest.KEY, keys)
        self.assertEqual(self.repository.get_job("admin_tile_bake_manifest").run_tags,
                         self.collect_lane.run_tags(self.platform, "admin_tile_bake", self.lanes["admin_tile_bake"]))

    def test_no_step_that_moves_a_release_writes_the_manifest_itself(self):
        root = PLATFORM
        callers = {path.name for area in ("crates", "services") for path in (root / area).glob("**/src/**/*.rs")
                   if "publish_active_runtime_manifest(" in path.read_text(encoding="utf-8")}
        self.assertEqual(callers, {"vector_tile_manifest.rs", "lakehouse_tile_bake_assets.rs"})
        assets = (root / "crates/publisher/foundation-publisher-tiles/src/lakehouse_tile_bake_assets.rs").read_text(encoding="utf-8")
        self.assertEqual(assets.count("publish_active_runtime_manifest("), 1)

    def test_one_moved_unit_starts_it_though_other_units_never_moved_and_only_once(self):
        moved = [self.tile_lane.key(lane, part) for lane in self.lanes.values() for part in ("release", "address")]
        condition = self.graph.get(self.tile_manifest.KEY).automation_condition

        @dagster.asset(key=self.tile_manifest.KEY, deps=moved, automation_condition=condition)
        def manifest_asset():
            pass

        upstream = [dagster.AssetSpec(key) for key in moved]
        defs = dagster.Definitions(assets=[manifest_asset, *upstream])
        instance = dagster.DagsterInstance.ephemeral()
        first = dagster.evaluate_automation_conditions(defs=defs, instance=instance)
        instance.report_runless_asset_event(dagster.AssetMaterialization(moved[0]))
        second = dagster.evaluate_automation_conditions(defs=defs, instance=instance, cursor=first.cursor)
        self.assertEqual(second.total_requested, 1)
        instance.report_runless_asset_event(dagster.AssetMaterialization(self.tile_manifest.KEY))
        third = dagster.evaluate_automation_conditions(defs=defs, instance=instance, cursor=second.cursor)
        self.assertEqual(third.total_requested, 0)

    def judged(self, generation, *answers):
        """The check against manifests answered in turn; a tile answers its body."""
        gateway = json.loads(self.tile_manifest.tile_edge.CONNECTIONS.read_text(encoding="utf-8"))["vector_tile_gateway"]
        base, queue = f"https://{gateway['public_hostname']}{gateway['request_path']['prefix']}", list(answers)

        def read(url):
            if url.endswith("/runtime-manifest"):
                found, tile_base = queue.pop(0) if len(queue) > 1 else queue[0]
                return 200, json.dumps({**manifest(admin=tile_base or base), "manifest_generation": found}).encode()
            return (200, b"mvt") if self.tile_answers else (404, b"")

        slept = []
        return self.tile_manifest.served(generation, read, slept.append), slept

    def test_the_check_holds_the_public_manifest_to_the_generation_written_and_its_tiles(self):
        self.tile_answers = True
        self.assertEqual(self.judged(27, (27, None)), ([], []))
        self.assertEqual(self.judged(27, (26, None), (27, None))[0], [], "the edge's copy of the one before")
        self.assertEqual(self.judged(27, (28, None))[0], [], "another run wrote after this one")
        failures, slept = self.judged(27, (25, None))
        self.assertIn("generation 25; Catalog's is 27", failures[0])
        self.assertEqual(len(slept), self.tile_manifest.TRIES - 1)
        self.assertEqual(len(self.judged(27, (27, "https://gone.example.test"))[0]), 1)
        self.tile_answers = False
        self.assertIn("answered 404", self.judged(27, (27, None))[0][0])


if __name__ == "__main__":
    unittest.main()
