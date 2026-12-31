"""The lakehouse tables' one move to the catalog at AWS Glue (orchestration/foundation_dagster/table_move.py,
infra/aws/table-move.tf, lakehouse-tables.tf).

What failing this prevents: a table registered there with other columns, rows, tags or branches than it has, or a run
that may take away more than a trial's table. The tables' metadata are synthetic."""

import copy
import gzip
import http.server
import io
import json
import os
import threading
import types
import unittest
import uuid
from unittest import mock

import aws_stack
import boto3
from foundation_dagster import collect_lane, table_move

CONTRACT = collect_lane.contract()
TABLE = "silver.building_permit_annex_parking"
TRIAL = f"{TABLE}_smoke"
HOME = "s3://synthetic-bucket/tables/silver/building_permit_annex_parking-1"
AT = f"{HOME}/metadata/00007-one.gz.metadata.json"
LATER = f"{HOME}/metadata/00008-two.metadata.json"


def metadata(**other):
    """A table of one snapshot, whose last column is a list."""
    return {
        "format-version": 2, "table-uuid": "u", "location": HOME, "last-updated-ms": 1, "last-column-id": 5,
        "current-schema-id": 1, "default-spec-id": 0, "default-sort-order-id": 0, "last-partition-id": 999,
        "schemas": [
            {"schema-id": 0, "type": "struct", "fields": [
                {"id": 1, "name": "pnu", "required": True, "type": "string"},
                {"id": 5, "name": "dropped", "required": False, "type": "string"}]},
            {"schema-id": 1, "type": "struct", "fields": [
                {"id": 1, "name": "pnu", "required": True, "type": "string"},
                {"id": 2, "name": "area", "required": False, "type": "decimal(18, 2)"},
                {"id": 3, "name": "raw_columns", "required": True, "type": {
                    "type": "list", "element-id": 4, "element": "string", "element-required": False}}]}],
        "partition-specs": [{"spec-id": 0, "fields": []}], "sort-orders": [{"order-id": 0, "fields": []}],
        "properties": {"write.target-file-size-bytes": "1"}, "current-snapshot-id": 11,
        "refs": {"main": {"snapshot-id": 11, "type": "branch"}, "2026-11": {"snapshot-id": 11, "type": "tag"}},
        "snapshots": [{"snapshot-id": 11, "summary": {"operation": "append", "total-records": "3"}}],
        "metadata-log": [{"metadata-file": f"{HOME}/metadata/00006-zero.gz.metadata.json", "timestamp-ms": 0}], **other}


def loaded(**other):
    """The same table after one load at Glue."""
    held = metadata()
    return held | {
        "last-updated-ms": 2, "current-snapshot-id": 12,
        "refs": held["refs"] | {"main": {"snapshot-id": 12, "type": "branch"}},
        "snapshots": [*held["snapshots"], {"snapshot-id": 12, "summary": {"operation": "append", "total-records": "5"}}],
        "properties": held["properties"] | {"foundation.as-of.all": "2099-01"},
        "metadata-log": [*held["metadata-log"], {"metadata-file": AT, "timestamp-ms": 1}], **other}


class Files:
    """The bucket's files, by their address; the old catalog writes them compressed, Glue does not."""

    def __init__(self, files):
        self.files = files

    def get_object(self, Bucket, Key):
        text = json.dumps(self.files[f"s3://{Bucket}/{Key}"]).encode()
        return {"Body": io.BytesIO(gzip.compress(text) if ".gz." in Key else text)}


class Glue:
    """Glue's tables and what it was asked to change."""

    class exceptions:
        class EntityNotFoundException(Exception):
            pass

    def __init__(self, held=()):
        self.tables, self.asked = dict(held), []

    def get_table(self, DatabaseName, Name):
        if f"{DatabaseName}.{Name}" not in self.tables:
            raise self.exceptions.EntityNotFoundException
        return {"Table": {"VersionId": "4", "Parameters": {"metadata_location": self.tables[f"{DatabaseName}.{Name}"]}}}

    def create_table(self, DatabaseName, TableInput):
        self.asked.append(("create", TableInput))
        self.tables[f"{DatabaseName}.{TableInput['Name']}"] = TableInput["Parameters"]["metadata_location"]

    def update_table(self, DatabaseName, TableInput, **how):
        self.asked.append(("update", how))
        self.tables[f"{DatabaseName}.{TableInput['Name']}"] = TableInput["Parameters"]["metadata_location"]

    def delete_table(self, DatabaseName, Name):
        self.asked.append(("delete", f"{DatabaseName}.{Name}"))
        del self.tables[f"{DatabaseName}.{Name}"]

    def get_paginator(self, _):
        return types.SimpleNamespace(paginate=lambda DatabaseName: [{"TableList": [
            {"Name": name.split(".")[1]} for name in self.tables if name.startswith(f"{DatabaseName}.")]}])


