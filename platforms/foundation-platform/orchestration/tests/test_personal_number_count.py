"""The one question of the numbers in free texts (orchestration/foundation_dagster/personal_number_count.py; deleted with
it). Its names and numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, personal_number_count

TABLE = "silver.land_use_plan"


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheNumbersInFreeTextsAreCounted(unittest.TestCase):
    def asked(self, texts):
        """{the number: (rows, texts)} and the lines the log holds, of a table with `texts`."""
        engine, lines = duckdb.connect(), []
        engine.execute("CREATE TABLE held (remark VARCHAR)")
        engine.executemany("INSERT INTO held VALUES (?)", [[text] for text in texts])

        def read(queries):
            [(of, sql, _)] = queries
            found = engine.execute(sql.replace("{source}", "held"))
            names = [column[0] for column in found.description]
            return [{"table": of, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

        contract_check.ONCE[TABLE](read, log=lines.append)
        rows = [json.loads(line.removeprefix("personal_number_count: ")) for line in lines]
        return {row.get("number"): (row["rows"], row.get("texts")) for row in rows if row.get("looks") is None}, lines

    def test_a_number_is_counted_and_never_written(self):
        counts, lines = self.asked(["홍길순 990101-1234567", "홍길순 990101-1234567", "합성인 990101-*******",
                                    "1959. 1. 1.생", "문의 010-0000-9999", "홍길순", None, " "])
        self.assertEqual(counts, {"resident": (3, 2), "birth": (1, 1), "telephone": (1, 1), "none": (1, 1)})
        text = "\n".join(lines)
        self.assertIn("홍○순 000000-0000000", text)
        for said in ("홍길순", "990101", "9999"):
            self.assertNotIn(said, text)

    def test_a_notice_a_day_and_an_office_are_no_persons(self):
        counts, _ = self.asked(["고시 제2099-99호(2099. 1. 1.)", "02-0000-0000", "999999-99", "생산관리지역"])
        self.assertEqual(counts, {"none": (4, 4)})

    def test_a_column_with_no_text_says_so(self):
        counts, _ = self.asked([None, ""])
        self.assertEqual(counts, {None: (0, None)})

    def test_a_lane_writes_each_table(self):
        self.assertLessEqual(set(personal_number_count.TEXTS), set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
