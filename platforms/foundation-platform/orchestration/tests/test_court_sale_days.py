"""A sale day no run asked for in time is told (foundation_dagster/court_sale_days.py). Its SQL runs here on DuckDB over
made-up rows, as `lakehouse-query` would run it."""

import datetime
import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_judge, court_sale_days

TODAY = datetime.date(2099, 1, 31)


def judged(schedule, notices, **answer):
    """What the check publishes of `schedule` (day, court, case, list, kind) and `notices` (day, court)."""
    con = duckdb.connect()
    con.execute("CREATE TABLE schedule (schedule_date DATE, court_office_code TEXT, case_no TEXT, list TEXT, "
                "schedule_kind_code TEXT, property_seq INTEGER DEFAULT 1)")
    con.execute("CREATE TABLE notices (sale_date DATE, court_office_code TEXT)")
    for table, rows in (("schedule", schedule), ("notices", notices)):
        for row in rows:
            con.execute(f"INSERT INTO {table} BY POSITION VALUES ({', '.join('?' * len(row))}"
                        f"{', 1' if table == 'schedule' else ''})", ["2099-01-" + row[0], *row[1:]])

    def read(queries):
        tables = {court_sale_days.SCHEDULE: "schedule", court_sale_days.NOTICE: "notices"}
        answers = []
        for table, sql, _ in queries:
            asked = con.execute(sql.format(source=tables[table]))
            names = [column[0] for column in asked.description]
            answers.append({"rows": [dict(zip(names, row, strict=True)) for row in asked.fetchall()], **answer})
        return answers

    found = []
    court_sale_days.check(read, lambda *verdict: found.append(verdict), TODAY)
    return found


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class SaleDays(unittest.TestCase):
    def test_what_was_told_of_each_day_is_counted_and_a_day_with_both_passes(self):
        ((table, check, passed, severity, metadata),) = judged(
            # B's sale of the 5th was called off: its day stays, without a result. C's court published no such day.
            [("05", "1", "A", "coming", "01"), ("05", "1", "A", "held", "01"), ("05", "1", "B", "coming", "01"),
             ("05", "2", "C", "held", "01"),
             # The day of the decision is no sale day, and the results of these days may still come.
             ("12", "1", "A", "held", "02"), ("29", "1", "D", "coming", "01")],
            [("05", "1"), ("29", "1")])
        self.assertEqual((table, check, passed, severity),
                         ("silver.court_auction_case_schedule", "sale_days_whole", True, "WARN"))
        self.assertEqual(json.loads(metadata["days"]), {"2099-01-05": {"told": 3, "held": 2, "unpublished": 1}})
        self.assertNotIn("names", metadata)

    def test_a_day_without_a_result_or_without_a_notice_in_the_whole_country_is_named(self):
        ((*_, passed, _, metadata),) = judged(
            [("05", "1", "A", "held", "01"), ("06", "1", "B", "coming", "01"), ("07", "1", "C", "held", "01")],
            [("05", "1"), ("06", "1"), ("08", "2")])
        self.assertFalse(passed)
        self.assertEqual(metadata["names"], "2099-01-06, 2099-01-07, 2099-01-08")

    def test_a_table_not_there_yet_is_not_judged_and_a_refused_query_is_not_a_verdict(self):
        self.assertEqual(judged([], [], absent=True), [])
        with self.assertRaises(contract_judge.NotCounted):
            judged([], [], error="no such column")


if __name__ == "__main__":
    unittest.main()