class ARunNamesTheTablesThatMove(unittest.TestCase):
    def test_all_are_the_declared_tables_but_those_that_stay_under_the_names_they_get(self):
        names = table_move.placed(["all"], CONTRACT)
        declared, stays = set(collect_lane.lakekeeper_declaration()["tables"]), set(CONTRACT["table_move"]["stays"])
        self.assertLessEqual(stays, declared)
        self.assertEqual(set(names.values()), declared - stays)
        renamed = json.loads(table_move.NAMING.read_text(encoding="utf-8"))["renames"]["tables"]
        self.assertTrue(renamed)
        for old, new in renamed.items():
            self.assertEqual({name: table for name, table in names.items() if table.removesuffix("__current") == old},
                             {name.replace(old, new): name for name in declared if name.removesuffix("__current") == old}, old)

    def test_a_trial_is_a_table_under_one_more_name_and_no_other_word_is_taken(self):
        self.assertEqual(table_move.placed([TABLE, f"{TABLE}={TRIAL}"], CONTRACT), {TABLE: TABLE, TRIAL: TABLE})
        for words in (["silver.no_such_table"], [TABLE, TABLE], [f"{TABLE}=silver.other"],
                      [f"{TABLE}=media.a_smoke"], ["all", TABLE], [""]):
            with self.assertRaises(ValueError, msg=words):
                table_move.placed(words, CONTRACT)
        with self.assertRaises(ValueError):
            table_move.placed([TABLE], {**CONTRACT, "table_move": {**CONTRACT["table_move"], "stays": [TABLE]}})

    def test_a_launch_names_them_for_the_job_it_starts(self):
        words = [TABLE, f"{TABLE}={TRIAL}"]
        self.assertEqual(table_move.run_config({"tables": words}), {"ops": {"table_move_copy": {"config": {"tables": words}}}})
        for job, op in (("reshape", "table_move_change"), ("reconcile", "table_move_rehearsal")):
            self.assertEqual(table_move.run_config({"tables": words, "job": job}), {"ops": {op: {"config": {"tables": words}}}})
        for args in ({}, {"tables": []}, {"tables": TABLE}, {"tables": [1]}, {"tables": ["gold.no_such_table"]}):
            with self.assertRaises(ValueError, msg=args):
                table_move.run_config(args)


