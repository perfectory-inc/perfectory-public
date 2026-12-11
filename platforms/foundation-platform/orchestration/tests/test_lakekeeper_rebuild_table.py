"""rebuild-table.py (infra/aws-lakekeeper): the lane it re-executes is the declaration's one writer of the table, the
drop's output is refused on a failed check, and the evidence keeps its place (coordinator 2026-12-04; incident: the
2026-12-03 rebuild of silver.legal_dong_code held two equal tables on one day and had to be made again)."""

import importlib.util
import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("rebuild_table", PLATFORM / "infra" / "aws-lakekeeper" / "rebuild-table.py")
rebuild_table = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rebuild_table)


class RebuildTable(unittest.TestCase):
    def test_the_lane_is_the_declarations_one_writer(self) -> None:
        declaration = {"lanes": {"a": {"write": ["silver.x"]}, "b": {"select": ["silver.x"], "write": ["silver.y"]}}}
        self.assertEqual(rebuild_table.writer_lane("silver.x", declaration), "a")
        with self.assertRaises(SystemExit):
            rebuild_table.writer_lane("silver.z", declaration)

    def test_every_declared_table_of_the_generated_declaration_has_one_writer_or_none(self) -> None:
        declaration = json.loads(rebuild_table.DECLARATION.read_text(encoding="utf-8"))
        writers: dict[str, int] = {}
        for grants in declaration["lanes"].values():
            for table in grants.get("write", []):
                writers[table] = writers.get(table, 0) + 1
        self.assertEqual({table: count for table, count in writers.items() if count > 1}, {})
        self.assertEqual(rebuild_table.writer_lane("silver.legal_dong_code", declaration),
                         "legal_dong_code_snapshot_silver")

    def test_several_tables_name_each_writing_lane_once(self) -> None:
        # The HUB family lane writes twenty-two tables: one re-execution for all of them (W121g, 2026-12-05).
        declaration = {"lanes": {"family": {"write": ["silver.a", "silver.b"]}, "single": {"write": ["silver.c"]}}}
        contract = {"migrated_state": {"tables": {"silver.kept": {}}}}
        self.assertEqual(rebuild_table.lanes_of(["silver.a", "silver.c", "silver.b"], contract, declaration),
                         ["family", "single"])
        with self.assertRaises(SystemExit):
            rebuild_table.lanes_of(["silver.a", "silver.kept"], contract, declaration)

    def test_a_migrated_state_table_is_refused(self) -> None:
        # Coordinator 2026-12-04: the administrative boundaries carry the served ids (the parcel registry left the
        # list on 2026-12-12: one id rule set, rebuilt from Bronze to the same ids, root ADR-0113 addendum).
        contract = json.loads(rebuild_table.PROD_CONTRACT.read_text(encoding="utf-8"))
        tables = contract["migrated_state"]["tables"]
        self.assertIn("silver.administrative_boundary", tables)
        for table in tables:
            with self.assertRaises(SystemExit):
                rebuild_table.refuse_migrated_state(table, contract)
        rebuild_table.refuse_migrated_state("silver.legal_dong_code", contract)
        # lake-migrate-history reads each table's Basin source, its id and its key from here.
        declared = json.loads((rebuild_table.PLATFORM / "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json")
                              .read_text(encoding="utf-8"))["contracts"]
        for table, spec in tables.items():
            # basin_history: what was measured on Basin when it held nothing to copy (W135, coordinator 2026-12-09).
            self.assertEqual(set(spec) - {"basin_history"}, {"basin", "id", "key"}, table)
            names = {column["name"] for column in declared[table]["columns"]}
            self.assertLessEqual({spec["id"], *spec["key"]}, names, table)

    def test_a_failed_check_or_a_missing_evidence_line_stops_the_rebuild(self) -> None:
        evidence = {"note": "rebuild evidence", "metadata_location": "s3://b/tables/silver/x/metadata/1.metadata.json"}
        good = "\n".join([json.dumps({"check": "load silver.x", "ok": True}), json.dumps(evidence), "not json"])
        self.assertEqual(rebuild_table.drop_evidence(good)["metadata_location"], evidence["metadata_location"])
        with self.assertRaises(SystemExit):
            rebuild_table.drop_evidence(good + "\n" + json.dumps({"check": "drop silver.x without purge", "ok": False}))
        with self.assertRaises(SystemExit):
            rebuild_table.drop_evidence(json.dumps({"check": "load silver.x", "ok": True}))

    def test_the_evidence_is_kept_per_table_and_time_and_the_newest_run_is_re_executed(self) -> None:
        self.assertEqual(rebuild_table.evidence_keys("silver.x", "20991231T000000Z"),
                         ("control/evidence/lakekeeper_rebuild/silver.x/20991231T000000Z.json",
                          "control/evidence/lakekeeper_rebuild/silver.x/20991231T000000Z.metadata.json"))
        runs = [{"runId": "old", "creationTime": 1.0}, {"runId": "new", "creationTime": 2.0}]
        self.assertEqual(rebuild_table.newest_run(runs), "new")
        with self.assertRaises(SystemExit):
            rebuild_table.newest_run([])

    def test_a_table_whose_contract_the_release_does_not_carry_yet_is_named(self) -> None:
        # 2026-12-10: the apply made silver.building_register_apartment_price again from the release before #2204.
        here = {"silver.x": {"columns": ["key", "row_state"]}, "silver.y": {"columns": ["key"]}}
        released = {"silver.x": {"columns": ["key"]}, "silver.y": {"columns": ["key"]}}
        self.assertEqual(rebuild_table.unreleased(["silver.x", "silver.y"], released, here), ["silver.x"])
        self.assertEqual(rebuild_table.unreleased(["silver.y"], released, here), [])


if __name__ == "__main__":
    unittest.main()
