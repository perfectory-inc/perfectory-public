"""Every table of the Lakekeeper catalog is maintained by Iceberg's own procedures, with the contract's values, in the
contract's order, with vended credentials only (root ADR-0632; orchestration/dagster/maintenance).

What failing this prevents (root ADR-0001): the state lakehouse-maintenance.contract.json was written against on
2026-08-30, 3,160 data files of 5 MB on average, snapshots never expired and orphan cleanup never run, growing again
in the Lakekeeper catalog, where nothing maintained a table; and an expiry that falls back to Iceberg's five-day default
because a table lacks the declared retention.

spark_maintenance.py runs here against a stand-in SparkSession that records each statement; definitions.py is loaded
with Dagster where it is installed (CI), and skipped elsewhere.
"""

import importlib.util
import json
import pathlib
import re
import sys
import tempfile
import types
import unittest

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
MAINTENANCE = PLATFORM / "orchestration" / "dagster" / "maintenance"
sys.path.insert(0, str(MAINTENANCE))
import runner  # noqa: E402

CONTRACT = runner.read(runner.MAINTENANCE_CONTRACT)
PLATFORM_CONTRACT = runner.read(runner.PLATFORM_CONTRACT)
TABLES = ["silver.synthetic_notice_attachment", "silver.synthetic_notice_detail"]
SLOT = {"client_id": "client", "client_secret": "not-a-real-secret", "token_uri": "https://idp.invalid/oauth2/token",
        "scope": "catalog/read", "catalog_uri": "https://catalog.invalid/catalog", "warehouse": "synthetic-warehouse"}


def spark_job(statements, answers):
    """spark_maintenance.py with pyspark stood in for: `statements` collects each SQL text, `answers` maps a text's
    prefix to the rows it returns, or to an exception it raises."""
    class Row(dict):
        def asDict(self):  # noqa: N802 - pyspark's name
            return dict(self)

    class Frame:
        def __init__(self, rows):
            self.rows = rows

        def collect(self):
            return [Row(row) for row in self.rows]

    class Session:
        sparkContext = types.SimpleNamespace(setLogLevel=lambda level: None)

        def sql(self, text):
            statements.append(text)
            for prefix, answer in answers.items():
                if text.startswith(prefix):
                    if isinstance(answer, Exception):
                        raise answer
                    return Frame(answer)
            return Frame([])

        def stop(self):
            pass

    class Builder:
        def appName(self, name):  # noqa: N802 - pyspark's name
            return self

        def getOrCreate(self):  # noqa: N802 - pyspark's name
            return Session()

    sql = types.ModuleType("pyspark.sql")
    sql.SparkSession = types.SimpleNamespace(builder=Builder())
    sys.modules["pyspark"] = types.ModuleType("pyspark")
    sys.modules["pyspark.sql"] = sql
    spec = importlib.util.spec_from_file_location("spark_maintenance", MAINTENANCE / "spark_maintenance.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class TheContractIsTheOneSource(unittest.TestCase):
    def test_the_table_properties_are_the_contracts_retention_and_target_size(self):
        properties = CONTRACT["aws"]["table_properties"]
        self.assertEqual(properties, {
            "history.expire.max-snapshot-age-ms": str(CONTRACT["snapshot_expiry"]["retain_days"] * 86_400_000),
            "history.expire.min-snapshots-to-keep": str(CONTRACT["snapshot_expiry"]["retain_last"]),
            "write.target-file-size-bytes": str(CONTRACT["compaction"]["target_file_bytes"]),
        })

    def test_the_steps_keep_the_contracts_order_and_the_job_knows_each(self):
        steps = CONTRACT["aws"]["steps"]
        self.assertEqual([step for step in steps if step in CONTRACT["order"]], CONTRACT["order"])
        self.assertLess(steps.index("month_end_tag"), steps.index("snapshot_expiry"), "the tag is made before expiry")
        self.assertEqual(set(steps), set(spark_job([], {}).STEPS))

    def test_the_image_is_the_pinned_stock_spark_with_the_contracts_iceberg_and_the_aws_locations_dagster(self):
        dockerfile = (PLATFORM / "orchestration" / "dagster" / "Dockerfile.maintenance").read_text(encoding="utf-8")
        pins = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))
        image = "apache/spark:3.5.10-scala2.12-java17-python3-ubuntu"
        self.assertIn(f"FROM {image}@{pins['container_images'][image]}\n", dockerfile)
        version = CONTRACT["aws"]["iceberg_version"]
        jars = re.findall(r"https://repo1\.maven\.org/maven2/org/apache/iceberg/[^/]+/([^/]+)/", dockerfile)
        self.assertEqual(jars, [version, version])
        self.assertEqual(len(re.findall(r"ADD --checksum=sha256:[0-9a-f]{64}", dockerfile)), 2)

        def pins_of(name):
            text = (PLATFORM / "orchestration" / "dagster" / name).read_text(encoding="utf-8")
            return {line.split("==")[0]: line for line in text.splitlines() if line.startswith("dagster")}

        self.assertEqual(pins_of("requirements-maintenance.in"),
                         {name: line for name, line in pins_of("requirements-aws.in").items() if name != "dagster-webserver"})