class AnEntryIsTheTable(unittest.TestCase):
    def test_it_is_made_once_with_its_columns_and_moved_as_it_was_read(self):
        glue = Glue()
        self.assertIsNone(table_move.register(glue, TABLE, AT, metadata()))
        [(done, entry)] = glue.asked
        self.assertEqual((done, entry["Name"], entry["StorageDescriptor"]["Location"]),
                         ("create", "building_permit_annex_parking", HOME))
        self.assertEqual([(each["Name"], each["Type"], each["Parameters"]["iceberg.field.id"], each["Parameters"]["iceberg.field.optional"])
                          for each in entry["StorageDescriptor"]["Columns"]],
                         [("pnu", "string", "1", "false"), ("area", "decimal(18,2)", "2", "true"),
                          ("raw_columns", "array<string>", "3", "false")])
        self.assertEqual(table_move.register(glue, TABLE, AT, metadata()), AT)
        self.assertEqual(len(glue.asked), 1, "an entry that names the file is left")
        self.assertEqual(table_move.register(glue, TABLE, LATER, metadata()), AT)
        self.assertEqual(glue.asked[-1], ("update", {"VersionId": "4", "SkipArchive": True}))

    def test_every_type_a_table_holds_has_glues_word(self):
        contracts = json.loads((collect_lane.LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json").read_text(encoding="utf-8"))
        for kind in {column["logical_type"] for each in contracts["contracts"].values() for column in each["columns"]}:
            self.assertTrue(table_move.hive(kind), kind)


class Compared(unittest.TestCase):
    """What the move says of one table, by what the catalogs say."""

    def moved(self, name=TABLE, differs=(), held=(), answer=None, files=()):
        glue = Glue(held)
        with mock.patch.object(table_move, "answered", return_value=answer or metadata()):
            line, wrong = table_move.move(name, {"table": TABLE, "metadata_location": AT, "differs": list(differs)}, None, glue,
                                          Files({AT: metadata(), **dict(files)}), CONTRACT)
        return line, wrong, glue

    def test_a_table_glue_answers_as_its_file_is_there(self):
        line, wrong, glue = self.moved(differs=["last-updated-ms", "metadata-log"])
        self.assertEqual((wrong, line["snapshot"], line["rows"], line["refs"], line["answered"], glue.tables),
                         ([], 11, 3, 2, {}, {TABLE: AT}))

    def test_a_table_whose_file_is_not_what_the_old_catalog_says_is_not_registered(self):
        line, wrong, glue = self.moved(differs=["refs", "last-updated-ms"])
        self.assertEqual((len(wrong), glue.asked), (1, []))
        self.assertNotIn("rows", line)

    def test_what_glue_adds_or_leaves_out_beside_the_table_is_told_and_refuses_nothing(self):
        answer = metadata()
        answer |= {"schemas": answer["schemas"][1:], "properties": answer["properties"] | {"table_type": "ICEBERG"}}
        line, wrong, _ = self.moved(answer=answer)
        self.assertEqual((wrong, sorted(line["answered"])),
                         ([], ["properties.table_type", "schemas.0", "schemas.0.dropped", "schemas.0.pnu"]))
        answer = metadata()
        del answer["schemas"][0]["fields"][1]
        line, wrong, _ = self.moved(answer=answer)
        self.assertEqual((wrong, line["answered"]["schemas.0"]), ([], [["pnu", "dropped"], ["pnu"]]))
        # What it says of an earlier schema is still what the file says.
        answer = metadata()
        answer["schemas"][0]["fields"].reverse()
        self.assertEqual(self.moved(answer=answer)[1], ["Glue answers schemas.0 otherwise"])

    def test_a_column_glue_answers_otherwise_is_refused_by_its_name(self):
        for change in ({"id": 9}, {"required": True}, {"type": "string"}):
            answer = metadata()
            answer["schemas"][1]["fields"][1] |= change
            _, wrong, _ = self.moved(answer=answer)
            self.assertEqual(wrong, ["Glue answers schemas.1.area otherwise"], change)
        answer = metadata()
        del answer["schemas"][1]["fields"][2]["type"]["element-id"]
        self.assertEqual(self.moved(answer=answer)[1], ["Glue answers schemas.1.raw_columns otherwise"])
        answer = metadata(**{"partition-specs": [{"spec-id": 0, "fields": [{"name": "sido", "source-id": 1}]}]})
        self.assertEqual(self.moved(answer=answer)[1], ["Glue answers partition-specs.0 otherwise"])
        # A property the table has and the answer has otherwise is no addition.
        self.assertEqual(self.moved(answer=metadata(properties={}))[1], ["Glue answers properties.write.target-file-size-bytes otherwise"])

    def test_the_file_glue_wrote_since_is_the_registered_one_and_its_commits(self):
        held = {TABLE: LATER}
        line, wrong, glue = self.moved(held=held, files={LATER: loaded()})
        self.assertEqual((wrong, line["written_at_glue"], glue.tables), ([], {}, {TABLE: AT}))
        nested = copy.deepcopy(loaded())
        del nested["schemas"][1]["fields"][2]["type"]["element-id"]
        for written, part in ((nested, "schemas.1.raw_columns"), (loaded(refs={"main": {"snapshot-id": 12, "type": "branch"}}), "refs.2026-11"),
                              (loaded(properties={}), "properties.write.target-file-size-bytes"),
                              (loaded(snapshots=loaded()["snapshots"][1:]), "snapshots.11")):
            _, wrong, _ = self.moved(held=held, files={LATER: written})
            self.assertEqual(wrong, [f"what Glue wrote of it is otherwise in {part}"])

    def test_a_trials_change_and_an_earlier_file_of_the_old_place_are_not_glues_writing(self):
        changed = loaded(**{"current-schema-id": 2})
        self.assertNotIn("written_at_glue", self.moved(name=TRIAL, held={TRIAL: LATER}, files={LATER: changed})[0])
        earlier = f"{HOME}/metadata/00006-zero.gz.metadata.json"
        line, wrong, _ = self.moved(held={TABLE: earlier}, files={earlier: metadata(**{"metadata-log": []})})
        self.assertEqual((wrong, "written_at_glue" in line), ([], False))


class Refusing(http.server.BaseHTTPRequestHandler):
    """Glue's two doors, which refuse each thing the first time it is asked, as one asked too often (429)."""

    def do_POST(self):  # noqa: N802 - the http.server name
        self.rfile.read(int(self.headers["Content-Length"]))
        asked = self.headers["X-Amz-Target"].removeprefix("AWSGlue.")
        self.answer(asked, *((400, {"__type": "EntityNotFoundException"}) if asked == "GetTable" else (200, {})))

    def do_GET(self):  # noqa: N802 - the http.server name
        self.answer("the table", 200, {"metadata": metadata()})

    def answer(self, asked, status, body):
        if asked not in self.server.asked:
            status, body = 429, {"__type": "ThrottlingException"}
        self.server.asked.append(asked)
        text = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(text)))
        self.end_headers()
        self.wfile.write(text)

    def log_message(self, *_):
        pass


