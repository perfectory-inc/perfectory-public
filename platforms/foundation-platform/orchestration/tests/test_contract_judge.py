"""A lane's contract step judges each rule of a data contract and does not scan a table it already counted
(foundation_dagster/contract_judge.py check_contracts, lakehouse).

Each allowed-values verdict records the table's snapshot and a fingerprint of its rules; Dagster keeps every
evaluation. An unchanged table is not counted again, a recorded failure still fails, and a new snapshot or a changed
rule is counted again. Table and values are synthetic.
"""

from __future__ import annotations

import pathlib
import sys
import unittest
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from foundation_dagster import contract_judge  # noqa: E402

CONTRACT = {
    "id": "gold.example",
    "schema": [{
        "physicalName": "gold.example",
        "properties": [
            {"name": "pnu"},
            {"name": "status", "quality": [{"metric": "invalidValues", "arguments": {"validValues": ["a", "b"]}}]},
        ],
    }],
}
STATUS = ("gold.example", "contract_allowed_values_status")
COLUMNS = ("gold.example", "contract_columns_present")


class Run:
    """One check_contracts run against fakes of the lakehouse (`lakehouse-query`) and Dagster."""

    def __init__(self, snapshot, last=None, absent=False):
        self.queries, self.reports = [], []
        self.snapshot, self.absent, self.last = snapshot, absent, last
        with mock.patch.object(contract_judge.yaml, "safe_load", lambda _text: CONTRACT):
            contract_judge.check_contracts([SimpleNamespace(read_text=lambda encoding: "")], self.read, self.latest,
                                           lambda *report: self.reports.append(report))

    def latest(self, wanted):
        assert wanted == [STATUS], wanted
        return {} if self.last is None else {STATUS: self.last}

    def read(self, queries):
        self.queries.extend(queries)
        answers = []
        for table, sql, snapshot in queries:
            if self.absent:
                answers.append({"table": table, "snapshot_id": None, "absent": True, "rows": []})
            elif sql == "DESCRIBE {table}":
                assert snapshot is None, snapshot
                answers.append({"table": table, "snapshot_id": self.snapshot,
                                "rows": [{"column_name": "pnu"}, {"column_name": "status"}]})
            elif sql.startswith("SELECT count(*)"):
                # The count is of the snapshot the description read, never of a newer one.
                assert snapshot == self.snapshot, (snapshot, self.snapshot)
                answers.append({"table": table, "snapshot_id": snapshot, "rows": [{"total": 10, "f0": 2}]})
            else:
                raise AssertionError(sql)
        return answers

    def counted(self):
        return any(sql.startswith("SELECT count(*)") for _, sql, _ in self.queries)

    def reported(self, check):
        """(passed, severity, metadata) of the one report of `check`."""
        (found,) = [(passed, severity, metadata) for _, name, passed, severity, metadata in self.reports if name == check]
        return found


