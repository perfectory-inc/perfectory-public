"""The console's run-now requests start the lane's job once, with the job's own tags (operator_requests.py, W130d)."""

import datetime
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "dagster" / "aws"))

try:
    import dagster
    from dagster import RunRequest, SkipReason, build_sensor_context, define_asset_job
except ImportError:  # The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
    dagster = None

if dagster is not None:
    import operator_requests  # noqa: E402

NOW = datetime.datetime(2026, 12, 11, 9, 0, tzinfo=datetime.UTC)
LATER = NOW + datetime.timedelta(minutes=5)
EARLIER = NOW - datetime.timedelta(minutes=1)
PLATFORM = {"dagster": {"automation": {"paused": False}}, "checks": {"code_changed": {}}}


def jobs(*names, partitions_def=None):
    return {name: define_asset_job(name, selection=["some_asset"], partitions_def=partitions_def) for name in names}


def row(request, job_id, expires_at):
    return (request, job_id, "00000000-0000-0000-0000-000000000001", NOW - datetime.timedelta(minutes=2), expires_at)


@unittest.skipIf(dagster is None, "dagster is not installed")
class RunNowRequests(unittest.TestCase):
    def test_a_live_request_runs_its_lane_job_keyed_by_the_request_with_only_the_request_s_tags(self):
        runs, skipped = operator_requests.decide([row("r1", "rt_molit_collect", LATER)], jobs("rt_molit_collect_job"), NOW)
        self.assertEqual(skipped, [])
        [run] = runs
        self.assertEqual((run.run_key, run.job_name), ("r1", "rt_molit_collect_job"))
        self.assertEqual(run.tags, {operator_requests.REQUEST_TAG: "r1",
                                    operator_requests.ACTOR_TAG: "00000000-0000-0000-0000-000000000001"})

    def test_an_expired_request_or_a_job_not_here_starts_nothing(self):
        runs, skipped = operator_requests.decide([row("r1", "rt_molit_collect", EARLIER), row("r2", "host_only", LATER)],
                                                 jobs("rt_molit_collect_job"), NOW)
        self.assertEqual(runs, [])
        self.assertEqual(len(skipped), 2)

    def test_a_job_of_tables_cut_into_sido_runs_each_sido_once(self):
        # sido_partitions: a run is one 시도, so a run-now of such a lane asks one run a partition, each keyed once.
        parts = dagster.StaticPartitionsDefinition(["11", "28"])
        runs, _ = operator_requests.decide([row("r1", "gold_x_versions_build", LATER)],
                                           jobs("gold_x_versions_build_job", partitions_def=parts), NOW)
        self.assertEqual([(run.run_key, run.partition_key) for run in runs], [("r1:11", "11"), ("r1:28", "28")])

    def test_the_first_tick_starts_at_the_newest_request_and_the_next_reads_past_it(self):
        job = define_asset_job("rt_molit_collect_job", selection=["some_asset"])
        reads = []

        def read(cursor):
            reads.append(cursor)
            if cursor is None:
                return None, (NOW - datetime.timedelta(hours=1), "old")
            return [row("r1", "rt_molit_collect", LATER)], None

        sensor = operator_requests.run_now_sensor({job.name: job}, PLATFORM, read=read, now=lambda: NOW)
        context = build_sensor_context()
        self.assertIsInstance(sensor(context), SkipReason)
        self.assertEqual(json.loads(context.cursor)[1], "old")
        result = sensor(context)
        self.assertIsInstance(result[0], RunRequest)
        self.assertEqual(json.loads(context.cursor), [(NOW - datetime.timedelta(minutes=2)).isoformat(), "r1"])
        self.assertEqual(reads[1], (NOW - datetime.timedelta(hours=1), "old"))

    def test_only_lane_jobs_are_targets(self):
        jobs = [define_asset_job(name, selection=["some_asset"]) for name in ("a_job", "a_files_job", "a_inputs")]
        [sensor] = operator_requests.sensors(jobs, PLATFORM)
        self.assertEqual(sorted(target.job_name for target in sensor.targets), ["a_job"])


if __name__ == "__main__":
    unittest.main()