class AskedTooOften(unittest.TestCase):
    def test_what_glue_refuses_is_asked_again_and_the_table_is_there(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Refusing)
        server.asked = []
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        door = f"http://127.0.0.1:{server.server_address[1]}"
        session = boto3.Session(uuid.uuid4().hex, uuid.uuid4().hex, region_name=CONTRACT["region"])
        with mock.patch.dict(os.environ, {"AWS_ENDPOINT_URL_GLUE": door}), \
                mock.patch.object(collect_lane, "glue_client", return_value={collect_lane.env_name("LAKEHOUSE_CATALOG_URI"): door}):
            line, wrong = table_move.move(TABLE, {"table": TABLE, "metadata_location": AT, "differs": []}, session,
                                          table_move.entries(session), Files({AT: metadata()}), CONTRACT)
        self.assertEqual((wrong, line["was"], line["answered"], line["rows"]), ([], None, {}, 3))
        self.assertEqual(server.asked, ["GetTable"] * 2 + ["CreateTable"] * 2 + ["the table"] * 2)


class ARunMovesEveryTableItCan(unittest.TestCase):
    ONE, TWO = "silver.legal_dong_code", TABLE

    def ran(self, copied, rows=lambda names: {name: 3 for name in names}, words=None, held=(), codes=()):
        """(what was wrong, the log's lines, what the publisher was asked, Glue) of a run whose copy answers `copied`, and
        whose commands end with `codes`."""
        glue, lines, asked = Glue(held), [], []

        def publisher(command, *arguments, env, **how):
            asked.append((command, env))
            if "--answers" in arguments:
                with open(arguments[arguments.index("--answers") + 1], "w", encoding="utf-8") as answers:
                    answers.writelines(f"{json.dumps(each)}\n" for each in copied)
            return types.SimpleNamespace(returncode=dict(codes).get(command, 0))

        clients = {"glue": glue, "s3": Files({AT: metadata()}), "ssm": object()}
        boto3 = types.SimpleNamespace(Session=lambda region_name: types.SimpleNamespace(
            client=lambda name, **_: clients[name]))
        with mock.patch.dict("sys.modules", {"boto3": boto3}), mock.patch.object(table_move, "publisher", publisher), \
                mock.patch.object(table_move, "answered", return_value=metadata()), \
                mock.patch.object(table_move, "counted", lambda names, _: rows(names)), \
                mock.patch.object(collect_lane, "run_catalog_client", lambda ssm, principal: {"PRINCIPAL": principal}):
            refused = table_move.copy(words or [self.ONE, self.TWO], CONTRACT, lines.append)
        return refused, [json.loads(line.removeprefix("table_move: ")) for line in lines], asked, glue

    def copied(self, *tables, **other):
        return [{"table": table, "metadata_location": AT, "differs": [], **other} for table in tables]

    def test_glue_is_asked_to_take_our_writes_first_and_the_old_catalog_as_a_reader(self):
        refused, lines, asked, _ = self.ran(self.copied(self.ONE, self.TWO))
        self.assertEqual((refused, sorted(line["counted"] for line in lines)), ([], [3, 3]))
        [(check, at_glue), (copying, at_the_old)] = asked
        self.assertEqual((check, copying), ("check-lakehouse-catalog-writes", "copy-lakehouse-tables"))
        self.assertEqual(at_glue, {
            "LAKEHOUSE_CHECK_CATALOG_URI": f"https://glue.{CONTRACT['region']}.amazonaws.com/iceberg",
            "LAKEHOUSE_CHECK_WAREHOUSE": CONTRACT["account"]["id"], "LAKEHOUSE_CHECK_TABLE": table_move.WRITES_CHECK})
        self.assertEqual(at_the_old["PRINCIPAL"], CONTRACT["checks"]["catalog_principal"])

    def test_a_table_that_did_not_come_is_named_and_the_others_are_there(self):
        refused, lines, _, glue = self.ran(self.copied(self.TWO), codes={"copy-lakehouse-tables": 1})
        self.assertEqual(refused, ["the copy ended with code 1", f"{self.ONE}: not copied"])
        self.assertEqual((len(lines), glue.tables), (1, {self.TWO: AT}))
        # One whose file is not the catalog's word, and one whose file is not there.
        refused, lines, _, glue = self.ran([*self.copied(self.ONE, differs=["refs"]), *self.copied(self.TWO)])
        self.assertEqual((len(refused), list(glue.tables)), (1, [self.TWO]))
        refused, _, _, glue = self.ran([*self.copied(self.ONE, metadata_location="s3://synthetic-bucket/none"), *self.copied(self.TWO)])
        self.assertEqual((len(refused), list(glue.tables)), (1, [self.TWO]))
        self.assertIn(self.ONE, refused[0])

    def test_writes_glue_refuses_fail_the_run_once_every_table_is_there(self):
        refused, lines, _, glue = self.ran(self.copied(self.ONE, self.TWO), codes={"check-lakehouse-catalog-writes": 1})
        self.assertEqual(refused, ["the check of our writes ended with code 1"])
        self.assertEqual((len(lines), set(glue.tables)), (2, {self.ONE, self.TWO}))

    def test_rows_duckdb_reads_otherwise_refuse_the_run(self):
        refused, _, _, _ = self.ran(self.copied(self.ONE, self.TWO), rows=lambda names: {name: "absent" for name in names})
        self.assertEqual(len(refused), 2)

    def test_the_whole_move_lets_the_trials_entries_go_and_names_any_other(self):
        names = table_move.placed(["all"], CONTRACT)
        held = {TRIAL: AT, "gold.of_nobody": AT}
        refused, _, _, glue = self.ran(self.copied(*set(names.values())), words=["all"], held=held)
        self.assertEqual(refused, ["gold.of_nobody: at Glue, and none of the tables that move"])
        self.assertEqual([each for each in glue.asked if each[0] == "delete"], [("delete", TRIAL)])
        self.assertEqual(set(glue.tables), {*names, "gold.of_nobody"})

    def test_a_log_line_holds_the_first_differences_alone(self):
        line = json.loads(table_move.told({"table": TABLE, "answered": {f"properties.{n}": [None, "x"] for n in range(30)}}))
        self.assertEqual((line["table"], len(line["answered"])), (TABLE, 20))


