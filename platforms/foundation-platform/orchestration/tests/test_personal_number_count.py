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
# A document of each table that says a text as a name.
SAYS = {"gold.parcel_court_auction": "{'cases': [{'parties': [{'names': [%s]}, {'names': []}], 'survey': NULL}]}",
        "gold.parcel_public_auction": "{'items': [{'detail': {'leas_inf_list': [{'cltr_inpr_nm': %s}]}}]}"}


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class ThePersonsNumbersAreCounted(unittest.TestCase):
    def test_the_current_documents_that_hold_a_form_are_counted_and_their_names_told_by_shape(self):
        engine = duckdb.connect()
        engine.execute((collect_lane.PLATFORM_ROOT / personal_number_count.FUNCTION).read_text(encoding="utf-8"))
        engine.execute("CREATE TABLE held (pnu VARCHAR, version_seq BIGINT, row_state VARCHAR, said VARCHAR)")
        engine.executemany("INSERT INTO held VALUES (?, ?, ?, ?)", HELD)

        def asked(text):
            """What the log holds of the tables, whose documents say `text` of the rows as a name."""
            lines = []

            def read(queries):
                [(table, sql, _)] = queries
                document = f"CAST(to_json({SAYS[table] % text}) AS VARCHAR)"
                source = f"(SELECT *, {document} AS {personal_number_count.DOCUMENTS[table]} FROM held)"
                found = engine.execute(sql.replace("{source}", source))
                names = [column[0] for column in found.description]
                return [{"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

            contract_check.ONCE[personal_number_count.ASKED_WITH](read, log=lines.append)
            for said in ("홍길동", "전입일", "1999", "010"):
                self.assertNotIn(said, "\n".join(lines))
            return [json.loads(line.removeprefix("personal_number_count: ")) for line in lines]

        kept = "가 9999. 9. 9., 99-9999-9999"
        for held, shapes, text in (
                ({"held": 3, "form_1": 1, "form_2": 1, "form_3": 1, "form_4": 1},
                 {None: 1, "가(999999), 999-9999-9999": 1, "9999. 9. 9.가": 1, "가 999999-9******": 1, kept: 1}, "said"),
                ({"held": 0, "form_1": 0, "form_2": 0, "form_3": 0, "form_4": 0},
                 {None: 1, "가(○○○○○○), ○○○-○○○○-○○○○": 1, "○○○○. ○. ○.가": 1, "가 ○○○○○○-○******": 1, kept: 1},
                 "personal_numbers_hidden(said)")):
            lines = asked(text)
            for table in personal_number_count.DOCUMENTS:
                counted, *told = [line for line in lines if line["table"] == table]
                self.assertEqual(counted, {"table": table, "documents": 5, **held})
                self.assertEqual({line["shape"]: line["names"] for line in told if "shape" in line}, shapes)

    def test_a_name_masked_in_one_field_and_whole_in_another_is_counted_by_case(self):
        said = [("1", "홍○○", "lease", "임차인 홍길동이 점유"), ("1", "홍○○", "lease", "임차인 홍길동이 점유"),
                ("2", "홍O동", "remarks", "홍길동 전입"), ("3", "김**", "remarks", "김철수(임차인)"),
                ("4", "임○○", "lease", "점유자 임차인 홍길동"), ("5", "홍길순", "lease", "임차인 홍길순"),
                *((case, "이○○", "remarks", "이외의 부분") for case in "6789")]
        documents = {
            "gold.parcel_court_auction": lambda case, name, field, text: {
                "cases": [{"case_no": case, "parties": [{"names": [name]}], "survey": {field: text}}]},
            "gold.parcel_public_auction": lambda case, name, field, text: {
                "items": [{"cltr_mng_no": case, "detail": {"leas_inf_list": [{"cltr_inpr_nm": name}], field: text}}]}}
        engine = duckdb.connect()
        for table, document in documents.items():
            engine.execute(f"""CREATE OR REPLACE TABLE held AS SELECT unnest(range(len(told)))::VARCHAR AS pnu,
                1 AS version_seq, NULL AS row_state, unnest(told) AS {personal_number_count.DOCUMENTS[table]}
                FROM (SELECT ?::VARCHAR[] AS told)""", [[json.dumps(document(*row)) for row in said]])
            found = engine.execute(personal_number_count.whole(table).replace("{source}", "held")).fetchall()
            # The word that is no name is written by four cases; the two parcels of the first are one case.
            self.assertEqual(found, [("masked", 8, None, None), ("any", 7, 2, 3), ("remarks", 6, 1, 2), ("lease", 1, 1, 1)])

    def test_a_lane_writes_each_table(self):
        self.assertLessEqual({personal_number_count.ASKED_WITH, *personal_number_count.DOCUMENTS},
                             set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
