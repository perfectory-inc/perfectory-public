"""Every table of the Lakekeeper catalog is maintained by Iceberg's own procedures, with the contract's values, in the
contract's order, with vended credentials only (orchestration/foundation_dagster/maintenance.py, the Spark
task's orchestration/deploy/maintenance/spark_maintenance.py).

What failing this prevents: the state lakehouse-maintenance.contract.json was written against on
2026-08-30, 3,160 data files of 5 MB on average, snapshots never expired and orphan cleanup never run, growing again
in the Lakekeeper catalog, where nothing maintained a table; and an expiry that falls back to Iceberg's five-day default
because a table lacks the declared retention.

The Spark program runs here against a stand-in SparkSession that records each statement; the Dagster wiring is loaded
with Dagster where it is installed (CI), and skipped elsewhere.
"""

import importlib.util
import json
import pathlib
import re
import types
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
ROOT = PLATFORM.parents[1]
AWS = PLATFORM / "orchestration" / "foundation_dagster"
SPARK = PLATFORM / "orchestration" / "deploy" / "maintenance" / "spark_maintenance.py"
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import maintenance  # noqa: E402

CONTRACT = maintenance.contract()
PLATFORM_CONTRACT = collect_lane.contract()
TABLES = ["silver.synthetic_notice_attachment", "silver.synthetic_notice_detail"]
ENVIRONMENT = {"CLIENT_ID": "client", "CLIENT_SECRET": "not-a-real-secret", "TOKEN_URI": "https://idp.invalid/token",
               "SCOPE": "catalog/read", "CATALOG_URI": "https://catalog.invalid/catalog", "WAREHOUSE": "synthetic"}


def spark_program():
    spec = importlib.util.spec_from_file_location("spark_maintenance", SPARK)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Session:
    """A SparkSession that records each statement and answers a statement by its prefix (rows, or an exception)."""

    def __init__(self, answers):
        self.statements, self.answers = [], answers

    def sql(self, text):
        self.statements.append(text)
        for prefix, answer in self.answers.items():
            if text.startswith(prefix):
                if isinstance(answer, Exception):
                    raise answer
                return types.SimpleNamespace(collect=lambda answer=answer: [
                    types.SimpleNamespace(asDict=lambda row=row: dict(row)) for row in answer])
        return types.SimpleNamespace(collect=list)


class TheContractIsTheOneSource(unittest.TestCase):
    def test_the_table_properties_are_the_contracts_retention_and_sizes(self):
        self.assertEqual(CONTRACT["aws"]["table_properties"], {
            "history.expire.max-snapshot-age-ms": str(CONTRACT["snapshot_expiry"]["retain_days"] * 86_400_000),
            "history.expire.min-snapshots-to-keep": str(CONTRACT["snapshot_expiry"]["retain_last"]),
            "write.parquet.row-group-size-bytes": str(CONTRACT["compaction"]["row_group_bytes"]),
            "write.target-file-size-bytes": str(CONTRACT["compaction"]["target_file_bytes"]),
        })

    def test_the_steps_keep_the_contracts_order_and_the_program_knows_each(self):
        steps = CONTRACT["aws"]["steps"]
        self.assertEqual([step for step in steps if step in CONTRACT["order"]], CONTRACT["order"])
        self.assertLess(steps.index("rows_tag"), steps.index("snapshot_expiry"), "what readers read is tagged before expiry")
        # The tables' move asks for the one more (table_move.py), and takes it away.
        self.assertEqual({*steps, "reshape"}, set(spark_program().STEPS))

    def test_the_image_is_the_pinned_stock_spark_with_the_contracts_iceberg_and_pipes_only(self):
        dockerfile = (PLATFORM / "orchestration" / "deploy" / "Dockerfile.maintenance").read_text(encoding="utf-8")
        pins = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))
        image = "apache/spark:4.1.4-scala2.13-java17-python3-ubuntu"
        self.assertIn(f"FROM {image}@{pins['container_images'][image]} AS spark\n", dockerfile)
        version = CONTRACT["aws"]["iceberg_version"]
        self.assertEqual(re.findall(r"https://repo1\.maven\.org/maven2/org/apache/iceberg/[^/]+/([^/]+)/", dockerfile),
                         [version, version])
        self.assertEqual(len(re.findall(r"ADD --checksum=sha256:[0-9a-f]{64}", dockerfile)), 2)
        self.assertIn(f"COPY orchestration/deploy/maintenance/spark_maintenance.py {maintenance.SPARK_PROGRAM}\n",
                      dockerfile)
        lock = (PLATFORM / "orchestration" / "deploy" / "requirements-maintenance.in").read_text(encoding="utf-8")
        aws = (PLATFORM / "orchestration" / "deploy" / "requirements-aws.in").read_text(encoding="utf-8")
        dagster_version = re.search(r"^dagster==(\S+)$", aws, re.MULTILINE).group(1)
        self.assertEqual(re.findall(r"^[a-z][\w-]*==\S+$", lock, re.MULTILINE), [f"dagster-pipes=={dagster_version}"])


