"""The catalog outbox is delivered on AWS by an asset downstream of the collectors
(orchestration/foundation_dagster/outbox.py, infra/aws/outbox.tf).

What failing this prevents: the AWS lanes' Bronze writes add orphan_candidate.displaced rows to RDS's
catalog.outbox_event, and on 2026-12-02 nothing there delivered them; and a relay that writes objects beside the tile
release, the runtime manifest's one writer.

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
from foundation_dagster import outbox  # noqa: E402

CONTRACT = collect_lane.contract()
COLLECTORS = [["collect", "synthetic_collector_a"], ["collect", "synthetic_collector_b"]]
# The publisher's stand-in: it writes its argv and the environment the relay gave it.
STAND_IN = """#!/usr/bin/env python3
import json, os, sys
with open(os.environ["RELAY_RECORD"], "w") as out:
    json.dump({"argv": sys.argv[1:], "env": {k: v for k, v in os.environ.items()
               if k.startswith("FOUNDATION_PLATFORM_") or k == "DATABASE_URL"}}, out)
"""


class TheRunReadsTheDatabaseAndNoObjectStorage(unittest.TestCase):
    def test_its_role_is_the_contracts_under_the_run_path_and_reads_the_database_role_only(self):
        tags = outbox.run_tags(CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertEqual(role, f"arn:aws:iam::{CONTRACT['account']['id']}:role{CONTRACT['ecs']['run_role_path']}"
                               f"{CONTRACT['tags']['project']}-{CONTRACT['outbox']['role']}")
        size = CONTRACT["collect"]["size_classes"][CONTRACT["outbox"]["size"]]
        self.assertEqual((tags["ecs/cpu"], tags["ecs/memory"]), (str(size["cpu"]), str(size["memory"])))
        self.assertEqual(tags[collect_lane.KIND_TAG], outbox.KIND)
        policy = aws_stack.statements("data.aws_iam_policy_document.outbox_relay")
        self.assertEqual({sid: (each["actions"], each["resources"]) for sid, each in policy.items()}, {
            "ReadTheDatabaseRole": (["secretsmanager:GetSecretValue"], ["${aws_secretsmanager_secret.foundation_runtime.arn}"])})
        self.assertIn("local.contract.outbox.role", aws_stack.references(aws_stack.body("aws_iam_role.outbox_relay")))
        self.assertIn("local.contract.ecs.run_role_path", aws_stack.references(aws_stack.body("aws_iam_role.outbox_relay")))

    def test_the_publisher_gets_no_object_storage_so_it_writes_no_object(self):
        env = outbox.environment("postgres://synthetic")
        self.assertFalse([name for name in env if "R2" in name or "LAKEHOUSE" in name or "TILE" in name])


@unittest.skipIf(dagster is None, "dagster is not installed")
class TheRelayIsAnAssetAfterTheCollectors(unittest.TestCase):
    def test_it_follows_every_collector_by_the_given_condition_and_runs_the_publisher_through_pipes(self):
        condition = dagster.AutomationCondition.eager()
        keys = [dagster.AssetKey(path) for path in COLLECTORS]
        defs = outbox.definitions(keys, condition, CONTRACT)
        [spec] = [spec for spec in defs.resolve_all_asset_specs() if spec.key.path[0] == "outbox"]
        self.assertEqual(sorted(dep.asset_key for dep in spec.deps), sorted(keys))
        self.assertEqual(spec.automation_condition, condition)
        [sensor] = defs.sensors
        self.assertEqual(sensor.run_tags, outbox.run_tags(CONTRACT))
        with tempfile.TemporaryDirectory() as directory:
            program = pathlib.Path(directory) / "publisher"
            program.write_text(STAND_IN, encoding="utf-8")
            program.chmod(program.stat().st_mode | stat.S_IEXEC)
            record = pathlib.Path(directory) / "record.json"
            with fake_boto3(), \
                    mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": str(program),
                                                 "RELAY_RECORD": str(record)}), \
                    mock.patch.object(outbox.collect_lane, "database_url", lambda *_: "postgres://synthetic"):
                result = dagster.materialize(defs.assets, selection=[spec.key])
            self.assertTrue(result.success)
            seen = json.loads(record.read_text(encoding="utf-8"))
        self.assertEqual(seen["argv"], [outbox.COMMAND])
        self.assertNotIn("FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER", seen["env"])
        self.assertEqual(seen["env"]["DATABASE_URL"], "postgres://synthetic")
        self.assertEqual([event.asset_key for event in result.get_asset_materialization_events()], [spec.key])


# The publisher's stand-in that reports its tick through Pipes, as foundation_publisher_core::pipes::outcome does.
REPORTING_STAND_IN = """#!/usr/bin/env python3
import json, os
from dagster_pipes import open_dagster_pipes
with open_dagster_pipes() as pipes:
    summary = json.loads(os.environ["RELAY_SUMMARY"])
    pipes.report_asset_materialization(metadata={
        "outcome": {"raw_value": "changed" if summary["delivered"] else "unchanged", "type": "text"},
        "summary": {"raw_value": summary, "type": "json"}})
