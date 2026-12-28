"""The one question of the names in free texts (orchestration/foundation_dagster/name_count.py; deleted with it). Its
names are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, name_count


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheNamesInFreeTextsAreCounted(unittest.TestCase):
    def asked(self, table, texts):
        """{whether the rule takes it: (rows, texts)} and the lines the log holds, of a table with `texts`."""
        engine, lines = duckdb.connect(), []
        columns = list(name_count.TEXTS[table])
        engine.execute(f"CREATE TABLE held ({', '.join(f'{column} VARCHAR' for column in columns)})")
        engine.executemany(f"INSERT INTO held ({columns[-1]}) VALUES (?)", [[text] for text in texts])

        def read(queries):
            [(of, sql, _)] = queries
            self.assertEqual(of, table)
            found = engine.execute(sql.replace("{source}", "held"))
            names = [column[0] for column in found.description]
            return [{"table": of, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

        contract_check.ONCE[table](read, log=lines.append)
        rows = [json.loads(line.removeprefix("name_count: ")) for line in lines]
        return {row["taken"]: (row["rows"], row["texts"]) for row in rows if row.get("looks", "") is None}, lines

    def test_a_name_is_counted_and_never_written(self):
        counts, lines = self.asked("silver.real_transaction",
                                   ["홍길순씨 주택", "홍길순씨 주택", "김철수 주택 101", "행복빌라", None, " "])
        self.assertEqual(counts, {True: (3, 2), False: (1, 1)})
        text = "\n".join(lines)
        self.assertIn("홍○순씨 주○", text)
        self.assertIn("김○수 주○ 000", text)
        for said in ("홍길순", "김철수", "101"):
            self.assertNotIn(said, text)

    def test_an_architect_s_office_is_read_without_its_own_word(self):
        counts, _ = self.asked("silver.building_maintenance_regular_inspection_history",
                               ["한빛건축사사무소", "홍길순건축사사무소", "주식회사 한빛건축사사무소"])
        self.assertEqual(counts, {True: (1, 1), False: (2, 2)})

    def test_a_column_with_no_text_says_so(self):
        _, lines = self.asked("silver.land_use_plan", [None, ""])
        self.assertEqual(lines, ['name_count: {"table": "silver.land_use_plan", "column": "remark", "rows": 0}'])

    def test_each_column_of_a_table_is_asked(self):
        counts, lines = self.asked("silver.land_right_registration", ["홍길순", "101호"])
        self.assertEqual(counts, {True: (1, 1), False: (1, 1)})
        self.assertEqual([json.loads(line.removeprefix("name_count: "))["column"] for line in lines[:2]],
                         ["floor_name", "ho_name"])
        self.assertEqual({json.loads(line.removeprefix("name_count: "))["column"] for line in lines[2:]}, {"room_name"})

    def test_a_lane_writes_each_table(self):
        self.assertLessEqual(set(name_count.TEXTS), set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
