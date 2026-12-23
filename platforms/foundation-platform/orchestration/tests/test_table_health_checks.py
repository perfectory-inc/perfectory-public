"""Every Lakekeeper table carries three checks after each load (scripts/ops/data-quality-check.py check_table_health,
orchestration/foundation_dagster/table_health.py): one current row per key, no 시도 losing its
rows, and the resolver's placed and inferred rows not worsening. The SQL runs here on DuckDB over synthetic rows (PNUs in the
repository-reserved 99999 range, 시도 codes 98 and 97 in their own column): the lakehouse is a fake of `lakehouse-query`, Dagster's previous evaluation a fake of its event log.
"""

from __future__ import annotations

import json
import pathlib
import re
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "scripts/ops"))

from test_internal_http import load_quality_job  # noqa: E402

from foundation_dagster import table_health  # noqa: E402

try:
    import duckdb
except ImportError:  # pragma: no cover - the CI image has it
    duckdb = None

TABLE = "silver.example"
CHANGES = "silver.legal_dong_code_change"


FLAT = "SELECT {columns} FROM {source} WHERE {filter} AND row_state <> 'removed'"
# A table that keeps every version of a key: its current rows are the newest per key, as the contract's rule ranks them.
RANKED = ("SELECT {columns} FROM (SELECT *, rank() OVER (PARTITION BY pnu ORDER BY place_id DESC NULLS LAST) AS r "
          "FROM {source} WHERE {filter}) WHERE r = 1 AND row_state <> 'removed'")


def contract(rules, template=FLAT):
    return {"id": TABLE, "customProperties": [{"property": "currentRowsSql", "value": template}],
        "schema": [{"physicalName": TABLE, "properties": [{"name": "pnu"}], "quality": rules}]}


KEYED = {"type": "library", "metric": "duplicateValues", "arguments": {"properties": ["pnu"]}, "mustBe": 0}
ROWS = {"type": "custom", "engine": "foundation", "implementation": {"check": "rows_by_sido", "property": "sido_code"}}
PLACED = {"type": "custom", "engine": "foundation",
          "implementation": {"check": "resolution", "identity": "place_id", "estimated": "method_kind", "group": "source"}}


