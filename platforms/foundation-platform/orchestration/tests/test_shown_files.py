"""The one question of the files the checked papers show (orchestration/foundation_dagster/shown_files.py; deleted with
it). Its hashes are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, shown_files


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class EveryShownPaperIsNamedWithItsFile(unittest.TestCase):
    def test_each_paper_of_the_newest_rules_is_named_once_and_its_outcomes_are_counted(self):
        engine, lines = duckdb.connect(), []
        engine.execute("CREATE TABLE held (sha256 VARCHAR, media_format VARCHAR, outcome VARCHAR, checker_version VARCHAR,"
                       " checked_at_utc TIMESTAMPTZ, shown_sha256 VARCHAR)")
        cut = [(f"p{number:02}", "pdf", "shown", "v5", "2099-01-02", f"c{number:02}") for number in range(30)]
        engine.executemany("INSERT INTO held VALUES (?, ?, ?, ?, ?, ?)", [
            *cut, ("whole", "jpg", "shown", "v5", "2099-01-02", "whole"), ("kept", "pdf", "withheld", "v5", "2099-01-02", None),
            ("p00", "pdf", "shown", "v4", "2099-01-01", "older")])

        def read(queries):
            [(of, sql, _)] = queries
            found = engine.execute(sql.replace("{source}", "held"))
            names = [column[0] for column in found.description]
            return [{"table": of, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

        contract_check.ONCE[shown_files.ASKED_WITH](read, log=lines.append)
        rows = [json.loads(line.removeprefix("shown_files: ")) for line in lines]
        self.assertEqual({row["outcome"]: (row["papers"], row["files"]) for row in rows if row["line"] is None},
                         {"shown": (31, 31), "withheld": (1, 0)})
        named = [name for row in rows if row["line"] is not None for name in row["names"].split(", ")]
        self.assertEqual(named, [*(f"{paper} {file} pdf" for paper, _, _, _, _, file in cut), "whole whole jpg"])
        self.assertEqual([row["papers"] for row in rows if row["line"] is not None], [25, 6])

    def test_a_lane_writes_the_tables(self):
        self.assertLessEqual({shown_files.TABLE, shown_files.ASKED_WITH}, set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
