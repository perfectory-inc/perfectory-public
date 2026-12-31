"""The SQL every reader takes a versioned table's current rows through is the contract artifact's.

The current-row rule is defined once (the contract) and its SQL is rendered once
(the Rust contract, into `current_rows_sql` of the artifact). The incident this prevents is
2026-10-16: `silver.industrial_complex` was read with no current-row rule, every complex came back
three times (4,326 rows) and the boundary release stopped. A reader that renders its own rank query
is that defect waiting for its table.

The cases are the ones the Rust rule over scanned rows passes
(`crates/lakehouse/lakehouse-domain/tests/all/lakehouse_contract_artifact.rs`), run here in SQLite: the text is
standard SQL, so the engine it is checked in is neither of the engines that run it in production.
"""
from __future__ import annotations

import json
import sqlite3
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
CASES = TESTS / "fixtures" / "current_rows_cases.json"
CONTRACTS = json.loads((TESTS.parents[2] / "contracts/lakehouse/industrial_complex_lakehouse_contracts.json")
                       .read_text(encoding="utf-8"))["contracts"]


def render(contract: dict, source: str, columns: list[str], row_filter: str = "TRUE") -> str:
    """The artifact's text with its three slots filled, as each reader fills it."""
    return (contract["current_rows_sql"].replace("{columns}", ", ".join(columns)).replace("{source}", source)
            .replace("{filter}", row_filter))


def run(contract: dict, rows: list[dict]) -> list[dict]:
    columns = sorted({name for row in rows for name in row})
    connection = sqlite3.connect(":memory:")
    try:
        connection.execute(f"CREATE TABLE versions ({', '.join(columns)})")
        connection.executemany(f"INSERT INTO versions VALUES ({', '.join('?' for _ in columns)})",
                               [[row.get(name) for name in columns] for row in rows])
        sql = render(contract, "versions", columns)
        return [dict(zip(columns, found, strict=True)) for found in connection.execute(sql).fetchall()]
    finally:
        connection.close()


def ordered(rows: list[dict]) -> list[str]:
    return sorted(json.dumps(row, sort_keys=True) for row in rows)


class CurrentRowsSqlTest(unittest.TestCase):
    def test_the_shared_cases_pick_the_rows_the_rust_rule_picks(self):
        cases = json.loads(CASES.read_text(encoding="utf-8"))["cases"]
        self.assertTrue(cases)
        for case in cases:
            with self.subTest(case["case"]):
                contract = CONTRACTS[case["table"]]
                self.assertEqual(ordered(run(contract, case["rows"])), ordered(case["current"]))

    def test_a_tie_is_kept_by_the_query_so_a_reader_that_needs_one_row_counts(self):
        contract = CONTRACTS["gold.industrial_complex_document_fact"]
        tied = [{"official_complex_code": "99999", "run_id": "run-2"}] * 2
        self.assertEqual(len(run(contract, tied)), 2)


if __name__ == "__main__":
    unittest.main()
