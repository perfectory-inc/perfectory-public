"""Whether every source still delivers is judged on AWS by an asset downstream of the collectors
(orchestration/foundation_dagster/source_delivery.py, infra/aws/source-delivery.tf).

What failing this prevents: a provider that keeps answering "no file" or the same old file while its collector ends well
every day (2026-12-22), and nobody told.

The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
"""

import json
import os
import pathlib
import stat
import tempfile
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
AWS = PLATFORM / "orchestration" / "foundation_dagster"
import aws_stack  # noqa: E402
from fake_aws import fake_boto3  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import source_delivery  # noqa: E402

CONTRACT = collect_lane.contract()
COLLECTORS = [["collect", "synthetic_collector_a"], ["collect", "synthetic_collector_b"]]
# The publisher's stand-in: it writes its argv and environment, and reports its days through Pipes, as
# foundation_publisher_core::pipes::outcome does.
STAND_IN = """#!/usr/bin/env python3
import json, os, sys
from dagster_pipes import open_dagster_pipes
with open(os.environ["RUN_RECORD"], "w") as out:
    json.dump({"argv": sys.argv[1:], "env": {k: v for k, v in os.environ.items()
               if k.startswith("FOUNDATION_PLATFORM_") or k == "DATABASE_URL"}}, out)
with open_dagster_pipes() as pipes:
    if "DAYS" in os.environ:
        pipes.report_asset_materialization(metadata={
            "outcome": {"raw_value": "unchanged", "type": "text"},
            "summary": {"raw_value": {"days_since_delivery": json.loads(os.environ["DAYS"])}, "type": "json"}})
"""