class ItsRunMayMakeAndMoveTablesAlone(unittest.TestCase):
    def test_its_role_writes_nothing_at_the_old_catalog_and_deletes_a_checks_or_a_trials_alone(self):
        role = json.loads(table_move.run_tags(CONTRACT)["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.endswith(f"{CONTRACT['ecs']['run_role_path']}{CONTRACT['tags']['project']}-table-move"), role)
        policy = aws_stack.statements("data.aws_iam_policy_document.table_move")
        deletes = {sid: each for sid, each in policy.items() if any("Delete" in action for action in each["actions"])}
        self.assertEqual({sid: each["actions"] for sid, each in deletes.items()},
                         {"LetAChecksOrATrialsTableGo": ["glue:DeleteTable"], "DeleteAChecksFiles": ["s3:DeleteObject"]})
        self.assertEqual(deletes["DeleteAChecksFiles"]["resources"], ["${local.tables_files}/silver/*_smoke-*"])
        self.assertIn("_smoke", deletes["LetAChecksOrATrialsTableGo"]["resources"])
        self.assertEqual(policy["ReadTheReadersCatalogClient"]["resources"], "${local.check_catalog_client}")

    def test_its_run_is_priced_with_the_spark_task_its_reshape_starts(self):
        from foundation_dagster import maintenance

        block = CONTRACT["table_move"]
        self.assertEqual(block["task"], maintenance.contract()["aws"]["run"])
        alone = collect_lane.run_usage.hourly_usd(CONTRACT["collect"]["size_classes"][block["size"]], CONTRACT["checks"]["code_changed"])
        self.assertGreater(collect_lane.hourly_usd(CONTRACT, "table_move"), alone)


if __name__ == "__main__":
    unittest.main()
