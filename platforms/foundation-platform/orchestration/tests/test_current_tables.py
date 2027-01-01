"""The lanes of a national plan that would be held for a current table (orchestration/foundation_dagster/current_tables.py)."""

import json
import unittest

from foundation_dagster import collect_lane, current_tables


def never_built(_):
    """The catalog's metadata of a table whose mark names every declared table and no current one."""
    tables = {table: {"log": 1} for table in collect_lane.lakekeeper_declaration()["tables"]}
    return {"properties": {"foundation.release": json.dumps({"run": "r", "tables": tables})}}


class HowItStands(unittest.TestCase):
    def test_readers_find_the_current_table_the_edition_they_read_names(self):
        mark = {"run": "r", "tables": {"silver.t": {"log": 3, "current": 77}, "silver.new": {"log": 4}}}
        for table, marked, empty, built in (("silver.t", mark, False, True), ("silver.new", mark, False, False),
                                            ("silver.unloaded", mark, True, False), ("silver.t", None, False, False)):
            self.assertEqual(current_tables.current_state(table, marked), {"empty": empty, "built": built}, table)


class WhoIsHeld(unittest.TestCase):
    def held(self, state, planned=("build", "load"), upstream=("load",)):
        return [each["lane"] for each in current_tables.held_reads(
            {"build": ["silver.t"], "load": ["silver.t"]}, {"silver.t": state}, {"silver.t": {"load"}}, set(planned),
            {"build": set(upstream)})]

    def test_a_writer_of_the_plan_before_it_fills_it(self):
        self.assertEqual(self.held({"empty": False, "built": False}), [])

    def test_without_a_writer_before_it_the_table_must_be_built_now(self):
        never = {"empty": False, "built": False}
        self.assertEqual(self.held(never, planned=("build",)), ["build"])
        self.assertEqual(self.held(never, upstream=()), ["build"])
        for fine in ({**never, "built": True}, {**never, "empty": True}):
            self.assertEqual(self.held(fine, planned=("build",)), [])

    def test_a_writer_two_lanes_before_it_fills_it_too(self):
        # by_pnu_unit_price_bake reads gold.building_profile, whose build runs before the build it bakes (2026-12-22).
        never = {"empty": False, "built": False}
        self.assertEqual(current_tables.held_reads({"bake": ["gold.t"]}, {"gold.t": never}, {"gold.t": {"first"}},
                                                   {"first", "build", "bake"}, {"bake": {"build"}, "build": {"first"}}), [])

    def test_a_read_pinned_at_a_snapshot_asks_for_no_current_table(self):
        # map_edit_ledger reads the served boundaries at the snapshot an edit was made over.
        found = current_tables.check(never_built, {"map_edit_ledger"}, {})
        self.assertNotIn("gold.administrative_boundary", {each["table"] for each in found["held"]})

    def test_the_declared_inputs_of_a_lane_are_read_from_the_catalog(self):
        # The building profile's rehearsal of 2026-12-22 was held: none of its inputs' current tables was built.
        lane = "gold_building_profile_versions_build"
        found = current_tables.check(never_built, {lane}, {})
        self.assertGreater(found["read"], 5)
        self.assertEqual((found["built"], {each["lane"] for each in found["held"]}), (0, {lane}))
        self.assertIn("silver.building_register_unit", {each["table"] for each in found["held"]})
        self.assertIn(lane, collect_lane.lakekeeper_declaration()["lanes"])


if __name__ == "__main__":
    unittest.main()