@unittest.skipIf(duckdb is None, "DuckDB runs the checks' SQL")
class TheTableChecks(unittest.TestCase):
    def setUp(self):
        self.job = load_quality_job()

    def run_checks(self, rows, rules, previous=None, snapshot=7, changes=(), template=FLAT, account=None, held=None):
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
                if held is not None and "{current}" in sql:
                    # The publisher's answer when the table's current table is not built (lakehouse_query.rs).
                    answers.append({"table": table, "snapshot_id": snapshot, "rows": [], "held": held})
                    continue
                # The publisher's {current}: the rule over the current table, which holds the table's current rows,
                # as the rule over the table here.
                current = "(" + template.replace("{columns}", "*").replace("{filter}", "TRUE") + ")"
                result = con.execute(sql.replace("{current}", current).replace("{source}", "c" if table == CHANGES else "t"))
                names = [item[0] for item in result.description]
                answers.append({"table": table, "snapshot_id": snapshot,
                                "rows": [dict(zip(names, row, strict=True)) for row in result.fetchall()]})
            return answers

        self.job.contract_of = lambda _path: (contract(rules, template), contract(rules, template)["schema"][0], TABLE)
        self.job.check_table_health(["x"], self.job.new_totals(), read=read,
                                    latest=lambda wanted: {key: value for key, value in (previous or {}).items()
                                                           if key in wanted},
                                    publish=lambda *report: reports.append(report),
                                    accounts=(lambda _table: account) if account is not None else None)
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

    def test_every_sido_is_held_exactly_to_what_the_load_said_became_of_its_rows(self):
        before = [(f"99999{i:014d}", None, None, None, "current", "99") for i in range(100)]
        before += [(f"99999{i + 100:014d}", None, None, None, "current", "98") for i in range(50)]
        first, _ = self.run_checks(before, [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
        # The load read 30 rows of 98, dropped 4 it could not place and 1 duplicate, and rebuilt 10 current rows.
        after = before[:100] + before[100:140] + [(f"99999{i + 200:014d}", None, None, None, "current", "98")
                                                  for i in range(25)]
        account = {"unit": "rows", "property": "sido_code", "whole": False, "from_empty": False, "groups": {
            "98": {"read": 30, "dropped": {"unresolved_pnu": 4, "duplicate_key": 1}, "replaced": 10}}}
        found, _ = self.run_checks(after, [ROWS], previous, account=account)
        passed, _, metadata = found["contract_rows_by_sido"]
        self.assertTrue(passed, metadata)
        self.assertEqual(json.loads(metadata["dropped_by_reason"]), {"duplicate_key": 1, "unresolved_pnu": 4},
                         "each reason's rows are on the check's metadata")

        one_short = {**account, "groups": {"98": {**account["groups"]["98"], "read": 31}}}
        found, _ = self.run_checks(after, [ROWS], previous, account=one_short)
        passed, severity, metadata = found["contract_rows_by_sido"]
        self.assertFalse(passed, "one row nobody explains fails: no threshold")
        self.assertEqual(severity, "ERROR")
        self.assertEqual(json.loads(metadata["unexplained_groups"]), {"98": [66, 65]})

        found, _ = self.run_checks(after, [ROWS], previous, account={})
        self.assertFalse(found["contract_rows_by_sido"][0], "a table the run did not commit may not change")
        found, _ = self.run_checks(before, [ROWS], previous, account={})
        self.assertTrue(found["contract_rows_by_sido"][0])

        found, _ = self.run_checks(after, [ROWS], None, account=account)
        passed, _, metadata = found["contract_rows_by_sido"]
        self.assertTrue(passed, "a first evaluation has no rows before the load: it is the baseline")
        self.assertIn("first evaluation", metadata["account_not_held"])

        other = {**account, "property": "pnu"}
        found, _ = self.run_checks(after, [ROWS], previous, account=other)
        self.assertIn("the table's 시도 is 'sido_code'", found["contract_rows_by_sido"][2]["unexplained"])

    def test_a_load_of_the_whole_table_or_onto_an_empty_one_answers_for_every_sido(self):
        before = [(f"99999{i:014d}", None, None, None, "current", "99") for i in range(20)]
        before += [(f"99999{i + 100:014d}", None, None, None, "current", "98") for i in range(20)]
        first, _ = self.run_checks(before, [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
        whole = {"unit": "keys", "property": "sido_code", "whole": True, "from_empty": False, "groups": {
            "99": {"read": 22, "dropped": {"outside_edition": 2}, "replaced": 0}}}
        found, _ = self.run_checks(before[:20], [ROWS], previous, account=whole)
        self.assertEqual(found["contract_rows_by_sido"][2]["unexplained_groups"], "{}",
                         "a load of the whole table explains a 시도 it did not read gone")
        found, _ = self.run_checks(before, [ROWS], previous, account=whole)
        self.assertEqual(json.loads(found["contract_rows_by_sido"][2]["unexplained_groups"]), {"98": [0, 20]})

        rebuilt = {"unit": "rows", "property": "sido_code", "whole": False, "from_empty": True, "groups": {
            "99": {"read": 20, "dropped": {}, "replaced": 0}, "98": {"read": 20, "dropped": {}, "replaced": 0}}}
        found, _ = self.run_checks(before, [ROWS], previous, account=rebuilt)
        self.assertTrue(found["contract_rows_by_sido"][0], "a rebuild made again empty starts from nothing")

    def test_a_rule_that_rejects_a_larger_share_than_before_warns(self):
        def judged(read, dropped, previous):
            account = {"groups": {"99": {"read": read, "dropped": dropped, "replaced": 0}}} if read else {}
            passed, found = table_health.rejected_verdict(account, previous)
            return passed, json.loads(found["shares"]) if "shares" in found else None, found.get("names")

        shares = {"invalid_area_m2": 0.01}
        self.assertEqual(judged(100_000, {"invalid_area_m2": 1_000}, None), (True, shares, None), "the first is the baseline")
        self.assertEqual(judged(100_000, {"invalid_area_m2": 2_000}, shares)[0], True)
        self.assertEqual(judged(100_000, {"invalid_area_m2": 2_001}, shares)[::2], (False, "invalid_area_m2"))
        self.assertEqual(judged(100_000, {"blank_unit": 101}, shares)[::2], (False, "blank_unit"), "a rule new to reject")
        self.assertEqual(judged(500, {"invalid_area_m2": 100}, shares)[0], True, "too few rows to tell")
        self.assertEqual(judged(0, {}, shares), (True, shares, None), "a run that read nothing keeps the last shares")
        self.assertEqual(judged(0, {}, None), (True, None, None))
        self.assertEqual(judged(1_000, {"blank_line": 900}, {}), (True, {}, None), "no rule rejected these")

    def test_the_reasons_that_are_no_rejection_are_the_row_accounts_own(self):
        source = (pathlib.Path(table_health.__file__).resolve().parents[2] / "crates" / "publisher"
                  / "foundation-publisher-core" / "src" / "lakehouse_data_commit" / "row_account.rs").read_text("utf-8")
        own = re.findall(r'pub const [A-Z_]+: Self = Self\(Cow::Borrowed\("(\w+)"\)\);', source)
        self.assertEqual(sorted(own), sorted(table_health.NOT_A_REJECTION))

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

    def test_a_run_that_accounts_for_an_unchanged_snapshot_is_counted_again(self):
        rows = [(f"99999{i:014d}", None, None, None, "current", "99") for i in range(30)]
        first, _ = self.run_checks(rows, [ROWS])
        # The snapshot's last count failed: the load that wrote it said nothing of its rows.
        failed = {(TABLE, "contract_rows_by_sido"): (False, first["contract_rows_by_sido"][2])}
        found, queries = self.run_checks(rows, [ROWS], failed, account={})
        self.assertFalse(found["contract_rows_by_sido"][0], "a run that said nothing new leaves the verdict standing")
        self.assertEqual([sql for _, sql in queries if not sql.startswith("DESCRIBE")], [])
        # A computed current table's batch found its answer held and wrote nothing: the answer is the whole table.
        held = {"unit": "rows", "property": "sido_code", "whole": True, "from_empty": False, "groups": {
            "99": {"read": 30, "dropped": {}, "replaced": 30}}}
        found, _ = self.run_checks(rows, [ROWS], failed, account=held)
        passed, _, metadata = found["contract_rows_by_sido"]
        self.assertTrue(passed, metadata)
        self.assertEqual(metadata["unexplained_groups"], "{}")

    def test_counts_made_under_another_current_row_rule_are_a_new_baseline(self):
        # 2026-12-20: counted 12-16 under a version order that tied a key's re-derived copies, the table "lost" them to
        # its current table, which ranks them apart.
        rows = [(f"99999{i:014d}", None, None, None, "current", "99") for i in range(30)]
        first, _ = self.run_checks(rows + rows[:5], [ROWS], template=RANKED)
        tied = first["contract_rows_by_sido"][2]
        self.assertEqual(json.loads(tied["rows_by_group"]), {"99": 35})
        self.assertEqual(tied["current_rule"], self.job.current_rule(contract([ROWS], RANKED)))
        unexplained = {"unit": "rows", "property": "sido_code", "whole": False, "from_empty": False, "groups": {}}
        apart = RANKED.replace("place_id DESC NULLS LAST", "place_id DESC NULLS LAST, row_state DESC")
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**tied, "snapshot_id": "6"})}
        found, _ = self.run_checks([(*row[:4], "current" if i < 30 else "older", row[5])
                                    for i, row in enumerate(rows + rows[:5])], [ROWS], previous,
                                   template=apart, account=unexplained)
        passed, _, metadata = found["contract_rows_by_sido"]
        self.assertTrue(passed, metadata)
        self.assertIn("first evaluation", metadata["account_not_held"])
        self.assertEqual(json.loads(metadata["rows_by_group"]), {"99": 30})
        found, _ = self.run_checks(rows + rows[:5], [ROWS], previous, template=RANKED, account=unexplained)
        self.assertTrue(found["contract_rows_by_sido"][0], "the same rule holds the load to its account")
        lost, _ = self.run_checks(rows[:20], [ROWS], previous, template=RANKED, account=unexplained)
        self.assertFalse(lost["contract_rows_by_sido"][0], "under the same rule a loss still fails")

    def test_shared_keys_are_counted_and_named(self):
        rows = [("9999900000000000001", None, None, None, "current")] * 2 + [("9999900000000000002", None, None, None, "current")]
        found, _ = self.run_checks(rows, [KEYED])
        passed, severity, metadata = found["contract_key_unique"]
        self.assertFalse(passed)
        self.assertEqual(severity, "ERROR")
        self.assertEqual((metadata["duplicated_keys"], metadata["duplicated_rows"]), (1, 2))
        self.assertIn("9999900000000000001", metadata["sample"])

    def test_every_shared_key_is_refused_new_or_already_there(self):
        # Coordinator msg_a9472d35b2dc: any duplicate is a blocking ERROR, with no WARN tier for keys a table already shared.
        clean = [(f"99999{i:014d}", None, None, None, "current") for i in range(3)]
        first, _ = self.run_checks(clean, [KEYED])
        self.assertTrue(first["contract_key_unique"][0])
        previous = {(TABLE, "contract_key_unique"): (True, first["contract_key_unique"][2])}
        doubled = clean + [clean[0]]
        found, _ = self.run_checks(doubled, [KEYED], previous=previous, snapshot=8)
        self.assertEqual(found["contract_key_unique"][:2], (False, "ERROR"))
        again = {(TABLE, "contract_key_unique"): (False, found["contract_key_unique"][2])}
        found, _ = self.run_checks(doubled, [KEYED], previous=again, snapshot=9)
        self.assertEqual(found["contract_key_unique"][:2], (False, "ERROR"))
        restated, _ = self.run_checks(doubled, [KEYED], previous={
            (TABLE, "contract_key_unique"): (False, {**found["contract_key_unique"][2]})}, snapshot=9)
        self.assertEqual(restated["contract_key_unique"][:2], (False, "ERROR"))

    def test_a_versioned_table_is_counted_over_its_current_rows_in_one_statement(self):
        # A versioned table is read through its current table, never ranked over its history in
        # buckets (#2511, which a 15.2 GiB spill of silver.building_register_unit_area made, 2026-12-16, is gone).
        rows = [(f"99999{i:014d}", "v2", "official", "land", "current") for i in range(200)]
        rows += [(f"99999{i:014d}", "v1", "official", "land", "current") for i in range(200)]
        rows += [("9999900000000000007", "v2", "inferred", "land", "current")]
        found, queries = self.run_checks(rows, [KEYED, ROWS, PLACED], template=RANKED)
        counted = [sql for _, sql in queries if not sql.startswith(("DESCRIBE", "SELECT DISTINCT"))]
        self.assertEqual(len(counted), 3)
        self.assertTrue(all("{current}" in sql and "hash(" not in sql for sql in counted))
        passed, _, metadata = found["contract_key_unique"]
        self.assertFalse(passed, "the newest version of one key is tied")
        self.assertEqual((metadata["duplicated_keys"], metadata["duplicated_rows"]), (1, 2))
        self.assertIn("9999900000000000007", metadata["sample"])
        self.assertEqual(json.loads(found["contract_rows_by_sido"][2]["rows_by_group"]), {"99": 201})

    def test_a_table_whose_current_table_is_not_built_is_held_not_failed(self):
        # Until the owner's approved national run builds it, a check judges nothing and raises no
        # alarm (alerts.NOT_JUDGED), as a load Dagster holds.
        why = "current-table-unbuilt silver.example__current (table silver.example snapshot 7)"
        found, _ = self.run_checks([], [KEYED, ROWS], template=RANKED, held=why)
        for check in ("contract_key_unique", "contract_rows_by_sido"):
            passed, severity, metadata = found[check]
            self.assertEqual((passed, severity), (False, "WARN"))
            self.assertEqual((metadata["not run"], metadata["held"]), (why, why))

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

    def test_the_resolvers_output_shows_each_outcomes_share_and_unplaced_keys(self):
        # gold.place_link's rule: the shares and the sample are shown, the verdict stays the placed and inferred shares'.
        spec = {**PLACED["implementation"], "method": "method", "reason": "unresolved_reason", "key": "row_key"}
        con = duckdb.connect()
        con.execute("CREATE TABLE t (source VARCHAR, row_key VARCHAR, place_id VARCHAR, method_kind VARCHAR, "
                    "method VARCHAR, unresolved_reason VARCHAR)")
        con.executemany("INSERT INTO t VALUES (?, ?, ?, ?, ?, ?)",
                        [("land", f"k{i}", f"p{i}", "official", "source_pnu", None) for i in range(6)]
                        + [("land", "k6", "p6", "official", "code_change_official", None)]
                        + [("land", f"u{i}", None, None, None, "lot_absent") for i in range(7)]
                        + [("deal", "d0", "p9", "inferred", "code_change_by_name", None)])
        result = con.execute(self.job.health_sql(self.job.RESOLUTION, spec, "t"))
        names = [item[0] for item in result.description]
        rows = [dict(zip(names, row, strict=True)) for row in result.fetchall()]
        passed, metadata = self.job.health_verdict(self.job.RESOLUTION, rows, None, {})
        self.assertTrue(passed, "the first evaluation has nothing to compare")
        self.assertEqual(json.loads(metadata["outcome_shares_by_group"]),
                         {"deal": {"method:code_change_by_name": 1.0},
                          "land": {"method:source_pnu": round(6 / 14, 4), "method:code_change_official": round(1 / 14, 4),
                                   "reason:lot_absent": 0.5}})
        self.assertEqual(json.loads(metadata["unplaced_sample_by_group"]), {"land": ["u0", "u1", "u2", "u3", "u4"]})


    def test_a_group_with_no_row_placed_counts_no_inferred_row(self):
        # DuckDB's count_if over a group of NULLs only is NULL: the check read it as a number and stopped.
        con = duckdb.connect()
        con.execute("CREATE TABLE t (source VARCHAR, place_id VARCHAR, method_kind VARCHAR)")
        con.executemany("INSERT INTO t VALUES (?, ?, ?)", [("land", "p0", "official"), ("deal", None, None)])
        result = con.execute(self.job.health_sql(self.job.RESOLUTION, PLACED["implementation"], "t"))
        names = [item[0] for item in result.description]
        rows = [dict(zip(names, row, strict=True)) for row in result.fetchall()]
        passed, metadata = self.job.health_verdict(self.job.RESOLUTION, rows, None, {})
        self.assertTrue(passed)
        self.assertEqual(json.loads(metadata["resolution_by_group"]), {"deal": [1, 0, 0], "land": [1, 1, 0]})

if __name__ == "__main__":
    unittest.main()
