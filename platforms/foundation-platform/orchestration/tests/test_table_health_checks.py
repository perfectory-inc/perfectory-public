"""Every Lakekeeper table carries three checks after each load (foundation_dagster/contract_judge.py check_table_health,
table_health.py): one current row per key, no 시도 losing its
rows, and the resolver's placed and inferred rows not worsening. The SQL runs here on DuckDB over synthetic rows (PNUs in the
repository-reserved 99999 range, 시도 codes 98 and 97 in their own column): the lakehouse is a fake of `lakehouse-query`, Dagster's previous evaluation a fake of its event log.
"""

from __future__ import annotations

import hashlib
import json
import pathlib
import sys
import unittest
from unittest import mock

import duckdb

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from foundation_dagster import contract_judge, contract_rules  # noqa: E402

DATA_CONTRACTS = pathlib.Path(__file__).resolve().parents[2] / "generated" / "data-contracts"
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


class EveryContractsRules(unittest.TestCase):
    def test_every_table_level_rule_runs_on_a_table_of_its_contract_s_columns(self):
        """A rule is first judged in production when its table is first loaded: here every one runs before that, on its
        contract's own columns, and refuses two rows of one key."""
        types = {"string": "VARCHAR", "int": "INTEGER", "long": "BIGINT", "timestamp": "TIMESTAMPTZ",
                 "array<string>": "VARCHAR[]", "binary": "BLOB"}
        con = duckdb.connect()
        for table, ruled in contract_rules.contracts(DATA_CONTRACTS).items():
            columns = ", ".join(f'"{name}" {types.get(kind, kind)}' for name, kind, *_ in contract_rules.columns(ruled))
            con.execute(f"CREATE OR REPLACE TABLE t ({columns})")
            for rows, keys in ((0, 0), (2, 1)):
                con.execute(f"INSERT INTO t BY NAME SELECT NULL AS \"{contract_rules.columns(ruled)[0][0]}\" FROM range({rows})")
                for check, spec in contract_rules.health_rules(ruled["schema"][0]).items():
                    sql = contract_judge.health_sql(check, spec, contract_judge.current_rows_of(ruled))
                    found = con.execute(sql.format(current="t", source="t")).fetchall()
                    with self.subTest(table=table, check=check, rows=rows):
                        if check == contract_rules.KEY_UNIQUE:
                            self.assertEqual(found[0][:2], (keys, rows))
                        else:
                            self.assertEqual(sum(row[1] for row in found), rows)


