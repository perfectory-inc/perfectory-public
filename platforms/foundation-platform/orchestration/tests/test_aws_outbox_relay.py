"""The catalog outbox is delivered on AWS by an asset downstream of the collectors (root ADR-0636;
orchestration/dagster/aws/outbox.py, infra/aws/outbox.tf).

What failing this prevents (root ADR-0001): the AWS lanes' Bronze writes add orphan_candidate.displaced rows to RDS's
catalog.outbox_event, and on 2026-12-02 nothing there delivered them; and a relay with no object storage that marks a
manifest event published without writing the manifest.

The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
"""

import json
import os
import pathlib
import stat
import sys
import tempfile
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
AWS = PLATFORM / "orchestration" / "dagster" / "aws"
sys.path.insert(0, str(AWS))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import aws_stack  # noqa: E402
import collect_lane  # noqa: E402
import outbox  # noqa: E402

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

    def test_the_publisher_gets_no_object_storage_so_the_object_writing_events_stay_pending(self):
        env = outbox.environment("postgres://synthetic")
        self.assertEqual(env["FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER"], "none")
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
            with mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": str(program),
                                              "RELAY_RECORD": str(record)}), \
                    mock.patch.object(outbox, "database_url", lambda platform: "postgres://synthetic"):
                result = dagster.materialize(defs.assets, selection=[spec.key])
            self.assertTrue(result.success)
            seen = json.loads(record.read_text(encoding="utf-8"))
        self.assertEqual(seen["argv"], [outbox.COMMAND])
        self.assertEqual(seen["env"]["FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER"], "none")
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
        tick = {"delivered": 4, "retried": 0, "quarantined": 0, "pending": 2, "held": 7}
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
                with mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": str(program),
                                                  "RELAY_SUMMARY": json.dumps(summary)}), \
                        mock.patch.object(outbox, "database_url", lambda platform: "postgres://synthetic"):
                    result = dagster.materialize(defs.assets, selection=[key], instance=instance)
                self.assertTrue(result.success)
                [evaluation] = result.get_asset_check_evaluations()
                return evaluation

            first = tick(delivered=5, retried=0, quarantined=0, pending=3, held=1)
            self.assertTrue(first.passed)
            self.assertEqual(first.severity, dagster.AssetCheckSeverity.WARN)
            grown = tick(delivered=0, retried=2, quarantined=0, pending=6, held=1)
            self.assertFalse(grown.passed)
            self.assertEqual(grown.metadata["why"].value, "pending grew from 3 to 6")
            drained = tick(delivered=6, retried=0, quarantined=0, pending=0, held=1)
            self.assertTrue(drained.passed)
        latest = instance.get_latest_materialization_event(key)
        self.assertEqual(outbox.reported_summary(latest.asset_materialization.metadata)["delivered"], 6)


ORCHESTRATION = PLATFORM / "orchestration"
sys.path.insert(0, str(ORCHESTRATION / "dags"))
import job_specs  # noqa: E402

HOST_RELAY = "outbox_publish"
# The host services that write the host's foundation database: the API (a review's apply, a map edit).
HOST_WRITING_SERVICES = ("foundation-api",)


def compose_services(path):
    """The service names of a Compose file: the two-space keys under `services:`."""
    names, inside = [], False
    for line in path.read_text(encoding="utf-8").splitlines():
        if line and not line.startswith((" ", "#")):
            inside = line.rstrip() == "services:"
        elif inside and line.startswith("  ") and not line.startswith("   ") and line.rstrip().endswith(":"):
            names.append(line.strip()[:-1])
    return names


def host_producers(jobs, hosted, services):
    """What still writes the host's foundation database, so its outbox (root ADR-0636 §2, coordinator 2026-12-03):
    every job the host runs outside the operations group (a collector's Bronze write adds its
    orphan_candidate.displaced, a load or a Gold its catalog events) and the host services that write it."""
    return sorted([job["id"] for job in jobs["jobs"] if job["id"] in hosted and job["id"] != HOST_RELAY
                   and job.get("dagster_group") != "operations"]
                  + [service for service in services if service in HOST_WRITING_SERVICES])


class TheHostRelayStaysWhileTheHostDatabaseHasProducers(unittest.TestCase):
    """The host's outbox_publish relays the host's database, not the AWS one: switching it off while a producer
    still writes there would leave their events pending (ADR-0636 §2's removal condition)."""

    def test_the_host_relay_runs_while_any_producer_of_the_host_database_does(self):
        jobs = json.loads((ORCHESTRATION / "jobs.v1.json").read_text(encoding="utf-8"))
        hosted = job_specs.runs_on_host(jobs)
        producers = host_producers(jobs, hosted, compose_services(PLATFORM / "docker-compose.yml"))
        if producers:
            self.assertIn(HOST_RELAY, hosted, f"{HOST_RELAY} is off while {producers} still write the host database; "
                          "it goes with the last of them (root ADR-0636 §2)")

    def test_a_producer_is_a_host_data_job_or_a_writing_service_and_the_relay_is_not_one(self):
        jobs = {"jobs": [{"id": HOST_RELAY, "dagster_group": "operations"},
                         {"id": "synthetic_collect", "dagster_group": "collect"},
                         {"id": "synthetic_audit", "dagster_group": "operations"},
                         {"id": "synthetic_off", "dagster_group": "collect"}]}
        hosted = {HOST_RELAY, "synthetic_collect", "synthetic_audit"}
        self.assertEqual(host_producers(jobs, hosted, ["postgres", "foundation-api"]),
                         ["foundation-api", "synthetic_collect"])
        self.assertEqual(host_producers(jobs, {HOST_RELAY, "synthetic_audit"}, ["postgres"]), [])

    def test_the_compose_reader_names_the_services_only(self):
        with tempfile.TemporaryDirectory() as directory:
            compose = pathlib.Path(directory) / "compose.yml"
            compose.write_text("x-common: &c\n  image: a\nservices:\n  api:\n    image: a\n    environment:\n"
                               "      KEY: v\n  db:\n    image: b\nvolumes:\n  data:\n", encoding="utf-8")
            self.assertEqual(compose_services(compose), ["api", "db"])
        self.assertIn("foundation-api", compose_services(PLATFORM / "docker-compose.yml"))


if __name__ == "__main__":
    unittest.main()
