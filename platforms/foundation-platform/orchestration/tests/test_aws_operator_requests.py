"""The console's run-now requests start the lane's job once, with the job's own tags (operator_requests.py, W130d)."""

import datetime
import json
import unittest


try:
    import dagster
    from dagster import RunRequest, SkipReason, build_sensor_context, define_asset_job
except ImportError:  # The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
    dagster = None

if dagster is not None:
    from foundation_dagster import operator_requests  # noqa: E402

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
        runs, skipped = operator_requests.decide([row("r1", "rt_molit_collect", LATER)], jobs("rt_molit_collect_job"), NOW, {})
        self.assertEqual(skipped, [])
        [run] = runs
        self.assertEqual((run.run_key, run.job_name), ("r1", "rt_molit_collect_job"))
        self.assertEqual(run.tags, {operator_requests.REQUEST_TAG: "r1",
                                    operator_requests.ACTOR_TAG: "00000000-0000-0000-0000-000000000001"})

    def test_an_expired_request_or_a_job_not_here_starts_nothing(self):
        runs, skipped = operator_requests.decide([row("r1", "rt_molit_collect", EARLIER), row("r2", "host_only", LATER)],
                                                 jobs("rt_molit_collect_job"), NOW, {})
        self.assertEqual(runs, [])
        self.assertEqual(len(skipped), 2)

    def test_a_job_of_tables_cut_into_sido_runs_them_all_in_one_run_or_each_once(self):
        # collect_lane.in_one_run: a lane it names builds every 시도 in the one run its tags ask for.
        parts = dagster.StaticPartitionsDefinition(["11", "28"])
        asked = [[(run.run_key, run.partition_key, run.tags.get("range")) for run in operator_requests.decide(
            [row("r1", "gold_x_versions_build", LATER)], jobs("gold_x_versions_build_job", partitions_def=parts), NOW,
            whole)[0]] for whole in ({}, {"gold_x_versions_build": {"range": "all"}})]
        self.assertEqual(asked, [[("r1:11", "11", None), ("r1:28", "28", None)], [("r1", None, "all")]])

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
        [sensor] = operator_requests.sensors(jobs, PLATFORM, {})
        self.assertEqual(sorted(target.job_name for target in sensor.targets), ["a_job"])


if __name__ == "__main__":
    unittest.main()
