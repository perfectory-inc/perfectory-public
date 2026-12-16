"""Every Lakekeeper table carries three checks after each load (scripts/ops/data-quality-check.py check_table_health,
orchestration/dagster/table_health.py, root ADR-0609 addendum 2026-12-15): one current row per key, no 시도 losing its
rows, and the resolver's placed and inferred rows not worsening. The SQL runs here on DuckDB over synthetic rows (PNUs in the
repository-reserved 99999 range, 시도 codes 98 and 97 in their own column): the lakehouse is a fake of `lakehouse-query`, Dagster's previous evaluation a fake of its event log.
"""

from __future__ import annotations

import json
import pathlib
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "scripts/ops"))

from test_internal_http import load_quality_job  # noqa: E402

try:
    import duckdb
except ImportError:  # pragma: no cover - the CI image has it
    duckdb = None

TABLE = "silver.example"
CHANGES = "silver.legal_dong_code_change"


def contract(rules):
    return {"id": TABLE, "customProperties": [
        {"property": "currentRowsSql", "value": "SELECT {columns} FROM {source} WHERE {filter} AND row_state <> 'removed'"}],
        "schema": [{"physicalName": TABLE, "properties": [{"name": "pnu"}], "quality": rules}]}


KEYED = {"type": "library", "metric": "duplicateValues", "arguments": {"properties": ["pnu"]}, "mustBe": 0}
ROWS = {"type": "custom", "engine": "foundation", "implementation": {"check": "rows_by_sido", "property": "sido_code"}}
PLACED = {"type": "custom", "engine": "foundation",
          "implementation": {"check": "resolution", "identity": "place_id", "estimated": "method_kind", "group": "source"}}


