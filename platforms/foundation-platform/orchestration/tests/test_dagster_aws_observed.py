"""Observed sources (orchestration/foundation_dagster/observed.py, W135, coordinator 2026-12-09).

A store outside the catalog that a load reads is an asset `observed/<name>` whose data version its sensor records when
the store's head moved; a lane that observes it depends on that asset and starts on that change, never on a clock.
"""
from __future__ import annotations

import json
import pathlib
import sys
import unittest

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "tests"))

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
ENTRY = CONTRACT["collect"]["observed_sources"]["listing_store"]


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheStoreIsObservedByItsHead(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from foundation_dagster import observed

        cls.observed = observed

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

        version = self.observed.database_head(ENTRY["database_head"], connect=Connection)
        self.assertEqual(version.value, "3:2026-12-20 01:00:00+00")
        self.assertEqual(executed, ["SELECT listing.listing_version_head()"])
        self.assertTrue(Connection.closed)
        with self.assertRaises(ValueError):
            self.observed.database_head("catalog.f(); DROP TABLE x", connect=Connection)

    def test_the_sensor_records_an_observation_only_when_the_head_moved(self):
        heads = iter(["1:a", "1:a", "2:b"])
        definitions = self.observed.definitions(["listing_store"], CONTRACT)
        [sensor] = definitions.sensors
        cursor, recorded = None, []
        original = self.observed.database_head
        try:
            self.observed.database_head = lambda name: dagster.DataVersion(next(heads))
            for _ in range(3):
                result = sensor.evaluate_tick(dagster.build_sensor_context(cursor=cursor))
                if result.asset_events:
                    [event] = result.asset_events
                    recorded.append(event.tags[dagster._core.definitions.data_version.DATA_VERSION_TAG])
                    cursor = result.cursor
        finally:
            self.observed.database_head = original
        self.assertEqual(recorded, ["1:a", "2:b"])
        self.assertEqual(sensor.minimum_interval_seconds, ENTRY["interval_seconds"])


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class ALaneStartsOnWhatItObserves(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from test_dagster_aws_collectors import load

        cls.module, cls.collect_lane = load()
        cls.defs = cls.module.defs

    def test_the_customer_photo_copy_follows_the_listing_store(self):
        graph = self.defs.resolve_asset_graph()
        self.assertIn("observed/listing_store",
                      {key.to_user_string() for key in graph.get(dagster.AssetKey(["collect", "customer_photo_copy"])).parent_keys})


if __name__ == "__main__":
    unittest.main()