class ARunIsTheContractsPlanWithVendedCredentialsOnly(unittest.TestCase):
    def test_the_plan_carries_each_steps_values(self):
        plan = runner.plan(TABLES, CONTRACT)
        target = CONTRACT["compaction"]["target_file_bytes"]
        self.assertEqual(plan["compaction"]["min-file-size-bytes"],
                         str(int(target * CONTRACT["compaction"]["trigger_small_file_fraction"])))
        self.assertEqual(plan["compaction"]["min-input-files"], str(CONTRACT["compaction"]["trigger_small_file_count"]))
        self.assertEqual(set(plan["retention"]), {"history.expire.max-snapshot-age-ms", "history.expire.min-snapshots-to-keep"})
        self.assertEqual(plan["orphan_cleanup"]["safety_days"], CONTRACT["orphan_cleanup"]["safety_days"])
        floors = runner.plan(["silver.building_register_floors"], CONTRACT)
        self.assertEqual(floors["skip"]["silver.building_register_floors"], ["compaction"])

    def test_spark_reaches_storage_only_through_the_catalogs_vended_credentials(self):
        settings = runner.spark_settings(SLOT, CONTRACT, pathlib.Path("scratch"))
        self.assertIn("spark.sql.catalog.lk.header.X-Iceberg-Access-Delegation vended-credentials\n", settings)
        self.assertIn("spark.sql.catalog.lk.s3.delete-enabled true\n", settings)
        self.assertNotRegex(settings, r"(?i)access-key|secret-access|s3\.endpoint")

    def test_the_runs_carry_the_maintenance_role_under_the_run_path(self):
        tags = runner.run_tags(PLATFORM_CONTRACT, CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.startswith(f"arn:aws:iam::{PLATFORM_CONTRACT['account']['id']}:role"
                                        f"{PLATFORM_CONTRACT['ecs']['run_role_path']}"), role)
        self.assertTrue(role.endswith(PLATFORM_CONTRACT["maintenance"]["role"]))
        self.assertEqual(tags[runner.KIND_TAG], runner.KIND)

    def test_a_slot_without_its_client_is_refused(self):
        class Secrets:
            def get_secret_value(self, SecretId):  # noqa: N803 - boto3's name
                return {"SecretString": json.dumps({"client_id": "client"})}

        with self.assertRaises(RuntimeError):
            runner.catalog_slot(Secrets(), PLATFORM_CONTRACT, {"name": "synthetic-catalog"})

    def test_a_table_is_done_only_when_every_step_reported_and_passed(self):
        steps = CONTRACT["aws"]["steps"]
        lines = [f"{runner.STEP_LINE}{json.dumps({'table': TABLES[0], 'step': step, 'ok': True})}" for step in steps]
        lines += [f"{runner.STEP_LINE}{json.dumps({'table': TABLES[1], 'step': steps[0], 'ok': False})}"]
        with tempfile.TemporaryDirectory() as directory:
            script = pathlib.Path(directory) / "fake_spark.py"
            script.write_text("import pathlib, sys\n"
                              "assert pathlib.Path(sys.argv[-1]).name == 'plan.json'\n"
                              f"print({chr(10).join(lines)!r})\n", encoding="utf-8")
            outcome = runner.maintain(TABLES, SLOT, CONTRACT, lambda line: None, program=[sys.executable, str(script)])
        self.assertTrue(outcome[TABLES[0]][0])
        self.assertFalse(outcome[TABLES[1]][0])