class SkipsUnchangedTables(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rules = contract_judge.rules_fingerprint(["status"], {"status": ["a", "b"]})

    def test_a_first_check_counts_and_records_the_snapshot_and_the_rules(self):
        run = Run(41)
        self.assertTrue(run.counted())
        passed, severity, metadata = run.reported(STATUS[1])
        self.assertFalse(passed)
        self.assertEqual(severity, "ERROR")
        self.assertEqual((metadata["snapshot_id"], metadata["rules"], metadata["invalid_rows"]), ("41", self.rules, 2))
        self.assertEqual(run.reported(COLUMNS[1])[:2], (True, "ERROR"))

    def test_an_unchanged_table_is_not_counted_and_its_recorded_verdict_stands(self):
        for passed, invalid in ((True, 0), (False, 2)):
            recorded = {"snapshot_id": "41", "rules": self.rules, "invalid_rows": invalid}
            run = Run(41, (passed, recorded))
            self.assertFalse(run.counted())
            self.assertEqual(run.reported(STATUS[1]), (passed, "ERROR", recorded))
            self.assertEqual(run.reported(COLUMNS[1])[0], True)

    def test_a_new_snapshot_is_counted_again(self):
        run = Run(42, (True, {"snapshot_id": "41", "rules": self.rules, "invalid_rows": 0}))
        self.assertTrue(run.counted())
        self.assertEqual(run.reported(STATUS[1])[2]["snapshot_id"], "42")

    def test_a_changed_rule_is_counted_again_on_the_same_snapshot(self):
        run = Run(41, (True, {"snapshot_id": "41", "rules": "other-rules", "invalid_rows": 0}))
        self.assertTrue(run.counted())

    def test_a_table_the_catalog_does_not_hold_gets_no_verdict(self):
        run = Run(None, absent=True)
        self.assertFalse(run.counted())
        self.assertEqual(run.reports, [])

    def test_the_count_reads_the_fields_allowed_values_at_the_table_s_snapshot(self):
        run = Run(41)
        ((table, sql, snapshot),) = [query for query in run.queries if query[1].startswith("SELECT count(*)")]
        self.assertEqual((table, snapshot), ("gold.example", 41))
        self.assertEqual(sql, "SELECT count(*) AS total, count_if(status IS NOT NULL AND status NOT IN ('a', 'b')) AS f0 FROM {source}")

    def test_an_evaluation_without_a_snapshot_is_counted_again(self):
        run = Run(41, (True, {"invalid_rows": 0}))
        self.assertTrue(run.counted())


class APersonAcceptsTheRows(unittest.TestCase):
    """launch-run's `rows`: for one run, the rows check of a table passes at the two counts its launcher wrote."""

    def test_the_counts_written_pass_and_any_other_refuses_again(self):
        found = {"previous_rows": 6041, "rows": 3307}
        for counts, passes in (([6041, 3307], True), ([6041, 3306], False), ([6040, 3307], False), (None, False)):
            passed, findings = contract_judge.accept_rows(False, dict(found), counts)
            self.assertIs(passed, passes, counts)
            self.assertEqual(contract_judge.ACCEPTED in findings, counts is not None)
        self.assertEqual(contract_judge.accept_rows(True, found, [1, 2]), (True, found), "a pass needs no word")

    def test_a_refusal_says_the_counts_and_how_they_are_accepted(self):
        line = contract_judge.refusal("x_silver", "silver.x", contract_judge.ROWS_BY_SIDO, {"previous_rows": 6041, "rows": 3307})
        self.assertEqual(line, 'silver.x contract_rows_by_sido: 6041 rows -> 3307 rows; if that is right: launch-run lane '
                               'x_silver rows {"silver.x": [6041, 3307]}')
        self.assertEqual(contract_judge.refusal("x_silver", "silver.x", contract_judge.KEY_UNIQUE,
                                                {"duplicated_rows": 78, "duplicated_keys": 38}),
                         "silver.x contract_key_unique: 78 rows share 38 keys")
        self.assertEqual(contract_judge.refusal("x_silver", *STATUS, {"invalid_rows": 2}),
                         f"{STATUS[0]} {STATUS[1]}: 2 rows")


class ThePublishersAnswers(unittest.TestCase):
    """`lakehouse-query` answers in the file the caller names: its stdout is its log."""

    def ask(self, answers, *queries):
        def run(lines, arguments):
            self.assertEqual((len(lines), arguments[0]), (len(queries), "--answers"))
            pathlib.Path(arguments[1]).write_text(answers, encoding="utf-8")
        return contract_judge.lakehouse([(table, "SELECT 1 FROM {source}", None) for table in queries], run)

    def test_each_query_has_its_answer(self):
        self.assertEqual(self.ask('{"table": "silver.t", "snapshot_id": 7, "rows": []}\n', "silver.t"),
                         [{"table": "silver.t", "snapshot_id": 7, "rows": []}])

    def test_an_answer_short_of_the_queries_is_not_a_verdict(self):
        with self.assertRaises(contract_judge.NotCounted):
            self.ask('{"table": "silver.t", "snapshot_id": 7, "rows": []}\n', "silver.t", "silver.u")


if __name__ == "__main__":
    unittest.main()
