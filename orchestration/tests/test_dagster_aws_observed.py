"""Observed sources (orchestration/foundation_dagster/observed.py, W135, coordinator 2026-12-09).

A store outside the catalog that a load reads is an asset `observed/<name>` whose data version its sensor records when
the store's head moved; the map-edit ledger lane depends on the gateway's store and starts on that change, never on a
clock, and the stale lane follows the served versions builds it reads.
"""
from __future__ import annotations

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

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
ENTRY = CONTRACT["collect"]["observed_sources"]["map_edit_store"]


class Secrets:
    """Secrets Manager as the code server's role sees it: the observation slot alone."""

    def __init__(self):
        self.asked = []

    def get_secret_value(self, SecretId):  # noqa: N803 (boto3's name)
        self.asked.append(SecretId)
        return {"SecretString": "synthetic-observer-token"}


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheStoreIsObservedByItsHead(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from foundation_dagster import observed

        cls.observed = observed

    def heads(self, seqs):
        asked = []

        def fetch(url, bearer):
            asked.append((url, bearer))
            unit = url.rsplit("/", 1)[1]
            return {"unit": unit, "change_seq": seqs[unit]}

        secrets = Secrets()
        version = self.observed.head(CONTRACT, ENTRY, secrets, fetch)
        return version.value, asked, secrets.asked

    def test_the_head_is_each_unit_s_newest_change_read_with_the_observation_token(self):
        version, asked, slots = self.heads({"admin": 7, "complex": 3})
        self.assertEqual(version, "admin:7,complex:3")
        self.assertEqual([url for url, _ in asked], ["https://api.perfectory.io/v1/map-edits/head/admin",
                                                     "https://api.perfectory.io/v1/map-edits/head/complex"])
        self.assertEqual({bearer for _, bearer in asked}, {"synthetic-observer-token"})
        self.assertEqual(slots, [f"perfectory-platform/source/{CONTRACT['collect']['source_secrets'][ENTRY['token_secret']]}"] * 1)

    def test_the_head_is_read_under_a_name_the_edge_admits(self):
        urlopen = mock.MagicMock()
        urlopen.return_value.__enter__.return_value.read.return_value = b'{"unit": "admin", "change_seq": 7}'
        with mock.patch.object(self.observed.urllib.request, "urlopen", urlopen):
            answer = self.observed.read("https://api.perfectory.io/v1/map-edits/head/admin", "synthetic-observer-token")
        request = urlopen.call_args.args[0]
        self.assertEqual(answer, {"unit": "admin", "change_seq": 7})
        self.assertEqual(request.get_header("Authorization"), "Bearer synthetic-observer-token")
        self.assertEqual(request.get_header("User-agent"), self.observed.USER_AGENT)
        self.assertFalse(self.observed.USER_AGENT.startswith("Python-urllib"))

    def test_an_answer_that_is_not_a_head_is_refused(self):
        with self.assertRaises(ValueError):
            self.observed.head(CONTRACT, ENTRY, Secrets(), lambda url, bearer: {"unit": "admin", "edits": []})

    def test_a_store_in_the_database_is_observed_by_its_head_function_alone(self):
        executed = []

        class Cursor:
            def __enter__(self):
                return self

            def __exit__(self, *exc):
                return False

            def execute(self, query):
                executed.append(query)

            def fetchone(self):
                return ("3:2026-12-20 01:00:00+00",)

        class Connection:
            closed = False

            def cursor(self):
                return Cursor()

            def close(self):
                Connection.closed = True

        entry = CONTRACT["collect"]["observed_sources"]["listing_store"]
        version = self.observed.head(CONTRACT, entry, Secrets(), connect=Connection)
        self.assertEqual(version.value, "3:2026-12-20 01:00:00+00")
        self.assertEqual(executed, ["SELECT listing.listing_version_head()"])
        self.assertTrue(Connection.closed)
        with self.assertRaises(ValueError):
            self.observed.database_head("catalog.f(); DROP TABLE x", connect=Connection)

    def test_the_sensor_records_an_observation_only_when_the_head_moved(self):
        heads = iter(["admin:1,complex:0", "admin:1,complex:0", "admin:2,complex:0"])
        definitions = self.observed.definitions(["map_edit_store"], CONTRACT, secrets_factory=Secrets)
        [sensor] = definitions.sensors
        cursor, recorded = None, []
        original = self.observed.head
        try:
            self.observed.head = lambda platform, entry, secrets, fetch=None: dagster.DataVersion(next(heads))
            for _ in range(3):
                result = sensor.evaluate_tick(dagster.build_sensor_context(cursor=cursor))
                if result.asset_events:
                    [event] = result.asset_events
                    recorded.append(event.tags[dagster._core.definitions.data_version.DATA_VERSION_TAG])
                    cursor = result.cursor
        finally:
            self.observed.head = original
        self.assertEqual(recorded, ["admin:1,complex:0", "admin:2,complex:0"])
        self.assertEqual(sensor.minimum_interval_seconds, ENTRY["interval_seconds"])


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheFoldLanesStartOnTheirInputs(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        cls.module, cls.collect_lane = load()
        cls.defs = cls.module.defs

    def deps(self, table):
        graph = self.defs.resolve_asset_graph()
        return {key.to_user_string() for key in graph.get(dagster.AssetKey(["iceberg", *table.split(".")])).parent_keys}

    def test_the_ledger_follows_the_store_only_and_the_stale_table_the_served_builds(self):
        self.assertIn("observed/map_edit_store", self.deps("silver.map_edit_ledger"))
        self.assertNotIn("iceberg/gold/administrative_boundary", self.deps("silver.map_edit_ledger"))
        self.assertLessEqual({"iceberg/gold/administrative_boundary", "iceberg/gold/industrial_complex_boundary"},
                             self.deps("gold.map_edit_stale"))
        self.assertNotIn("iceberg/silver/map_edit_ledger", self.deps("gold.map_edit_stale"))
        self.assertIn("iceberg/silver/map_edit_ledger", self.deps("gold.administrative_boundary"))

    def test_the_customer_photo_copy_follows_the_listing_store(self):
        graph = self.defs.resolve_asset_graph()
        self.assertIn("observed/listing_store",
                      {key.to_user_string() for key in graph.get(dagster.AssetKey(["collect", "customer_photo_copy"])).parent_keys})

    def test_neither_fold_lane_has_a_beat(self):
        lanes = self.collect_lane.contract()["collect"]["lanes"]
        for job_id in ("map_edit_ledger", "map_edit_stale"):
            self.assertTrue(self.collect_lane.started_by_inputs(lanes[job_id]), job_id)
            self.assertNotIn("beat", lanes[job_id], job_id)


if __name__ == "__main__":
    unittest.main()