class TheJobRunsOnlyIcebergsOwnProcedures(unittest.TestCase):
    def run_job(self, answers):
        statements = []
        module = spark_job(statements, answers)
        plan = runner.plan(TABLES, CONTRACT)
        with tempfile.TemporaryDirectory() as directory:
            path = pathlib.Path(directory) / "plan.json"
            path.write_text(json.dumps(plan), encoding="utf-8")
            code = module.main(str(path))
        return code, statements

    def held(self):
        return [{"key": key, "value": value} for key, value in CONTRACT["aws"]["table_properties"].items()]

    def test_each_table_gets_the_upstream_procedures_in_order(self):
        code, statements = self.run_job({"SELECT snapshot_id FROM": [{"snapshot_id": 99}], "SHOW TBLPROPERTIES": self.held()})
        self.assertEqual(code, 0)
        kinds = [re.match(r"(CALL lk\.system\.\w+|ALTER TABLE \S+ CREATE TAG|SELECT|SHOW TBLPROPERTIES)", text).group(1)
                 for text in statements]
        # A run in January also tags the year's end: one more CREATE TAG after the month's.
        once = [kind for index, kind in enumerate(kinds) if index == 0 or kind != kinds[index - 1]]
        per_table = ["CALL lk.system.rewrite_data_files", "CALL lk.system.rewrite_manifests", "SELECT",
                     f"ALTER TABLE lk.{TABLES[0]} CREATE TAG", "SHOW TBLPROPERTIES", "CALL lk.system.expire_snapshots",
                     "CALL lk.system.remove_orphan_files"]
        self.assertEqual(once[:7], per_table)
        self.assertEqual(len(once), 14)
        expiry = next(text for text in statements if "expire_snapshots" in text)
        self.assertNotIn("older_than", expiry, "expiry reads the table's own retention")
        self.assertIn("prefix_listing => true", next(text for text in statements if "remove_orphan_files" in text))

    def test_a_table_without_the_declared_retention_is_not_expired_and_the_next_table_still_runs(self):
        answers = {"SELECT snapshot_id FROM": [{"snapshot_id": 99}],
                   f"SHOW TBLPROPERTIES lk.{TABLES[0]}": [{"key": "history.expire.min-snapshots-to-keep", "value": "1"}],
                   f"SHOW TBLPROPERTIES lk.{TABLES[1]}": self.held()}
        code, statements = self.run_job(answers)
        self.assertEqual(code, 1)
        expired = [text for text in statements if "expire_snapshots" in text]
        self.assertEqual(len(expired), 1)
        self.assertIn(TABLES[1], expired[0])


@unittest.skipIf(dagster is None, "Dagster is not installed here; CI runs it")
class EveryDeclaredTableHasItsMaintenance(unittest.TestCase):
    def test_one_asset_per_table_after_its_table_and_one_sensor_with_the_runs_tags(self):
        spec = importlib.util.spec_from_file_location("maintenance_definitions", MAINTENANCE / "definitions.py")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        defs = module.definitions(declaration={"tables": TABLES})
        specs = {spec.key: spec for spec in defs.resolve_all_asset_specs() if spec.key.path[0] == "maintenance"}
        self.assertEqual(sorted(specs), sorted(module.maintenance_key(table) for table in TABLES))
        for table in TABLES:
            spec = specs[module.maintenance_key(table)]
            self.assertEqual([dep.asset_key for dep in spec.deps], [module.table_key(table)])
            self.assertIsNotNone(spec.automation_condition)
        [sensor] = defs.sensors
        self.assertEqual(sensor.run_tags, runner.run_tags(PLATFORM_CONTRACT, CONTRACT))


if __name__ == "__main__":
    unittest.main()