class ARunStartsTheSparkTaskThroughPipes(unittest.TestCase):
    def test_the_plan_carries_each_steps_values(self):
        plan = maintenance.plan(TABLES, CONTRACT)
        target = CONTRACT["compaction"]["target_file_bytes"]
        self.assertEqual(plan["compaction"]["min-file-size-bytes"],
                         str(int(target * CONTRACT["compaction"]["trigger_small_file_fraction"])))
        self.assertEqual(plan["compaction"]["min-input-files"], str(CONTRACT["compaction"]["trigger_small_file_count"]))
        self.assertEqual(set(plan["retention"]), {"history.expire.max-snapshot-age-ms", "history.expire.min-snapshots-to-keep"})
        self.assertEqual(plan["orphan_cleanup"]["safety_days"], CONTRACT["orphan_cleanup"]["safety_days"])
        # A table's skip travels with the plan (the floors skipped compaction until their move;
        # no table skips one now).
        skipping = dict(CONTRACT, tables={"silver.synthetic": {"skip": ["compaction"], "reason": "synthetic"}})
        self.assertEqual(maintenance.plan(["silver.synthetic"], skipping)["skip"]["silver.synthetic"], ["compaction"])

    def test_the_catalogs_r2_reads_are_the_engine_contracts_and_a_failed_task_runs_again(self):
        read = json.loads(maintenance.ENGINE_CONTRACT.read_text(encoding="utf-8"))["r2_read"]
        catalog = maintenance.plan(TABLES, CONTRACT)["catalog"]
        self.assertEqual(catalog["s3.retry.num-retries"], str(read["num_retries"]))
        self.assertEqual(catalog["http-client.apache.connection-time-to-live-ms"], str(read["connection_ttl_ms"]))
        self.assertRegex(CONTRACT["aws"]["spark"]["master"], r"^local\[\d+,[2-9]\]$", "plain local[N] retries no task")

    def test_the_task_is_the_contracts_family_in_the_runs_network_at_the_contracts_size(self):
        network = {"cluster": "c", "launchType": "FARGATE", "networkConfiguration": {"awsvpcConfiguration": {}}}
        task = maintenance.spark_task(PLATFORM_CONTRACT, CONTRACT, network)
        self.assertEqual(task["taskDefinition"], PLATFORM_CONTRACT["maintenance"]["spark_family"])
        self.assertEqual(task["cluster"], "c")
        self.assertEqual(task["overrides"]["memory"], str(CONTRACT["aws"]["run"]["memory"]))
        [container] = task["overrides"]["containerOverrides"]
        self.assertEqual(container["name"], PLATFORM_CONTRACT["maintenance"]["spark_container"])
        self.assertEqual(container["command"][-1], maintenance.SPARK_PROGRAM)
        self.assertIn(CONTRACT["aws"]["spark"]["driver_memory"], container["command"])
        # Together or not at all: with one alone PySpark does not find its JVM.
        self.assertIn("-Djava.net.preferIPv6Addresses=true", container["command"])
        self.assertIn({"name": "SPARK_PREFER_IPV6", "value": "true"}, container["environment"])

    def test_the_task_works_at_the_catalog_the_tables_are_at_unless_the_plan_asked_says_which(self):
        client = mock.Mock()
        modules = {"boto3": mock.Mock(), "dagster_aws.pipes": mock.Mock(PipesECSClient=mock.Mock(return_value=client))}
        with mock.patch.dict("sys.modules", modules), mock.patch.object(collect_lane, "child_task_kwargs", return_value={}):
            for catalog, asked in (("lakekeeper", None), ("glue", None), ("lakekeeper", {"glue": "synthetic-1"})):
                maintenance.run_spark(None, TABLES, {**PLATFORM_CONTRACT, "lakehouse": {"catalog": catalog}}, CONTRACT, asked)
        self.assertEqual([call.kwargs["extras"]["plan"].get("glue") for call in client.run.call_args_list],
                         [None, PLATFORM_CONTRACT["region"], "synthetic-1"])

    def test_the_runs_carry_the_maintenance_role_under_the_run_path_and_their_kind(self):
        tags = maintenance.run_tags(PLATFORM_CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.startswith(f"arn:aws:iam::{PLATFORM_CONTRACT['account']['id']}:role"
                                        f"{PLATFORM_CONTRACT['ecs']['run_role_path']}"), role)
        self.assertTrue(role.endswith(PLATFORM_CONTRACT["maintenance"]["role"]))
        self.assertEqual(tags[collect_lane.KIND_TAG], maintenance.KIND)
        # One maintenance run at a time by its op's own Dagster pool, one slot like every pool (the
        # queue limits by no tag).
        queue = (AWS.parent / "deploy" / "dagster.yaml").read_text(encoding="utf-8")
        self.assertIn("  pools:\n    granularity: run\n    default_limit: 1\n", queue, "one run a pool at a time")
        self.assertNotIn("tag_concurrency_limits", queue)
        source = (AWS / "maintenance.py").read_text(encoding="utf-8")
        self.assertIn('pool="lakehouse_maintenance"', source)

    def test_the_failed_tables_come_from_the_programs_custom_message(self):
        self.assertEqual(maintenance.failed_tables([{"failed": [TABLES[1]]}, "noise", {"failed": []}]), [TABLES[1]])