class TheRunReadsTheDatabaseAndNoObjectStorage(unittest.TestCase):
    def test_its_role_is_the_contracts_under_the_run_path_and_reads_the_database_role_only(self):
        tags = source_delivery.run_tags(CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertEqual(role, f"arn:aws:iam::{CONTRACT['account']['id']}:role{CONTRACT['ecs']['run_role_path']}"
                               f"{CONTRACT['tags']['project']}-{CONTRACT['source_delivery']['role']}")
        size = CONTRACT["collect"]["size_classes"][CONTRACT["source_delivery"]["size"]]
        self.assertEqual((tags["ecs/cpu"], tags["ecs/memory"]), (str(size["cpu"]), str(size["memory"])))
        self.assertEqual(tags[collect_lane.KIND_TAG], source_delivery.KIND)
        policy = aws_stack.statements("data.aws_iam_policy_document.source_delivery")
        self.assertEqual({sid: (each["actions"], each["resources"]) for sid, each in policy.items()}, {
            "ReadTheDatabaseRole": (["secretsmanager:GetSecretValue"], ["${aws_secretsmanager_secret.foundation_runtime.arn}"])})
        self.assertIn("local.contract.source_delivery.role", aws_stack.references(aws_stack.body("aws_iam_role.source_delivery")))
        self.assertIn("local.contract.ecs.run_role_path", aws_stack.references(aws_stack.body("aws_iam_role.source_delivery")))

    def test_the_publisher_gets_no_object_storage_so_it_writes_no_object(self):
        env = source_delivery.environment("postgres://synthetic")
        self.assertFalse([name for name in env if "R2" in name or "LAKEHOUSE" in name or "TILE" in name])


@unittest.skipIf(dagster is None, "dagster is not installed")
class TheReadIsAnAssetAfterTheCollectors(unittest.TestCase):
    CONDITION = dagster and dagster.AutomationCondition.eager()
    KEYS = [dagster.AssetKey(path) for path in COLLECTORS] if dagster else []

    def test_it_follows_every_collector_by_the_given_condition_and_is_launched_by_hand_with_the_same_tags(self):
        defs = source_delivery.definitions(self.KEYS, self.CONDITION, CONTRACT)
        [spec] = [spec for spec in defs.resolve_all_asset_specs() if spec.key.path == list(source_delivery.ASSET)]
        self.assertEqual(sorted(dep.asset_key for dep in spec.deps), sorted(self.KEYS))
        self.assertEqual(spec.automation_condition, self.CONDITION)
        [sensor], [job] = defs.sensors, defs.jobs
        self.assertEqual(sensor.run_tags, source_delivery.run_tags(CONTRACT))
        self.assertEqual((job.name, job.run_tags), (source_delivery.JOB, source_delivery.run_tags(CONTRACT)))

    def judged(self, **reported):
        """The stand-in's record and the check of one run, whose command reports `reported`."""
        defs = source_delivery.definitions(self.KEYS, self.CONDITION, CONTRACT)
        key = dagster.AssetKey(source_delivery.ASSET)
        with tempfile.TemporaryDirectory() as directory:
            program = pathlib.Path(directory) / "publisher"
            program.write_text(STAND_IN, encoding="utf-8")
            program.chmod(program.stat().st_mode | stat.S_IEXEC)
            record = pathlib.Path(directory) / "record.json"
            with fake_boto3(), \
                    mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": str(program),
                                                 "RUN_RECORD": str(record), **reported}), \
                    mock.patch.object(source_delivery.collect_lane, "database_url", lambda *_: "postgres://synthetic"):
                result = dagster.materialize(defs.assets, selection=[key])
            self.assertTrue(result.success)
            self.assertEqual([event.asset_key for event in result.get_asset_materialization_events()], [key])
            [check] = result.get_asset_check_evaluations()
            self.assertEqual((check.check_name, check.severity), (source_delivery.CHECK, dagster.AssetCheckSeverity.WARN))
            return json.loads(record.read_text(encoding="utf-8")), check

    def test_it_runs_the_publisher_with_the_database_alone_and_warns_when_a_source_is_silent(self):
        from foundation_dagster import alerts

        collected = source_delivery.silent_sources({})
        seen, check = self.judged(DAYS=json.dumps(dict.fromkeys(collected, 0)))
        self.assertEqual(seen["argv"], [source_delivery.COMMAND])
        self.assertNotIn("FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER", seen["env"])
        self.assertEqual(seen["env"]["DATABASE_URL"], "postgres://synthetic")
        self.assertTrue(check.passed)
        _, check = self.judged(DAYS=json.dumps(dict.fromkeys(collected[1:], 0)))
        self.assertFalse(check.passed)
        self.assertEqual(check.metadata[alerts.NAMES].value, collected[0])

    def test_a_command_that_reported_nothing_passes_no_source(self):
        self.assertFalse(self.judged()[1].passed)


class ASourceThatStoppedDeliveringIsNamed(unittest.TestCase):
    def endpoint(self, slug, release):
        return {"bronze": {"source_slug": slug}, "expected_cadence": release and {"release": release}}

    def test_one_never_delivered_or_past_its_release_is_named_and_one_not_collected_is_not(self):
        endpoints = [self.endpoint(*each) for each in (
            ("fresh", "daily"), ("late", "daily"), ("this_month", "monthly"), ("last_month", "monthly"),
            ("old_but_irregular", "irregular"), ("never", "irregular"), ("not_collected", None))]
        since = {"fresh": 0, "late": 11, "this_month": 45, "last_month": 46, "old_but_irregular": 300}
        self.assertEqual(source_delivery.silent_sources(since, endpoints), ["last_month", "late", "never"])

    def test_every_release_of_the_catalog_has_its_bound(self):
        endpoints = json.loads(source_delivery.ENDPOINTS.read_text(encoding="utf-8"))["endpoints"]
        collected = {each["bronze"]["source_slug"] for each in endpoints if each.get("expected_cadence")}
        self.assertEqual(source_delivery.silent_sources({}), sorted(collected))
        self.assertEqual(source_delivery.silent_sources(dict.fromkeys(collected, 0)), [])


if __name__ == "__main__":
    unittest.main()
