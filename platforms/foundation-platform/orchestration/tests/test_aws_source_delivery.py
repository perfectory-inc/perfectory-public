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
    if "SUMMARY" in os.environ:
        pipes.report_asset_materialization(metadata={
            "outcome": {"raw_value": "unchanged", "type": "text"},
            "summary": {"raw_value": json.loads(os.environ["SUMMARY"]), "type": "json"}})
"""
VENDED = {"account_id": "synthetic-account", "bucket": "synthetic-bucket", **{role: {
    "access_key_id": f"{role}-id", "secret_access_key": f"{role}-key", "session_token": f"{role}-session"}
    for role in ("reader", "writer")}}


class TheRunReadsTheDatabaseAndBronze(unittest.TestCase):
    def test_its_role_is_the_contracts_under_the_run_path_and_reads_the_database_role_and_bronze_only(self):
        tags = source_delivery.run_tags(CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertEqual(role, f"arn:aws:iam::{CONTRACT['account']['id']}:role{CONTRACT['ecs']['run_role_path']}"
                               f"{CONTRACT['tags']['project']}-{CONTRACT['source_delivery']['role']}")
        size = CONTRACT["collect"]["size_classes"][CONTRACT["source_delivery"]["size"]]
        self.assertEqual((tags["ecs/cpu"], tags["ecs/memory"]), (str(size["cpu"]), str(size["memory"])))
        self.assertEqual(tags[collect_lane.KIND_TAG], source_delivery.KIND)
        policy = aws_stack.statements("data.aws_iam_policy_document.source_delivery")
        self.assertEqual({sid: (each["actions"], each["resources"]) for sid, each in policy.items()}, {
            "ReadTheDatabaseRole": (["secretsmanager:GetSecretValue"], ["${aws_secretsmanager_secret.foundation_runtime.arn}"]),
            "AskTheVendorForTheBronzeReader": (["lambda:InvokeFunction"], ["${aws_lambda_alias.source_delivery.arn}"])})
        lanes = " ".join(aws_stack.body("local.vendor_lanes").split())
        bronze = '[jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.bronze.prefix]'
        self.assertIn(f"(local.contract.source_delivery.vend_alias) = {{ write_prefixes = {bronze} read_prefixes = {bronze} }}",
                      lanes)
        self.assertIn("local.contract.source_delivery.role", aws_stack.references(aws_stack.body("aws_iam_role.source_delivery")))
        self.assertIn("local.contract.ecs.run_role_path", aws_stack.references(aws_stack.body("aws_iam_role.source_delivery")))

    def test_the_publisher_reads_with_one_pair_and_writes_with_another_and_renews_each_by_its_own_command(self):
        env = source_delivery.environment("postgres://synthetic", VENDED, "renew the reader", "renew the writer")
        self.assertEqual(env[collect_lane.env_name("R2_LAKEHOUSE_BUCKET")], VENDED["bucket"])
        self.assertEqual([env[collect_lane.env_name(f"LAKEHOUSE_{role}_ACCESS_KEY_ID")] for role in ("READER", "WRITER")],
                         ["reader-id", "writer-id"])
        self.assertEqual([env[name] for name in (collect_lane.READER_CREDENTIAL_PROCESS_ENV, collect_lane.CREDENTIAL_PROCESS_ENV)],
                         ["renew the reader", "renew the writer"])
        self.assertFalse([name for name in env if "TILE" in name])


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

    def judged(self, summary=None):
        """The stand-in's record and the checks of one run, whose command reports `summary`."""
        reported = {} if summary is None else {"SUMMARY": json.dumps(summary)}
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
                    mock.patch.object(source_delivery.collect_lane, "database_url", lambda *_: "postgres://synthetic"), \
                    mock.patch.object(source_delivery.collect_lane, "vended", lambda *_: VENDED):
                result = dagster.materialize(defs.assets, selection=[key])
            self.assertTrue(result.success)
            self.assertEqual([event.asset_key for event in result.get_asset_materialization_events()], [key])
            checks = {check.check_name: check for check in result.get_asset_check_evaluations()}
            self.assertEqual(set(checks), {source_delivery.CHECK, source_delivery.LEDGER_CHECK})
            self.assertEqual({check.severity for check in checks.values()}, {dagster.AssetCheckSeverity.WARN})
            return json.loads(record.read_text(encoding="utf-8")), checks

    def test_it_runs_the_publisher_and_warns_when_a_source_is_silent(self):
        from foundation_dagster import alerts

        collected = source_delivery.silent_sources({})
        seen, checks = self.judged({"days_since_delivery": dict.fromkeys(collected, 0), "unledgered": {}})
        self.assertEqual(seen["argv"], [source_delivery.COMMAND])
        self.assertNotIn("FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER", seen["env"])
        self.assertEqual(seen["env"]["DATABASE_URL"], "postgres://synthetic")
        self.assertTrue(all(check.passed for check in checks.values()))
        _, checks = self.judged({"days_since_delivery": dict.fromkeys(collected[1:], 0), "unledgered": {}})
        self.assertEqual([name for name, check in checks.items() if not check.passed], [source_delivery.CHECK])
        self.assertEqual(checks[source_delivery.CHECK].metadata[alerts.NAMES].value, collected[0])

    def test_it_warns_when_bronze_holds_a_file_the_ledger_does_not_name(self):
        from foundation_dagster import alerts

        _, checks = self.judged({"unledgered": {"synthetic_b": {"objects": 1}, "synthetic_a": {"objects": 2}}})
        check = checks[source_delivery.LEDGER_CHECK]
        self.assertFalse(check.passed)
        self.assertEqual(check.metadata[alerts.NAMES].value, "synthetic_a, synthetic_b")

    def test_a_command_that_reported_nothing_passes_neither_check(self):
        self.assertFalse(any(check.passed for check in self.judged()[1].values()))


class ASourceThatStoppedDeliveringIsNamed(unittest.TestCase):
    def test_one_never_delivered_or_past_its_release_is_named(self):
        releases = {"fresh": "daily", "late": "daily", "this_month": "monthly", "last_month": "monthly",
                    "old_but_irregular": "irregular", "never": "irregular"}
        since = {"fresh": 0, "late": 11, "this_month": 45, "last_month": 46, "old_but_irregular": 300}
        self.assertEqual(source_delivery.silent_sources(since, releases), ["last_month", "late", "never"])

    def test_every_source_we_receive_says_how_often_it_is_published(self):
        received = source_delivery.published()
        self.assertEqual(source_delivery.silent_sources({}), sorted(received))
        self.assertEqual(source_delivery.silent_sources(dict.fromkeys(received, 0)), [])

    def test_the_catalog_lists_every_source_we_receive_and_says_why_another_is_not_received(self):
        endpoints = json.loads((collect_lane.PLATFORM_ROOT / "contracts/public-source-endpoint-catalog.v1.json")
                               .read_text(encoding="utf-8"))["endpoints"]
        received = source_delivery.published()
        silent = {each["bronze"]["source_slug"] for each in endpoints
                  if not (each.get("collection_decision") or each.get("no_longer_received_ko"))}
        self.assertEqual(silent, set(received))


if __name__ == "__main__":
    unittest.main()
