"""The lanes of a national plan that would be held for a current table (orchestration/foundation_dagster/current_tables.py)."""

import unittest

from foundation_dagster import collect_lane, current_tables


def history(rows=10, head=3):
    """Snapshot 2 appended the rows; 3 only compacted them."""
    return {"current-snapshot-id": head, "snapshots": [
        {"snapshot-id": 1, "summary": {"operation": "append", "total-records": "5"}},
        {"snapshot-id": 2, "parent-snapshot-id": 1, "summary": {"operation": "append", "total-records": str(rows)}},
        {"snapshot-id": 3, "parent-snapshot-id": 2, "summary": {"operation": "replace", "total-records": str(rows)}}]}


def current(of):
    return {"properties": {"foundation.current-of-snapshot": str(of), "foundation.current-snapshot": "77"}}


class HowItStands(unittest.TestCase):
    def test_it_stands_at_the_history_s_rows_past_a_compaction_and_not_past_an_append(self):
        self.assertEqual(current_tables.current_state(history(), current(2)),
                         {"empty": False, "built": True, "at_head": True})
        self.assertFalse(current_tables.current_state(history(), current(1))["at_head"])
        past = history(head=4)
        past["snapshots"].append({"snapshot-id": 4, "parent-snapshot-id": 3, "summary": {
            "operation": "append", "total-records": "12", "foundation.past-edition": "synthetic:20991101"}})
        self.assertTrue(current_tables.current_state(past, current(2))["at_head"])
        self.assertFalse(current_tables.current_state(past, current(1))["at_head"])

    def test_one_never_built_or_not_there_stands_nowhere(self):
        for never in (None, {}, {"properties": {}}):
            self.assertEqual(current_tables.current_state(history(), never),
                             {"empty": False, "built": False, "at_head": False})
        self.assertTrue(current_tables.current_state({"snapshots": []}, None)["empty"])


class WhoIsHeld(unittest.TestCase):
    def held(self, state, planned=("build", "load"), upstream=("load",)):
        return [each["lane"] for each in current_tables.held_reads(
            {"build": ["silver.t"], "load": ["silver.t"]}, {"silver.t": state}, {"silver.t": {"load"}}, set(planned),
            {"build": set(upstream)})]

    def test_a_writer_of_the_plan_before_it_fills_it(self):
        never = {"empty": False, "built": False, "at_head": False}
        self.assertEqual(self.held(never), [])
        self.assertEqual(self.held({**never, "built": True}), [])

    def test_without_a_writer_before_it_the_table_must_stand_now(self):
        behind = {"empty": False, "built": True, "at_head": False}
        self.assertEqual(self.held(behind, planned=("build",)), ["build"])
        self.assertEqual(self.held(behind, upstream=()), ["build"])
        self.assertEqual(self.held({**behind, "at_head": True}, planned=("build",)), [])

    def test_a_writer_two_lanes_before_it_fills_it_too(self):
        # by_pnu_unit_price_bake reads gold.building_profile, whose build runs before the build it bakes (2026-12-22).
        never = {"empty": False, "built": False, "at_head": False}
        self.assertEqual(current_tables.held_reads({"bake": ["gold.t"]}, {"gold.t": never}, {"gold.t": {"first"}},
                                                   {"first", "build", "bake"}, {"bake": {"build"}, "build": {"first"}}), [])

    def test_a_read_pinned_at_a_snapshot_asks_for_no_current_table(self):
        # map_edit_ledger reads the served boundaries at the snapshot an edit was made over.
        found = current_tables.check(lambda table: None if table.endswith("__current") else history(), {"map_edit_ledger"}, {})
        self.assertNotIn("gold.administrative_boundary", {each["table"] for each in found["held"]})

    def test_the_declared_inputs_of_a_lane_are_read_from_the_catalog(self):
        # The building profile's rehearsal of 2026-12-22 was held: none of its inputs' current tables was built.
        lane = "gold_building_profile_versions_build"
        found = current_tables.check(lambda table: None if table.endswith("__current") else history(), {lane}, {})
        self.assertGreater(found["read"], 5)
        self.assertEqual((found["built"], {each["lane"] for each in found["held"]}), (0, {lane}))
        self.assertIn("silver.building_register_unit", {each["table"] for each in found["held"]})
        self.assertIn(lane, collect_lane.lakekeeper_declaration()["lanes"])


if __name__ == "__main__":
    unittest.main()