class TheTableChecks(unittest.TestCase):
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

        ruled = contract(rules, template)
        with mock.patch.object(contract_judge, "contract_of", lambda _path: (ruled, ruled["schema"][0], TABLE)):
            contract_judge.check_table_health(
                ["x"], read, lambda wanted: {key: value for key, value in (previous or {}).items() if key in wanted},
                lambda *report: reports.append(report), (lambda _table: account) if account is not None else None)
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

    def test_a_renumbered_sido_counts_under_its_new_code_while_some_rows_still_carry_the_old(self):
        def table(**groups):
            return [(f"99999{i:014d}", None, None, None, "current", group[1:])
                    for i, group in enumerate(code for code, n in groups.items() for _ in range(n))]

        first, _ = self.run_checks(table(_98=1000, _96=1000, _97=200), [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
        whole = [("9800000000", "9700000000"), ("9600000000", "9700000000"), ("9811000000", "9500000000")]
        account = {"unit": "rows", "property": "sido_code", "whole": False, "from_empty": False, "groups": {
            "98": {"read": 0, "dropped": {}, "replaced": 700}, "96": {"read": 0, "dropped": {}, "replaced": 1000},
            "97": {"read": 1700, "dropped": {}, "replaced": 0}}}
        for told in (None, account):
            found, _ = self.run_checks(table(_98=300, _97=1900), [ROWS], previous, changes=whole, account=told)
            passed, _, metadata = found["contract_rows_by_sido"]
            self.assertTrue(passed, metadata)
        self.assertEqual(json.loads(metadata["rows_by_group"]), {"97": 1900, "98": 300}, "stored as counted")

        found, _ = self.run_checks(table(_98=300, _97=1400), [ROWS], previous, changes=whole)
        self.assertEqual(json.loads(found["contract_rows_by_sido"][2]["shrunk_groups"]), {"97": [2200, 1700]},
                         "rows lost on the way are lost")
        found, _ = self.run_checks(table(_98=300, _96=1000, _97=900), [ROWS], previous,
                                   changes=[("9811000000", "9700000000")])
        self.assertEqual(json.loads(found["contract_rows_by_sido"][2]["shrunk_groups"]), {"98": [1000, 300]},
                         "a 시도 only a part of which moved is held to its own rows")

    def test_rows_whose_place_was_found_are_not_lost(self):
        def rows_of(groups):
            return [(f"99999{i:014d}", None, None, None, "current", group)
                    for i, group in enumerate(code for code, n in groups.items() for _ in range(n))]

        def judged(before, after):
            first, _ = self.run_checks(rows_of(before), [ROWS])
            previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
            passed, _, metadata = self.run_checks(rows_of(after), [ROWS], previous)[0]["contract_rows_by_sido"]
            return passed, json.loads(metadata["shrunk_groups"])

        before = {None: 400, "99": 400, "98": 400}
        self.assertEqual(judged(before, {None: 160, "99": 640, "98": 400}), (True, {}))
        self.assertEqual(judged(before, {None: 160, "99": 400, "98": 400}), (False, {"none": [400, 160]}),
                         "gone from the table, not placed")
        self.assertEqual(judged(before, {"99": 400, "98": 400}), (False, {"none": [400, 0]}))
        self.assertEqual(judged(before, {None: 640, "99": 160, "98": 400}), (False, {"99": [400, 160]}),
                         "a 시도's rows that lost their place are lost to it")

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

        # The last evaluation counted 6: held to it when the load started from its rows (8 is 6
        # compacted), a new baseline when a load nobody judged stands between them.
        for started, judged in ((["6"], True), (["8", "6"], True), (["8"], False)):
            found, _ = self.run_checks(after, [ROWS], previous, account={**one_short, "from_snapshots": started})
            passed, _, metadata = found["contract_rows_by_sido"]
            self.assertEqual((passed, "account_not_held" in metadata), (not judged, not judged), started)
        more = {(TABLE, "contract_rows_by_sido"): (True, {**previous[(TABLE, "contract_rows_by_sido")][1],
                                                          "rows_by_group": json.dumps({"98": 500, "99": 100})})}
        found, _ = self.run_checks(after, [ROWS], more, account={**account, "from_snapshots": ["8"]})
        self.assertFalse(found["contract_rows_by_sido"][0], "rows lost since the last evaluation are still refused")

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

    def test_the_first_sidos_of_a_rebuild_are_no_loss_where_its_publisher_holds_it_to_the_served_rows(self):
        served = [(f"99999{i:014d}", None, None, None, "current", "99" if i < 1000 else "98") for i in range(2000)]
        first, _ = self.run_checks(served, [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}

        def built(rows, previous, started):
            found, _ = self.run_checks(rows, [ROWS], previous, account={
                "unit": "keys", "property": "sido_code", "whole": False, "from_empty": False, "from_snapshots": [started],
                "groups": {"99": {"read": len(rows), "dropped": {}, "replaced": 0 if started == "5" else 1000}}})
            return found["contract_rows_by_sido"]

        self.assertFalse(built(served[:1000], previous, "5")[0], "nothing else holds this table to its rows")
        with mock.patch.object(contract_judge.acceptance_gates, "tables", {"gold_row_loss": (TABLE,)}.get):
            passed, _, metadata = built(served[:1000], previous, "5")
            self.assertTrue(passed, "its branch began from no row the last evaluation counted")
            counted = {(TABLE, "contract_rows_by_sido"): (True, {**metadata, "snapshot_id": "7"})}
            self.assertFalse(built(served[:400], counted, "7")[0], "the next run is held to what this one left")

    def test_a_few_removals_pass(self):
        before = [(f"99999{i:014d}", None, None, None, "current") for i in range(10_000)]
        first, _ = self.run_checks(before, [ROWS])
        previous = {(TABLE, "contract_rows_by_sido"): (True, {**first["contract_rows_by_sido"][2], "snapshot_id": "6"})}
        removed = before[:9_950] + [(pnu, None, None, None, "removed") for pnu, *_ in before[9_950:]]
        found, _ = self.run_checks(removed, [ROWS], previous)
        self.assertTrue(found["contract_rows_by_sido"][0])

    def test_an_unchanged_snapshot_is_not_counted_again(self):
        previous = {(TABLE, "contract_key_unique"): (False, {"snapshot_id": "7", "duplicated_keys": 3, "rules":
                    hashlib.sha256(json.dumps({"properties": ["pnu"]}, sort_keys=True).encode()).hexdigest()[:16]})}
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
        self.assertEqual(tied["current_rule"], contract_judge.current_rule(contract([ROWS], RANKED)))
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
        counted = [sql for table, sql in queries if table != CHANGES and not sql.startswith("DESCRIBE")]
        self.assertEqual(len(counted), 3)
        self.assertTrue(all("{current}" in sql and "% " not in sql for sql in counted))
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

    def test_a_group_with_no_row_placed_counts_no_inferred_row(self):
        # DuckDB's count_if over a group of NULLs only is NULL: the check read it as a number and stopped.
        con = duckdb.connect()
        con.execute("CREATE TABLE t (source VARCHAR, place_id VARCHAR, method_kind VARCHAR)")
        con.executemany("INSERT INTO t VALUES (?, ?, ?)", [("land", "p0", "official"), ("deal", None, None)])
        result = con.execute(contract_judge.health_sql(contract_judge.RESOLUTION, PLACED["implementation"], "t"))
        names = [item[0] for item in result.description]
        rows = [dict(zip(names, row, strict=True)) for row in result.fetchall()]
        passed, metadata = contract_judge.health_verdict(contract_judge.RESOLUTION, rows, None, {})
        self.assertTrue(passed)
        self.assertEqual(json.loads(metadata["resolution_by_group"]), {"deal": [1, 0, 0], "land": [1, 1, 0]})

if __name__ == "__main__":
    unittest.main()