@unittest.skipIf(duckdb is None, "DuckDB runs the checks' SQL")
class TheTableChecks(unittest.TestCase):
    def setUp(self):
        self.job = load_quality_job()

    def run_checks(self, rows, rules, previous=None, snapshot=7, changes=(), inputs=None):
        """One check_table_health run: `rows` (pnu, place_id, method_kind, source, row_state) as the table at
        `snapshot`, `previous` {check: (passed, metadata)} as Dagster's newest evaluations."""
        con = duckdb.connect()
        con.execute("CREATE TABLE t (pnu VARCHAR, place_id VARCHAR, method_kind VARCHAR, source VARCHAR, row_state VARCHAR, "
                    "sido_code VARCHAR)")
        if rows:
            con.executemany("INSERT INTO t VALUES (?, ?, ?, ?, ?, ?)", [(*row, row[0][:2]) if len(row) == 5 else row
                                                                      for row in rows])
        con.execute("CREATE TABLE c (kind VARCHAR, old_code VARCHAR, new_code VARCHAR)")
        if changes:
            con.executemany("INSERT INTO c VALUES ('pair', ?, ?)", changes)
        queries, reports = [], []

        def read(asked):
            answers = []
            for table, sql, _snapshot in asked:
                queries.append((table, sql))
                if sql.startswith("DESCRIBE"):
                    answers.append({"table": table, "snapshot_id": snapshot, "rows": []})
                    continue
                result = con.execute(sql.replace("{source}", "c" if table == CHANGES else "t"))
                names = [item[0] for item in result.description]
                answers.append({"table": table, "snapshot_id": snapshot,
                                "rows": [dict(zip(names, row, strict=True)) for row in result.fetchall()]})
            return answers

        self.job.contract_of = lambda _path: (contract(rules), contract(rules)["schema"][0], TABLE)
        self.job.check_table_health(["x"], self.job.new_totals(), read=read,
                                    latest=lambda wanted: {key: value for key, value in (previous or {}).items()
                                                           if key in wanted},
                                    publish=lambda *report: reports.append(report),
                                    inputs=(lambda _table: inputs) if inputs is not None else None)
        return {check: (passed, severity, metadata) for _table, check, passed, severity, metadata in reports}, queries

    def test_a_load_that_loses_a_sido_is_refused_and_one_renumbered_is_not(self):
        before = [(f"99999{i:014d}", None, None, None, "current", "99") for i in range(1000)]
        before += [(f"99999{i + 1000:014d}", None, None, None, "current", "98") for i in range(1000)]
        first, _ = self.run_checks(before, [ROWS])
        passed, _, metadata = first["contract_rows_by_sido"]
        self.assertTrue(passed, "the first evaluation has nothing to compare")
        self.assertEqual(json.loads(metadata["rows_by_group"]), {"98": 1000, "99": 1000})
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**metadata, "snapshot_id": "6"})}

        lost = before[:1000] + before[1000:1400]
        found, _ = self.run_checks(lost, [ROWS], previous)
        passed, severity, metadata = found["contract_rows_by_sido"]
        self.assertFalse(passed)
        self.assertEqual(severity, "ERROR", "a lost region blocks what reads the table")
        self.assertEqual(json.loads(metadata["shrunk_groups"]), {"98": [1000, 400]})

        moved = before[:1000] + [(*row[:5], "97") for row in before[1000:]]
        found, _ = self.run_checks(moved, [ROWS], previous, changes=[("9800000000", "9700000000")])
        self.assertTrue(found["contract_rows_by_sido"][0], "the change table moved 98 to 97")
        found, _ = self.run_checks(moved, [ROWS], previous)
        self.assertFalse(found["contract_rows_by_sido"][0], "no pair: a 시도 gone is a 시도 lost")

    def test_a_load_that_did_not_follow_its_input_is_refused(self):
        # The input (as Dagster holds it: its rows check's rows_by_group) doubles 98's rows; a load that follows it
        # keeps its ratio, one that kept its old 98 rows halves it and fails, with the rows it was expected to have.
        def table(n98):
            return ([(f"99999{i:014d}", None, None, None, "current", "98") for i in range(n98)]
                    + [(f"98999{i:014d}", None, None, None, "current", "97") for i in range(500)])

        first, _ = self.run_checks(table(1000), [ROWS], inputs={"silver.input": {"98": 2000, "97": 1000}})
        passed, _severity, metadata = first["contract_rows_by_sido"]
        self.assertTrue(passed)
        self.assertEqual(json.loads(metadata["input_rows_by_group"]),
                         {"silver.input": {"97": [500, 1000], "98": [1000, 2000]}})
        previous = {(TABLE, "contract_rows_by_sido"): (True, metadata)}
        grown = {"silver.input": {"98": 4000, "97": 1000}}
        followed, _ = self.run_checks(table(2000), [ROWS], previous=previous, snapshot=8, inputs=grown)
        self.assertTrue(followed["contract_rows_by_sido"][0])
        lagged, _ = self.run_checks(table(1000), [ROWS], previous=previous, snapshot=8, inputs=grown)
        passed, severity, metadata = lagged["contract_rows_by_sido"]
        self.assertFalse(passed)
        self.assertEqual(severity, "ERROR")
        self.assertEqual(json.loads(metadata["input_shrunk_groups"])["silver.input"]["98"]["expected"], 2000)

    def test_an_input_of_one_total_is_compared_whole(self):
        # An input with no rows check yet gives its current_records only: the table is compared whole.
        job = self.job
        counted = job.table_health.input_of(None, 3000)
        self.assertEqual(counted, {"all": 3000})
        self.assertEqual(job.table_health.ratios({"98": 1000, "97": 500}, {"silver.input": counted}),
                         {"silver.input": {"all": [1500, 3000]}})
        self.assertEqual(job.table_health.input_of(None, None), {})

    def test_a_few_removals_pass(self):
        before = [(f"99999{i:014d}", None, None, None, "current") for i in range(10_000)]
        first, _ = self.run_checks(before, [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
        removed = before[:9_950] + [(pnu, None, None, None, "removed") for pnu, *_ in before[9_950:]]
        found, _ = self.run_checks(removed, [ROWS], previous)
        self.assertTrue(found["contract_rows_by_sido"][0])

    def test_an_unchanged_snapshot_is_not_counted_again(self):
        previous = {(TABLE, "contract_key_unique"): (False, {"snapshot_id": "7", "duplicated_keys": 3, "rules":
                    self.job.hashlib.sha256(json.dumps({"properties": ["pnu"]}, sort_keys=True).encode()).hexdigest()[:16]})}
        found, queries = self.run_checks([], [KEYED], previous)
        self.assertEqual(found["contract_key_unique"][0], False)
        self.assertEqual([sql for _, sql in queries if not sql.startswith("DESCRIBE")], [])

    def test_shared_keys_are_counted_and_named(self):
        rows = [("9999900000000000001", None, None, None, "current")] * 2 + [("9999900000000000002", None, None, None, "current")]
        found, _ = self.run_checks(rows, [KEYED])
        passed, severity, metadata = found["contract_key_unique"]
        self.assertFalse(passed)
        self.assertEqual(severity, "WARN")
        self.assertEqual((metadata["duplicated_keys"], metadata["duplicated_rows"]), (1, 2))
        self.assertIn("9999900000000000001", metadata["sample"])

    def test_a_load_that_adds_a_shared_key_is_refused_and_one_already_there_only_shows(self):
        # Coordinator 2026-12-16: ERROR where the previous verdict was clean; the keys a table already shared stay WARN.
        clean = [(f"99999{i:014d}", None, None, None, "current") for i in range(3)]
        first, _ = self.run_checks(clean, [KEYED])
        self.assertTrue(first["contract_key_unique"][0])
        previous = {(TABLE, "contract_key_unique"): (True, first["contract_key_unique"][2])}
        doubled = clean + [clean[0]]
        found, _ = self.run_checks(doubled, [KEYED], previous=previous, snapshot=8)
        self.assertEqual(found["contract_key_unique"][:2], (False, "ERROR"))
        again = {(TABLE, "contract_key_unique"): (False, found["contract_key_unique"][2])}
        found, _ = self.run_checks(doubled, [KEYED], previous=again, snapshot=9)
        self.assertEqual(found["contract_key_unique"][:2], (False, "WARN"))
        restated, _ = self.run_checks(doubled, [KEYED], previous={
            (TABLE, "contract_key_unique"): (False, {**found["contract_key_unique"][2]})}, snapshot=9)
        self.assertEqual(restated["contract_key_unique"][:2], (False, "WARN"))

    def test_more_inferred_places_of_a_source_fail(self):
        official = [(f"99999{i:014d}", f"p{i}", "official", "land", "current") for i in range(1000)]
        first, _ = self.run_checks(official, [PLACED])
        self.assertTrue(first["contract_resolution"][0])
        previous = {(TABLE, "contract_resolution"): (True, {**first["contract_resolution"][2], "snapshot_id": "6"})}
        inferred = official[:900] + [(pnu, place, "inferred", source, state) for pnu, place, _, source, state in official[900:]]
        found, _ = self.run_checks(inferred, [PLACED], previous)
        passed, severity, metadata = found["contract_resolution"]
        self.assertFalse(passed)
        self.assertEqual(severity, "WARN", "a source's placed rows always serve")
        self.assertIn("land", json.loads(metadata["failed_groups"]))


if __name__ == "__main__":
    unittest.main()
