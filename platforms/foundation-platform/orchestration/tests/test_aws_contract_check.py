"""Named tables are judged by their data contracts as they stand, or asked a question, by hand
(orchestration/foundation_dagster/contract_check.py, infra/aws/contract-check.tf).

What failing this prevents: a check that could write what it judges, a launch of tables nothing judges, and a log that
holds a row's own values. Rows are synthetic."""

import json
import pathlib
import unittest
from unittest import mock

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

import aws_stack
from foundation_dagster import collect_lane, contract_check, contract_rules

CONTRACT = collect_lane.contract()
TABLES = ["gold.parcel_marker", "gold.search_name"]


class TheRunReadsAsTheReaderAndWritesNothing(unittest.TestCase):
    def test_its_role_reads_the_readers_client_alone(self):
        role = json.loads(contract_check.run_tags(CONTRACT)["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.endswith(f"{CONTRACT['ecs']['run_role_path']}{CONTRACT['tags']['project']}-contract-check"), role)
        policy = aws_stack.statements("data.aws_iam_policy_document.contract_check")
        self.assertEqual({sid: each["actions"] for sid, each in policy.items()},
                         {"ReadTheReadersCatalogClient": ["ssm:GetParameters"], "DecryptItsClientSecret": ["kms:Decrypt"],
                          "KeepItsAnswers": ["s3:AbortMultipartUpload", "s3:GetObject", "s3:PutObject"], "ListItsAnswers": ["s3:ListBucket"],
                          "ReadWhatCustomersRead": ["s3:GetObject"]})
        self.assertTrue(CONTRACT["contract_check"]["kept_prefix"].startswith(CONTRACT["collect"]["work_store"]["expiring_prefix"]))
        writes = {lane for lane, grants in collect_lane.lakekeeper_declaration()["lanes"].items() if grants.get("write")}
        self.assertNotIn(CONTRACT["checks"]["catalog_principal"], writes)

    def test_it_reads_tables_of_other_lanes_and_a_lane_only_its_own(self):
        class Asked(Exception):
            pass

        def lists(principal):
            with mock.patch.object(collect_lane, "run_catalog_client", return_value={}), \
                    mock.patch.object(collect_lane.subprocess, "run", side_effect=Asked) as asked:
                with self.assertRaises(Asked):
                    collect_lane.contract_checks("search_name_index_sync", ["gold.search_name"], None, lambda wanted: {},
                                                 principal=principal)
            return asked.call_args.kwargs["env"].get(collect_lane.ALLOWED_TABLES_ENV)

        self.assertIsNone(lists(CONTRACT["checks"]["catalog_principal"]))
        self.assertIn("gold.search_name", lists(None).split(","))

    def test_a_question_goes_to_the_publisher_as_the_reader_with_its_tables_and_the_most_rows(self):
        asked = []

        def publisher(argv, *, input, env, **_):  # noqa: A002 - subprocess.run's name
            asked.append((argv[1], json.loads(input), env))
            pathlib.Path(argv[argv.index("--answers") + 1]).write_text('{"rows": [{"n": 3}]}\n', encoding="utf-8")

        with mock.patch.object(collect_lane, "run_catalog_client", side_effect=lambda _, principal: {"READS_AS": principal}), \
                mock.patch.object(contract_check.subprocess, "run", publisher):
            answers = contract_check.ask(TABLES, ["SELECT 1"], CONTRACT, None, "before", served=["parcel/36"])
        self.assertEqual(answers, [{"rows": [{"n": 3}]}])
        [(command, given, env)] = asked
        self.assertEqual((command, given, env["READS_AS"]),
                         ("lakehouse-ask", {"tables": TABLES, "questions": ["SELECT 1"], "rows": CONTRACT["contract_check"]["answer_rows"],
                                            "folder": CONTRACT["contract_check"]["kept_prefix"], "keep": "before", "served": ["parcel/36"]},
                          CONTRACT["checks"]["catalog_principal"]))

    def test_a_launch_names_tables_a_contract_step_judges(self):
        self.assertEqual(contract_check.run_config("contract_check", {"tables": [*TABLES[::-1], TABLES[0]]}),
                         {"ops": {"contract_check_judge": {"config": {"tables": TABLES}}}})
        self.assertEqual(contract_check.run_config("search_name_index_sync", {}), {})
        # A question reads any table the catalog declares, a current table too.
        asked = {"tables": ["gold.search_name__current"], "questions": ["SELECT count(*) AS n FROM lakehouse.gold.search_name__current"]}
        self.assertEqual(contract_check.run_config("contract_check", asked), {"ops": {"contract_check_judge": {"config": asked}}})
        # Kept, its answer is a file, which the next question may be of alone.
        self.assertEqual(contract_check.run_config("contract_check", {**asked, "keep": "before-1"})["ops"]["contract_check_judge"],
                         {"config": {**asked, "keep": "before-1"}})
        of_kept = {"questions": ["SELECT count(*) AS n FROM kept('before-1/1')"]}
        self.assertEqual(contract_check.run_config("contract_check", of_kept)["ops"]["contract_check_judge"],
                         {"config": {**of_kept, "tables": []}})
        of_served = {"questions": ["SELECT count(*) AS n FROM served.\"parcel/36\""], "served": ["parcel/36", "parcel-daily"]}
        self.assertEqual(contract_check.run_config("contract_check", of_served)["ops"]["contract_check_judge"],
                         {"config": {**of_served, "tables": []}})
        for lane, args in (("contract_check", {**of_served, "served": ["parcel/../edition.json"]}), ("contract_check", {"served": ["parcel"]}),
                           ("contract_check", {}), ("contract_check", {"tables": []}), ("contract_check", {"tables": "gold.search_name"}),
                           ("contract_check", {"tables": ["gold.no_such_table"]}), ("search_name_index_sync", {"tables": TABLES}),
                           ("contract_check", {**asked, "keep": "../serving"}), ("contract_check", {"tables": TABLES, "keep": "before"}), ("contract_check", {**asked, "questions": []}),
                           ("contract_check", {**asked, "questions": [" "]}), ("contract_check", {**asked, "tables": ["gold.no_such_table"]}),
                           ("contract_check", {**asked, "compare": TABLES}), ("contract_check", {"compare": ["gold.search_name"]}),
                           ("contract_check", {"compare": TABLES}), ("contract_check", {"where": "TRUE"}),
                           ("contract_check", {"compare": ["gold.search_name", "gold.search_name@now"]}),
                           ("search_name_index_sync", {"compare": ["gold.search_name", "gold.search_name@7"]})):
            with self.assertRaises(ValueError, msg=(lane, args)):
                contract_check.run_config(lane, args)


class TheLogHoldsCountsAndNoRowsOwnValues(unittest.TestCase):
    def test_counts_codes_and_the_names_a_question_gave_are_told(self):
        rows = [{"sido": "36", "differs.pnu": 3, "share": 0.1234567890123456, "made_on": "2026-12-31", "none": None, "kinds": ["title", "unit"]}]
        self.assertEqual(contract_check.lines([{"rows": rows}, {"rows": []}]),
                         ([{"question": 1, **rows[0]}, {"question": 2, "rows": 0}], []))

    def test_a_lot_a_name_an_address_and_a_telephone_are_not(self):
        for value in ("9999900000100010000", 9999900000100010000, "홍길동", "합성구 합성로 99", "010-9999-9999", "999999", ["홍길동"],
                      {"홍길동": 1}):
            kept, refused = contract_check.lines([{"rows": [{"n": 1, "value": value}]}])
            self.assertEqual((kept, len(refused)), ([], 1), value)
            self.assertNotIn(str(value), refused[0])

    def test_a_refusal_leaves_out_what_was_refused(self):
        _, [refused] = contract_check.lines([{"rows": [], "error": "Could not convert string '홍길동' to INT64, near 9999900000100010000"}])
        self.assertEqual(refused, "question 1: Could not convert string … to INT64, near …")


class TwoEditionsAreHeldKeyAgainstKey(unittest.TestCase):
    def test_an_edition_is_its_current_table_or_the_contracts_rule_at_a_snapshot(self):
        tables, question = contract_check.comparison(["gold.search_name@7", "gold.search_name"], "sido = '36'")
        self.assertEqual(tables, ["gold.search_name", "gold.search_name__current"])
        self.assertIn("FROM (SELECT * FROM lakehouse.gold.search_name AT (VERSION => 7)) WHERE (sido = '36')", question)
        self.assertIn("rank() OVER (PARTITION BY name_id", question)

    @unittest.skipIf(duckdb is None, "duckdb is not installed")
    def test_each_column_counts_the_rows_that_say_otherwise(self):
        table = "gold.search_name"
        _, question = contract_check.comparison([table, table], "sido = '36'")
        names = [name for name, *_ in contract_rules.columns(contract_rules.contracts(collect_lane.CONTRACTS)[table])]
        engine = duckdb.connect()
        engine.execute("ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold")
        for edition, rows in (("first", [("a", "36", "x"), ("b", "36", "x"), ("c", "36", None), ("d", "99", "x")]),
                              ("second", [("a", "36", "x"), ("b", "36", "y"), ("c", "36", "z"), ("e", "36", "x")])):
            engine.execute(f"CREATE TABLE lakehouse.gold.{edition} ({', '.join(f'{name} VARCHAR' for name in names)})")
            engine.executemany(f"INSERT INTO lakehouse.gold.{edition} (name_id, sido, name) VALUES (?, ?, ?)", rows)
        first, _, second = question.rpartition(f"lakehouse.{table}__current")
        found = engine.execute(f"{first}lakehouse.gold.second{second}".replace(f"lakehouse.{table}__current", "lakehouse.gold.first"))
        answer = dict(zip([column[0] for column in found.description], found.fetchone(), strict=True))
        self.assertEqual({name: count for name, count in answer.items() if count},
                         {"first_rows": 3, "second_rows": 4, "only_in_second": 1, "differs.name": 2})
        self.assertEqual(set(answer), {"first_rows", "second_rows", "only_in_first", "only_in_second",
                                       *(f"differs.{name}" for name in names if name != "name_id")})
        self.assertEqual(contract_check.lines([{"rows": [answer]}])[1], [])
