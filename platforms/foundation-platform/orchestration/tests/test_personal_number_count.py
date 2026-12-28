"""The one question of the persons' numbers in the auction documents (orchestration/foundation_dagster/
personal_number_count.py; deleted with it). Its numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import collect_lane, contract_check, personal_number_count

HELD = [("1", 1, None, "홍길동 999999-9******"), ("1", 2, None, "점유자 없음"),
        ("2", 1, None, "홍길동(990909), 010-9999-9999"), ("3", 1, "removed", "홍길동 999999-9******"),
        ("4", 1, None, "1999. 9. 9.생"), ("5", 1, None, "홍길동 999999-9******"),
        ("6", 1, None, "전입일 1999. 9. 9., 02-9999-9999")]


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class ThePersonsNumbersAreCounted(unittest.TestCase):
    def test_the_current_documents_that_hold_a_form_are_counted_and_none_once_hidden(self):
        engine = duckdb.connect()
        engine.execute((collect_lane.PLATFORM_ROOT / personal_number_count.FUNCTION).read_text(encoding="utf-8"))
        engine.execute("CREATE TABLE held (pnu VARCHAR, version_seq BIGINT, row_state VARCHAR, said VARCHAR)")
        engine.executemany("INSERT INTO held VALUES (?, ?, ?, ?)", HELD)

        def asked(text):
            """What the log holds of the tables, whose documents are `text` of the rows."""
            lines = []

            def read(queries):
                [(table, sql, _)] = queries
                source = f"(SELECT *, {text} AS {personal_number_count.DOCUMENTS[table]} FROM held)"
                found = engine.execute(sql.replace("{source}", source))
                names = [column[0] for column in found.description]
                return [{"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

            contract_check.ONCE[personal_number_count.ASKED_WITH](read, log=lines.append)
            for said in ("홍길동", "9999", "1999"):
                self.assertNotIn(said, "\n".join(lines))
            return [json.loads(line.removeprefix("personal_number_count: ")) for line in lines]

        for held, text in ({"held": 3, "form_1": 1, "form_2": 1, "form_3": 1, "form_4": 1}, "said"), (
                {"held": 0, "form_1": 0, "form_2": 0, "form_3": 0, "form_4": 0}, "personal_numbers_hidden(said)"):
            self.assertEqual(asked(text), [{"table": table, "documents": 5, **held}
                                           for table in personal_number_count.DOCUMENTS])

    def test_a_lane_writes_each_table(self):
        self.assertLessEqual({personal_number_count.ASKED_WITH, *personal_number_count.DOCUMENTS},
                             set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
