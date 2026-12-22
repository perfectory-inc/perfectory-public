"""A lane's contract step counts the Silver rows under an abolished 법정동 code that has no pair
(foundation_dagster/contract_judge.py `contract_region_codes_paired`).

A Gold reader translates a code only through a pair of `silver.legal_dong_code_change`, so a row
under an abolished code with none reaches no served parcel. The incident replayed here: the change
table held one year's changes, a source still shipped an older abolished code, and its rows were in
Silver and in no Gold. Tables, codes and counts are synthetic (99999).
"""

from __future__ import annotations

import pathlib
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from foundation_dagster import contract_judge  # noqa: E402

TABLE = "silver.example"
CHECK = "contract_region_codes_paired"
CONTRACTS = {
    TABLE: {"id": TABLE, "schema": [{"physicalName": TABLE, "properties": [{"name": "pnu"}]}]},
    "gold.example": {"id": "gold.example",
                     "schema": [{"physicalName": "gold.example", "properties": [{"name": "pnu"}]}]},
    "silver.unkeyed": {"id": "silver.unkeyed",
                       "schema": [{"physicalName": "silver.unkeyed", "properties": [{"name": "name"}]}]},
}
# The full table: a current code, a renumbered one with its pair, and two abolished with none.
CURRENT, RENUMBERED, OLD, OLDER = "9999910100", "9999910200", "9999810100", "9999710100"
SNAPSHOT_ROWS = [{"region_cd": RENUMBERED, "abolished_date": "20990701"},
                 {"region_cd": OLD, "abolished_date": "20970118"},
                 {"region_cd": OLDER, "abolished_date": None}]


class Run:
    """One check_region_codes run against fakes of the lakehouse (`lakehouse-query`) and Dagster."""

    def __init__(self, under=None, paired=(RENUMBERED,), last=None, snapshot=41, code_tables=True):
        self.queries, self.reports = [], []
        self.under = {} if under is None else under
        self.paired, self.last, self.snapshot, self.code_tables = paired, last, snapshot, code_tables
        paths = [SimpleNamespace(read_text=lambda encoding, name=name: name) for name in CONTRACTS]
        with mock.patch.object(contract_judge.yaml, "safe_load", CONTRACTS.__getitem__):
            contract_judge.check_region_codes(paths, self.read, self.latest, lambda *report: self.reports.append(report))

    def latest(self, wanted):
        assert wanted == [(TABLE, CHECK)], wanted
        return {} if self.last is None else {(TABLE, CHECK): self.last}

    def read(self, queries):
        self.queries.extend(queries)
        answers = []
        for table, sql, snapshot in queries:
            if table.startswith("silver.legal_dong_code") and not self.code_tables:
                answers.append({"table": table, "snapshot_id": None, "absent": True, "rows": []})
            elif table == "silver.legal_dong_code":
                # Only the newest full table, and only codes it holds as abolished alone.
                assert "max(snapshot_date)" in sql and "count_if(status = '존재') = 0" in sql, sql
                answers.append({"table": table, "snapshot_id": 7, "rows": SNAPSHOT_ROWS})
            elif table == "silver.legal_dong_code_change":
                assert "kind = 'pair'" in sql, sql
                answers.append({"table": table, "snapshot_id": 8, "rows": [{"old_code": code} for code in self.paired]})
            elif sql == "DESCRIBE {table}":
                assert table == TABLE, "only the Silver table keyed by pnu is read"
                answers.append({"table": table, "snapshot_id": self.snapshot, "rows": [{"column_name": "pnu"}]})
            else:
                # The count is of the snapshot the description read, and only of the unpaired codes.
                assert table == TABLE and snapshot == self.snapshot, (table, snapshot)
                assert f"'{RENUMBERED}'" not in sql and f"'{CURRENT}'" not in sql, sql
                answers.append({"table": table, "snapshot_id": snapshot,
                                "rows": [{"code": code, "n": n} for code, n in self.under.items() if f"'{code}'" in sql]})
        return answers

    def counted(self):
        return any(sql.startswith("SELECT substr(pnu, 1, 10)") for _, sql, _ in self.queries)

    def reported(self):
        """(passed, severity, metadata) of the one report."""
        ((table, check, passed, severity, metadata),) = self.reports
        assert (table, check) == (TABLE, CHECK), (table, check)
        return passed, severity, metadata


class RegionCodesArePaired(unittest.TestCase):
    def test_rows_under_an_abolished_code_with_no_pair_fail_and_are_named(self):
        # The incident: the source still ships the code abolished before the change table's first pair.
        run = Run(under={OLD: 11, OLDER: 3, RENUMBERED: 500, CURRENT: 900})
        passed, severity, metadata = run.reported()
        self.assertFalse(passed)
        # Silver keeps the source's PNU of its own date, and a row the change table carries nowhere is the bridge's
        # unplaced row. 2026-12-10: the demolitions' reload stopped on 210 such rows of 17 codes, every one on the
        # pairing's review list.
        self.assertEqual(severity, "WARN", "the rule only reports")
        self.assertEqual((metadata["unpaired_rows"], metadata["unpaired_codes"]), (14, 2))
        self.assertEqual(metadata["unplaced_reason"], "registry_pending")
        self.assertEqual(metadata["codes"], f"{OLD}(20970118):11,{OLDER}(-):3")
        self.assertEqual(metadata["snapshot_id"], "41")

    def test_a_renumbered_code_with_its_pair_passes(self):
        run = Run(under={RENUMBERED: 500, CURRENT: 900})
        passed, _, metadata = run.reported()
        self.assertTrue(passed)
        self.assertEqual((metadata["unpaired_rows"], metadata["codes"]), (0, "none"))

    def test_once_the_pair_is_recorded_the_same_rows_pass(self):
        # The fix is the change table's content: no row of the Silver table changed.
        before = Run(under={OLD: 11})
        after = Run(under={OLD: 11}, paired=(RENUMBERED, OLD, OLDER))
        self.assertFalse(before.reported()[0])
        self.assertTrue(after.reported()[0])
        self.assertFalse(after.counted(), "no unpaired abolished code is left to count")
        self.assertNotEqual(before.reported()[2]["rules"], after.reported()[2]["rules"])

    def test_an_unchanged_table_under_the_same_codes_is_not_counted_again(self):
        first = Run(under={OLD: 11})
        recorded = (False, first.reported()[2])
        run = Run(under={OLD: 11}, last=recorded)
        self.assertFalse(run.counted())
        self.assertEqual(run.reported(), (False, "WARN", first.reported()[2]))
        # A new snapshot of the table, or a pair appended, counts again.
        self.assertTrue(Run(under={OLD: 11}, last=recorded, snapshot=42).counted())
        self.assertTrue(Run(under={OLD: 11}, last=recorded, paired=(RENUMBERED, OLDER)).counted())

    def test_without_the_code_tables_the_rule_is_not_run(self):
        run = Run(under={OLD: 11}, code_tables=False)
        self.assertEqual(run.reports, [])


if __name__ == "__main__":
    unittest.main()
