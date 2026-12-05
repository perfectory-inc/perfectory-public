"""The maintenance job keeps the input snapshots a versions build recorded, and only those (root ADR-0624 P4, revision
2026-12-05; W129).

On the Lakekeeper catalog a lane may only read its inputs, so the build records its pins in its own commit
(`foundation.source-iceberg-snapshots`) and the maintenance job, which expires the inputs, tags them first
(orchestration/dagster/maintenance/spark_maintenance.py `input_pins`). This runs that step and Iceberg's own expiry
against the pinned runtime: the snapshot a consumer's base commit records survives, one no commit records goes, and
an input tag of a consumer that no longer records it is dropped. A real local Iceberg catalog named as the job's; no
R2. PNUs are synthetic.
"""
import importlib.util
import json
import os
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path

PROGRAM = Path(__file__).resolve().parents[4] / "orchestration" / "dagster" / "maintenance" / "spark_maintenance.py"
INPUT = "silver.synthetic_input"
CONSUMER = "gold.synthetic_versions"
GONE = "gold.synthetic_retired"


def program():
    spec = importlib.util.spec_from_file_location("spark_maintenance", PROGRAM)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@unittest.skipUnless(os.getenv("RUN_ICEBERG_TESTS") == "1", "requires the pinned Iceberg runtime")
class InputPinsIceberg(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from pyspark.sql import SparkSession

        cls.job = program()
        cls.directory = tempfile.TemporaryDirectory()
        catalog = cls.job.CATALOG
        cls.spark = (SparkSession.builder.master("local[2]").appName("input-pins")
            .config("spark.sql.extensions", "org.apache.iceberg.spark.extensions.IcebergSparkSessionExtensions")
            .config(f"spark.sql.catalog.{catalog}", "org.apache.iceberg.spark.SparkCatalog")
            .config(f"spark.sql.catalog.{catalog}.type", "hadoop")
            .config(f"spark.sql.catalog.{catalog}.warehouse", cls.directory.name)
            .config("spark.sql.shuffle.partitions", "2")
            .getOrCreate())
        cls.spark.sparkContext.setLogLevel("ERROR")
        for namespace in ("silver", "gold"):
            cls.spark.sql(f"CREATE NAMESPACE IF NOT EXISTS {catalog}.{namespace}")
        for table in (INPUT, CONSUMER):
            cls.spark.sql(f"CREATE TABLE {cls.job.quoted(table)} (pnu STRING, row_digest STRING) USING iceberg")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()
        cls.directory.cleanup()

    def commit(self, table, digest, **summary):
        writer = self.spark.createDataFrame([("9999900000100000001", digest)], "pnu STRING, row_digest STRING") \
            .writeTo(self.job.quoted(table))
        for key, value in summary.items():
            writer = writer.option(f"snapshot-property.{key}", value)
        writer.append()
        return int(self.spark.sql(f"SELECT snapshot_id FROM {self.job.quoted(table)}.refs WHERE name = 'main'").first()[0])

    def snapshots(self):
        return {int(row.snapshot_id) for row in self.spark.sql(f"SELECT snapshot_id FROM {self.job.quoted(INPUT)}.snapshots").collect()}

    def tags(self):
        return {row.name: int(row.snapshot_id) for row in
                self.spark.sql(f"SELECT name, snapshot_id FROM {self.job.quoted(INPUT)}.refs WHERE type = 'TAG'").collect()}

    def built(self, version_seq, pinned):
        """A consumer commit as a versions build writes it: the version sequence and its input pins."""
        return self.commit(CONSUMER, f"v{version_seq}", **{
            self.job.VERSION_SEQ_PROPERTY: str(version_seq),
            self.job.SOURCE_SNAPSHOTS_PROPERTY: json.dumps({INPUT: str(pinned)})})

    def test_a_recorded_pin_survives_expiry_and_an_unrecorded_snapshot_goes(self):
        job, now = self.job, datetime.now(timezone.utc)
        first = self.commit(INPUT, "a")
        second = self.commit(INPUT, "b")
        self.built(1, first)
        # A compaction after the build records no version sequence: the base is still the build.
        self.commit(CONSUMER, "compacted")
        # An input tag a retired consumer left behind.
        stale = job.INPUT_TAG_PREFIX + GONE.replace(".", "-")
        self.spark.sql(f"ALTER TABLE {job.quoted(INPUT)} CREATE TAG `{stale}` AS OF VERSION {second}")
        head = self.commit(INPUT, "c")

        plan = {"pins": {INPUT: [CONSUMER, GONE]}}
        self.spark.sql(f"CREATE TABLE {job.quoted(GONE)} (pnu STRING, row_digest STRING) USING iceberg")
        done = job.input_pins(self.spark, INPUT, plan, now)
        kept = job.INPUT_TAG_PREFIX + CONSUMER.replace(".", "-")
        self.assertEqual(self.tags(), {kept: first}, "the recorded pin is not tagged, or a stale input tag stayed")
        self.assertIn({"tag": stale, "dropped": True}, done)

        self.spark.sql(f"CALL {job.CATALOG}.system.expire_snapshots(table => '{INPUT}', "
                       "older_than => TIMESTAMP '2999-01-01 00:00:00.000', retain_last => 1)").collect()
        self.assertEqual(self.snapshots(), {first, head}, "the pinned snapshot went, or an unpinned one stayed")

        # The consumer's next build records the head: the tag moves, and the old pin goes at the next expiry.
        self.built(2, head)
        job.input_pins(self.spark, INPUT, plan, now)
        self.assertEqual(self.tags(), {kept: head})
        self.spark.sql(f"CALL {job.CATALOG}.system.expire_snapshots(table => '{INPUT}', "
                       "older_than => TIMESTAMP '2999-01-01 00:00:00.000', retain_last => 1)").collect()
        self.assertEqual(self.snapshots(), {head})


if __name__ == "__main__":
    unittest.main()