class TheProgramRunsOnlyIcebergsOwnProcedures(unittest.TestCase):
    def held(self):
        """A table's properties, the release mark of its set (which names none of it) among them."""
        return [{"key": key, "value": value} for key, value in {**CONTRACT["aws"]["table_properties"],
                                                                "foundation.release": '{"run": "r", "tables": {}}'}.items()]

    def test_spark_reaches_storage_only_through_the_catalogs_vended_credentials(self):
        settings = spark_program().catalog_settings(ENVIRONMENT)
        self.assertEqual(settings["spark.sql.catalog.lk.header.X-Iceberg-Access-Delegation"], "vended-credentials")
        self.assertEqual(settings["spark.sql.catalog.lk.s3.delete-enabled"], "true")
        self.assertFalse([key for key in settings if re.search(r"(?i)access-key|secret-access|s3\.endpoint", key)])
        with self.assertRaises(RuntimeError):
            spark_program().catalog_settings({"CLIENT_ID": "client"})

    def test_at_glue_spark_reads_each_table_from_its_own_file_as_its_tasks_role(self):
        # A REST catalog takes Glue's answer for the table, which lacks what Glue's own entry does.
        settings = spark_program().catalog_settings({}, glue="xx-1")
        self.assertEqual((settings["spark.sql.catalog.lk.type"], settings["spark.sql.catalog.lk.client.region"]), ("glue", "xx-1"))
        self.assertFalse([key for key in settings if re.search(r"(?i)credential|token|access-key|uri", key) and "redaction" not in key])
        at_the_old = spark_program().catalog_settings(ENVIRONMENT)
        self.assertEqual({key: value for key, value in settings.items() if ".lk." not in key},
                         {key: value for key, value in at_the_old.items() if ".lk." not in key})

    def test_the_reshape_writes_every_file_again_in_the_tables_order_and_counts_its_rows_twice(self):
        job, plan = spark_program(), maintenance.plan(TABLES, CONTRACT)
        job.order_id = lambda spark, table: 2
        for others, sums in (([{"1": 1}], [("3", "7"), ("3", "7")]), ([{"1": 1}], [("3", "7"), ("3", "8")]), ([], [])):
            session = Session({"SELECT 1": others, "CALL lk.system.rewrite_data_files": [{"rewritten_data_files_count": 2}]})
            session.table = lambda name: types.SimpleNamespace(columns=["pnu", "area"])
            answered, left = session.sql, iter(sums)

            def sql(text, session=session, answered=answered, left=left):
                if text.startswith("SELECT count(*)"):
                    held, hashed = next(left)
                    session.answers["SELECT count(*)"] = [{"held": held, "hashed": hashed}]
                return answered(text)

            session.sql = sql
            if sums and sums[0] != sums[1]:
                with self.assertRaisesRegex(RuntimeError, "are not now"):
                    job.reshape(session, TABLES[0], plan, None)
                continue
            made = job.reshape(session, TABLES[0], plan, None)
            asked = [text.split("(")[0] for text in session.statements]
            self.assertIn(f"FROM lk.{TABLES[0]}.data_files WHERE sort_order_id IS DISTINCT FROM 2", session.statements[0])
            if not others:
                self.assertEqual((made, len(asked)), ([{"in_order": 2}], 1), "a table in its order is passed over")
                continue
            self.assertEqual(made, [{"order": 2, "held": "3", "hashed": "7"}, {"rewritten_data_files_count": 2}])
            self.assertEqual(asked[1:], ["SELECT count", "CALL lk.system.rewrite_data_files", "SELECT count"])
            self.assertTrue(session.statements[1].endswith(f"FROM lk.{TABLES[0]}") and "xxhash64(`pnu`, `area`)" in session.statements[1])
            for said in ("strategy => 'sort'", "'rewrite-all', 'true'"):
                self.assertIn(said, session.statements[2])

    def test_each_table_gets_the_upstream_procedures_in_order_and_is_reported(self):
        session = Session({"SELECT snapshot_id FROM": [{"snapshot_id": 99}], "SHOW TBLPROPERTIES": self.held()})
        reported = []
        failed = spark_program().maintain(session, maintenance.plan(TABLES, CONTRACT),
                                          lambda table, steps: reported.append((table, sorted(steps))))
        self.assertEqual(failed, [])
        self.assertEqual(reported, [(table, sorted(CONTRACT["aws"]["steps"])) for table in TABLES])
        kinds = [re.match(r"(CALL lk\.system\.\w+|SELECT|SHOW TBLPROPERTIES)", text).group(1)
                 for text in session.statements]
        once = [kind for index, kind in enumerate(kinds) if index == 0 or kind != kinds[index - 1]]
        # The input pins' refs read (no consumer pins here, so no tag moves) and the mark's come before the expiry.
        self.assertEqual(once[:8], ["CALL lk.system.rewrite_data_files", "CALL lk.system.rewrite_manifests", "SELECT",
                                    "SHOW TBLPROPERTIES", "SELECT", "SHOW TBLPROPERTIES", "CALL lk.system.expire_snapshots",
                                    "CALL lk.system.remove_orphan_files"])
        self.assertEqual(len(once), 16)
        self.assertIn("strategy => 'sort'", session.statements[0], "a merge keeps the table's order")
        expiry = next(text for text in session.statements if "expire_snapshots" in text)
        self.assertNotIn("older_than", expiry, "expiry reads the table's own retention")
        self.assertIn("prefix_listing => true", next(text for text in session.statements if "remove_orphan_files" in text))

    def test_a_table_without_the_declared_retention_is_not_expired_and_the_next_table_still_runs(self):
        session = Session({"SELECT snapshot_id FROM": [{"snapshot_id": 99}],
                           f"SHOW TBLPROPERTIES lk.{TABLES[0]}": [{"key": "history.expire.min-snapshots-to-keep", "value": "1"}],
                           f"SHOW TBLPROPERTIES lk.{TABLES[1]}": self.held()})
        reported = []
        failed = spark_program().maintain(session, maintenance.plan(TABLES, CONTRACT),
                                          lambda table, steps: reported.append(table))
        self.assertEqual((failed, reported), ([TABLES[0]], [TABLES[1]]))
        expired = [text for text in session.statements if "expire_snapshots" in text]
        self.assertEqual(len(expired), 1)
        self.assertIn(TABLES[1], expired[0])

    def test_the_input_pins_follow_each_consumers_recorded_base_and_drop_what_none_records(self):
        # The consumer's newest commit that records the version sequence names
        # the pin; a later compaction (no version sequence) does not move it, and another consumer's tag goes.
        job = spark_program()
        history = [{"summary": {"operation": "replace"}},
                   {"summary": {job.VERSION_SEQ_PROPERTY: "3", job.SOURCE_SNAPSHOTS_PROPERTY: json.dumps({TABLES[0]: "41"})}},
                   {"summary": {job.VERSION_SEQ_PROPERTY: "2", job.SOURCE_SNAPSHOTS_PROPERTY: json.dumps({TABLES[0]: "40"})}}]
        stale = job.INPUT_TAG_PREFIX + "gold-synthetic_retired"
        session = Session({"SELECT s.summary FROM lk.gold.synthetic_versions": history,
                           "SELECT s.summary FROM lk.gold.synthetic_other": [{"summary": {"operation": "append"}}],
                           "SELECT s.summary FROM lk.gold.synthetic_forged": [{"summary": {
                               job.VERSION_SEQ_PROPERTY: "1", job.SOURCE_SNAPSHOTS_PROPERTY: json.dumps({TABLES[0]: "99"})}}],
                           "SELECT snapshot_id FROM": [{"snapshot_id": 40}, {"snapshot_id": 41}],
                           "SELECT name, snapshot_id FROM": [{"name": stale, "snapshot_id": 7},
                                                             {"name": "2026-11", "snapshot_id": 8}]})
        plan = {"pins": {TABLES[0]: ["gold.synthetic_forged", "gold.synthetic_other", "gold.synthetic_versions"]}}
        done = job.input_pins(session, TABLES[0], plan, None)
        kept = job.INPUT_TAG_PREFIX + "gold-synthetic_versions"
        # A recorded snapshot the table does not hold is reported, never tagged.
        self.assertEqual(done, [{"consumer": "gold.synthetic_forged", "snapshot_id": 99, "not_held": True},
                                {"tag": kept, "snapshot_id": 41}, {"tag": stale, "dropped": True}])
        changes = [text for text in session.statements if text.startswith("ALTER TABLE")]
        self.assertEqual(changes, [f"ALTER TABLE lk.{TABLES[0]} CREATE OR REPLACE TAG `{kept}` AS OF VERSION 41",
                                   f"ALTER TABLE lk.{TABLES[0]} DROP TAG IF EXISTS `{stale}`"],
                         "another's tag is not an input tag")

    def test_what_the_mark_names_is_tagged_before_anything_expires(self):
        job, first = spark_program(), "silver.synthetic_first"
        now = {TABLES[0]: {"log": 9, "current": 21}}
        before = {"run": "r1", "tables": {TABLES[0]: {"log": 7, "current": 20}}}
        rows_now, rows_before = job.ROWS_TAG, job.ROWS_BEFORE_TAG

        def session(mark, held):
            held = [{"name": name, "snapshot_id": snapshot} for name, snapshot in held.items()]
            text = [{"key": job.RELEASE_PROPERTY, "value": json.dumps(mark)}] if mark else []
            return Session({f"SHOW TBLPROPERTIES lk.{first}": text, "SELECT name, snapshot_id FROM": held})

        def said(table, mark, held):
            asked = session(mark, held)
            job.rows_tag(asked, table, {"marks": {table: first}}, None)
            return [text.removeprefix(f"ALTER TABLE lk.{table} ") for text in asked.statements if text.startswith("ALTER TABLE")]

        def put(name, snapshot):
            return f"CREATE OR REPLACE TAG `{name}` AS OF VERSION {snapshot}"

        mark = {"run": "r2", "tables": now, "before": before}
        for table, log, was in ((TABLES[0], 9, 7), (f"{TABLES[0]}__current", 21, 20)):
            self.assertEqual(said(table, mark, {}), [put(rows_now, log), put(rows_before, was)])
            self.assertEqual(said(table, mark, {rows_now: log, rows_before: was}), [])
            self.assertEqual(said(table, mark, {rows_now: was, rows_before: 1}), [put(rows_now, log), put(rows_before, was)])
            # Taken back, readers have no edition before; a set with no mark yet, or whose mark names none of it, moves none.
            self.assertEqual(said(table, {**before, "held": True}, {rows_now: log, rows_before: was}),
                             [put(rows_now, was), f"DROP TAG IF EXISTS `{rows_before}`"])
            self.assertEqual(said(table, None, {rows_now: 3, rows_before: 2}), [])
            self.assertEqual(said(table, {"run": "r1", "tables": {}}, {rows_now: 3}), [])
        plan = {"marks": {TABLES[0]: first}, "retention": {}}
        for marked, expires in ((None, False), ({**before, "held": True}, False), (mark, True)):
            asked = session(marked, {})
            job.snapshot_expiry(asked, TABLES[0], plan, None)
            self.assertEqual(any("expire_snapshots" in text for text in asked.statements), expires, marked)

    def test_each_table_is_read_at_the_mark_of_the_first_of_its_lanes_tables(self):
        places = ["gold.place_number", "gold.place_id_bridge", "gold.place_number__current"]
        alone = ["gold.search_name", "gold.search_name__current"]
        self.assertEqual(maintenance.plan([*places, *alone], CONTRACT)["marks"],
                         dict.fromkeys(places, "gold.place_id_bridge") | dict.fromkeys(alone, "gold.search_name"))

    def test_the_plan_names_each_tables_consumers_from_the_declarations_grants(self):
        declaration = {"lanes": {"a_build": {"select": [TABLES[0], "silver.elsewhere"], "write": ["gold.synthetic_versions"]},
                                 "b_load": {"write": [TABLES[1]]},
                                 "c_reader": {"select": [TABLES[0]]}}}
        self.assertEqual(maintenance.plan(TABLES, CONTRACT, declaration=declaration)["pins"],
                         {TABLES[0]: ["gold.synthetic_versions"]})

    def test_the_asset_key_is_the_maintenance_assets(self):
        self.assertEqual(spark_program().asset_key(TABLES[0]), "maintenance/silver/synthetic_notice_attachment")