"""


class TheRunSaysWhatItLeft(unittest.TestCase):
    """The relay's counts go into its materialization and a warning when the outbox got worse (coordinator
    2026-12-03, W123f): a quarantined row, or more pending than the run before left."""

    def test_a_quarantined_row_or_a_growing_backlog_warns_and_a_draining_one_passes(self):
        tick = {"delivered": 4, "retried": 0, "quarantined": 0, "pending": 2}
        self.assertEqual(outbox.drains(tick, None), (True, "pending 2"))
        self.assertTrue(outbox.drains(tick, 9)[0])
        self.assertEqual(outbox.drains(tick, 2), (True, "pending 2, was 2"))
        self.assertEqual(outbox.drains({**tick, "pending": 3}, 2), (False, "pending grew from 2 to 3"))
        self.assertFalse(outbox.drains({**tick, "quarantined": 1}, None)[0])
        # A command that reported nothing is not a drained outbox.
        self.assertFalse(outbox.drains(None, 2)[0])
        self.assertFalse(outbox.drains({"delivered": 1}, None)[0])

    @unittest.skipIf(dagster is None, "dagster is installed in CI")
    def test_the_check_compares_each_run_with_the_one_before(self):
        defs = outbox.definitions([dagster.AssetKey(path) for path in COLLECTORS],
                                  dagster.AutomationCondition.eager(), CONTRACT)
        key = dagster.AssetKey(["outbox", "catalog"])
        instance = dagster.DagsterInstance.ephemeral()
        with tempfile.TemporaryDirectory() as directory:
            program = pathlib.Path(directory) / "publisher"
            program.write_text(REPORTING_STAND_IN, encoding="utf-8")
            program.chmod(program.stat().st_mode | stat.S_IEXEC)

            def tick(**summary):
                with fake_boto3(), \
                        mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": str(program),
                                                     "RELAY_SUMMARY": json.dumps(summary)}), \
                        mock.patch.object(outbox.collect_lane, "database_url", lambda *_: "postgres://synthetic"):
                    result = dagster.materialize(defs.assets, selection=[key], instance=instance)
                self.assertTrue(result.success)
                [evaluation] = [each for each in result.get_asset_check_evaluations() if each.check_name == outbox.CHECK]
                [delivered] = [each for each in result.get_asset_check_evaluations()
                               if each.check_name == outbox.DELIVERED]
                # The command reported no ledger: every collected source is named, none passes unread.
                self.assertFalse(delivered.passed)
                self.assertEqual(delivered.severity, dagster.AssetCheckSeverity.WARN)
                return evaluation

            first = tick(delivered=5, retried=0, quarantined=0, pending=3)
            self.assertTrue(first.passed)
            self.assertEqual(first.severity, dagster.AssetCheckSeverity.WARN)
            grown = tick(delivered=0, retried=2, quarantined=0, pending=6)
            self.assertFalse(grown.passed)
            self.assertEqual(grown.metadata["why"].value, "pending grew from 3 to 6")
            drained = tick(delivered=6, retried=0, quarantined=0, pending=0)
            self.assertTrue(drained.passed)
        latest = instance.get_latest_materialization_event(key)
        self.assertEqual(outbox.reported_summary(latest.asset_materialization.metadata)["delivered"], 6)


class ASourceThatStoppedDeliveringIsNamed(unittest.TestCase):
    def endpoint(self, slug, release):
        return {"bronze": {"source_slug": slug}, "expected_cadence": release and {"release": release}}

    def test_one_never_delivered_or_past_its_release_is_named_and_one_not_collected_is_not(self):
        endpoints = [self.endpoint(*each) for each in (
            ("fresh", "daily"), ("late", "daily"), ("this_month", "monthly"), ("last_month", "monthly"),
            ("old_but_irregular", "irregular"), ("never", "irregular"), ("not_collected", None))]
        since = {"fresh": 0, "late": 11, "this_month": 45, "last_month": 46, "old_but_irregular": 300}
        self.assertEqual(outbox.silent_sources(since, endpoints), ["last_month", "late", "never"])

    def test_every_release_of_the_catalog_has_its_bound(self):
        endpoints = json.loads(outbox.ENDPOINTS.read_text(encoding="utf-8"))["endpoints"]
        collected = {each["bronze"]["source_slug"] for each in endpoints if each.get("expected_cadence")}
        self.assertEqual(outbox.silent_sources({}), sorted(collected))
        self.assertEqual(outbox.silent_sources(dict.fromkeys(collected, 0)), [])


if __name__ == "__main__":
    unittest.main()