@unittest.skipIf(dagster is None, "Dagster is not installed here; CI runs it")
class EveryDeclaredTableHasItsMaintenance(unittest.TestCase):
    def test_one_asset_per_table_after_its_table_one_sensor_and_the_runs_results(self):
        calls = []

        class Invocation:
            def get_results(self):
                return [dagster.MaterializeResult(asset_key=maintenance.maintenance_key(TABLES[0]))]

            def get_custom_messages(self):
                return [{"failed": [TABLES[1]]}]

        def spark(context, tables, platform, contract):
            calls.append(tables)
            return Invocation()

        defs = maintenance.definitions(TABLES, spark=spark)
        specs = {spec.key: spec for spec in defs.resolve_all_asset_specs() if spec.key.path[0] == "maintenance"}
        self.assertEqual(sorted(specs), sorted(maintenance.maintenance_key(table) for table in TABLES))
        for table in TABLES:
            spec = specs[maintenance.maintenance_key(table)]
            self.assertEqual([dep.asset_key for dep in spec.deps], [maintenance.table_key(table)])
            self.assertIsNotNone(spec.automation_condition)
        [sensor] = defs.sensors
        self.assertEqual(sensor.run_tags, maintenance.run_tags(PLATFORM_CONTRACT))
        self.assertFalse(defs.jobs, "the job by hand is where its table is")
        check = PLATFORM_CONTRACT["maintenance"]["check"]
        self.assertEqual(check["task"], CONTRACT["aws"]["run"], "priced at the Spark task's size")
        by_hand = maintenance.definitions([*TABLES, check["table"]], spark=spark)
        job = by_hand.resolve_job_def(maintenance.JOB)
        self.assertEqual(job.asset_layer.executable_asset_keys, {maintenance.maintenance_key(check["table"])})
        self.assertEqual({key: job.run_tags[key] for key in sensor.run_tags}, sensor.run_tags)
        result = dagster.materialize(defs.assets, raise_on_error=False,
                                     selection=[maintenance.maintenance_key(table) for table in TABLES])
        self.assertFalse(result.success, "a table that did not finish fails the run")
        self.assertEqual(calls, [TABLES])
        self.assertEqual([event.asset_key for event in result.get_asset_materialization_events()],
                         [maintenance.maintenance_key(TABLES[0])], "the finished table is recorded")


if __name__ == "__main__":
    unittest.main()
