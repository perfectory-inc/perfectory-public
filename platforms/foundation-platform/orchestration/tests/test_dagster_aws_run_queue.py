"""One run of a lane at a time, however it was started, and every lane at once: each lane's op is in its own pool, the
AWS instance config gives a pool one slot and the queue no tag limit, and Dagster's own dequeue holds a lane's second
run (its sensor's, its job's, the asset graph's) while another lane's run starts. The queue's limit, beside every other
login to the database: test_dagster_aws_connection_budget.py.
"""

import os
import unittest
from unittest import mock

from test_dagster_aws_collectors import AWS, dagster, load, switched


INSTANCE_ENVIRONMENT = {name: "synthetic" for name in (
    "DAGSTER_PG_HOST", "DAGSTER_PG_DB", "DAGSTER_PG_USERNAME", "DAGSTER_PG_PASSWORD", "DAGSTER_RUN_TASK_ROLE_ARN",
    "DAGSTER_RUN_EXECUTION_ROLE_ARN", "DAGSTER_LOG_GROUP", "DAGSTER_PG_PASSWORD_SECRET",
    "DAGSTER_RUN_TASK_DEFINITION_PREFIX")} | {"DAGSTER_PG_PORT": "5432"}


def aws_instance():
    """deploy/dagster.yaml as Dagster loads it (2026-11-23: a section the host's Dagster
    refused restarted its daemon in a loop; a test that reads the file as text would not have seen it)."""
    from dagster._core.instance.config import dagster_instance_config

    with mock.patch.dict(os.environ, INSTANCE_ENVIRONMENT):
        config, _ = dagster_instance_config(str(AWS.parent / "deploy"), config_filename="dagster.yaml")
    return config


def aws_concurrency():
    """Its `concurrency` section."""
    return aws_instance()["concurrency"]


def dequeued(in_progress, queued, seen=True):
    """The labels of the queued runs Dagster's own dequeue (QueuedRunCoordinatorDaemon._get_runs_to_dequeue) starts,
    under deploy/dagster.yaml's concurrency, with the runs `in_progress` started. A run is (label, lane, how): how is
    "sensor" (the implicit asset job on the lane's assets, as the automation sensor, a backfill or the asset graph
    starts it), "files" (that job on the lane's files, as their automation starts it) or "job" (the lane's job, the
    attended start). `seen`: Dagster has seen a run of every lane before, so
    every lane's pool is there (what production is after each lane's first run)."""
    import warnings

    from dagster._core.remote_origin import RegisteredCodeLocationOrigin, RemoteJobOrigin, RemoteRepositoryOrigin
    from dagster._core.test_utils import instance_for_test
    from dagster._daemon.run_coordinator.queued_run_coordinator_daemon import QueuedRunCoordinatorDaemon

    module, collect_lane = load()
    platform = collect_lane.contract()
    declaration = collect_lane.lakekeeper_declaration()
    repository = module.defs.get_repository_def()
    origin = RemoteRepositoryOrigin(RegisteredCodeLocationOrigin("foundation-aws"), "__repository__")
    overrides = {"run_coordinator": {"module": "dagster._core.run_coordinator", "class": "QueuedRunCoordinator"},
                 "concurrency": aws_concurrency()}
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        with instance_for_test(overrides=overrides) as instance:
            def create(run, status):
                label, job_id, how = run
                lane = platform["collect"]["lanes"][job_id]
                if how == "job":
                    job, selection = repository.get_job(module.lane_job_name(job_id)), None
                elif how == "files":
                    job, selection = repository.get_implicit_global_asset_job_def(), {module.files_key(job_id)}
                else:
                    job = repository.get_implicit_global_asset_job_def()
                    selection = set(module.lane_keys(job_id, lane, declaration))
                # The lane's run tags, which its sensor and its job both carry; a run of
                # its files, the files' automation's.
                lane_tags = collect_lane.files_run_tags if how == "files" else collect_lane.run_tags
                tags = {**lane_tags(platform, job_id, lane), "test/label": label}
                instance.create_run_for_job(job, asset_selection=selection, status=status, tags=tags,
                                            remote_job_origin=RemoteJobOrigin(origin, job.name))

            if seen:
                # Every lane's pool as Dagster makes it the first time it sees a run of the lane (its default limit).
                for job_id, lane in platform["collect"]["lanes"].items():
                    instance.event_log_storage.initialize_concurrency_limit_to_default(collect_lane.pool(job_id, lane))
            for run in in_progress:
                create(run, dagster.DagsterRunStatus.STARTED)
            for run in queued:
                create(run, dagster.DagsterRunStatus.QUEUED)
            daemon = QueuedRunCoordinatorDaemon(interval_seconds=1)
            batch = daemon._get_runs_to_dequeue(instance, instance.get_concurrency_config(), fixed_iteration_time=None)
            return sorted(run.tags["test/label"] for run in batch)


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class OneRunOfALaneAtATime(unittest.TestCase):
    """2026-12-01/02: a hand-started Onbid catch-up redid the scheduled run, and a hand-started
    RTMS task ran beside the lane's first run, because the in-progress guard was the sensor's condition only."""

    RTMS, ONBID, COURT = "data_go_kr_rtms_collect", "onbid_public_auction_collect", "court_auction_collect"

    def test_the_instance_gives_each_pool_one_slot_for_a_whole_run_and_the_queue_no_tag_limit(self):
        concurrency = aws_concurrency()
        self.assertEqual(concurrency["pools"], {"granularity": "run", "default_limit": 1})
        self.assertEqual(set(concurrency["runs"]), {"max_concurrent_runs"})

    def test_a_queued_run_waits_out_a_code_server_that_is_being_replaced(self):
        # 2026-12-29: a taken Spot task left the code location without a server for three minutes.
        from dagster._core.run_coordinator import QueuedRunCoordinator

        asked = aws_instance()["run_coordinator"]["config"]
        queue = QueuedRunCoordinator(**asked).get_run_queue_config()
        self.assertGreaterEqual(queue.max_user_code_failure_retries * queue.user_code_failure_retry_delay, 2 * 180)

    def test_a_lane_s_second_run_waits_whatever_started_it_and_another_lane_s_run_starts(self):
        started = [("rtms backfill", self.RTMS, "sensor")]
        queued = [("rtms by its job", self.RTMS, "job"), ("rtms from the asset graph", self.RTMS, "sensor"),
                  ("court auction", self.COURT, "sensor")]
        self.assertEqual(dequeued(started, queued), ["court auction"])
        # And the other way round: the lane's job holds the lane against the sensor's run.
        self.assertEqual(dequeued([("rtms by its job", self.RTMS, "job")], [("rtms beat", self.RTMS, "sensor")]), [])

    def test_a_login_holds_every_lane_that_signs_in_with_it_and_a_service_key_holds_none(self):
        # data.go.kr limits each API on its own (addendum g) and Onbid
        # and RTMS ask none in common, so they run at once; the V-World login is one session of an account, so its
        # lanes take turns. Which key is a login is read from its slot's fields (collect.source_secret_fields).
        _, collect_lane = load()
        platform = collect_lane.contract()
        lanes = platform["collect"]["lanes"]
        self.assertEqual(collect_lane.pool(self.RTMS, lanes[self.RTMS], platform), self.RTMS)
        self.assertEqual(collect_lane.pool(self.ONBID, lanes[self.ONBID], platform), self.ONBID)
        self.assertEqual(dequeued([("rtms beat", self.RTMS, "sensor")], [("onbid beat", self.ONBID, "sensor")]),
                         ["onbid beat"])
        logins = {key for key in platform["collect"]["source_secrets"] if collect_lane.is_login(platform, key)}
        self.assertEqual(logins, {"VWORLD_LOGIN"})
        signed_in = sorted(job_id for job_id, lane in lanes.items() if "VWORLD_LOGIN" in lane.get("secrets", []))
        self.assertGreater(len(signed_in), 1)
        self.assertEqual({collect_lane.pool(job_id, lanes[job_id], platform) for job_id in signed_in},
                         {"key/VWORLD_LOGIN"})
        self.assertEqual(collect_lane.pool(self.COURT, lanes[self.COURT], platform), self.COURT)
        with self.assertRaises(ValueError):
            collect_lane.pool("two keys", {"secrets": ["A", "B"]}, platform)
        self.assertNotIn(collect_lane.PRIORITY_TAG, collect_lane.run_tags(platform, self.ONBID, lanes[self.ONBID]))

    def test_a_plan_of_the_pool_goes_before_the_next_file_of_a_backlog(self):
        # W123n: 196 runs of the V-World sweep's RAON archives, one per file, waited in its pool, and the lane's daily
        # plan queued behind them would have waited for all of them (about 18 hours). The files' runs are one below
        # the lane's own, so the plan waits for the file in progress at most.
        sweep = "vworld_dataset_sweep"
        backlog = [(f"file {n}", sweep, "files") for n in range(3)]
        self.assertEqual(dequeued([], [*backlog, ("daily plan", sweep, "sensor")]), ["daily plan"])
        self.assertEqual(dequeued([], backlog), ["file 0"], "with no plan waiting the files go one at a time")

    def test_two_queued_runs_of_one_lane_start_one(self):
        self.assertEqual(len(dequeued([], [("first", self.ONBID, "job"), ("second", self.ONBID, "sensor")])), 1)

    def test_a_pool_dagster_has_never_seen_holds_only_from_the_queue_s_next_pass(self):
        # Dagster's own behaviour, pinned (1.13.27 and upstream master, GlobalOpConcurrencyLimitsCounter reads the
        # pools it knows before it makes the new one): on the pass that first sees a lane, both of two queued runs
        # of it start. When this fails, Dagster holds a new pool at once and the note can go.
        self.assertEqual(len(dequeued([], [("first", self.ONBID, "job"), ("second", self.ONBID, "sensor")],
                                      seen=False)), 2)

    def test_runs_past_the_limit_wait_in_the_queue(self):
        _, collect_lane = load()
        platform = collect_lane.contract()
        # One lane of each pool, one more than fits: each run queued here is seconds of Dagster's dequeue.
        of_pool = {collect_lane.pool(job_id, lane, platform): job_id
                   for job_id, lane in switched(collect_lane, platform["collect"]["lanes"]).items()}
        limit = aws_concurrency()["runs"]["max_concurrent_runs"]
        lanes = sorted(of_pool.values())[:limit + 1]
        self.assertEqual(len(lanes), limit + 1)
        started = dequeued([], [(job_id, job_id, "job") for job_id in lanes])
        self.assertEqual(len(started), limit, "the next run waits")
        self.assertLessEqual(set(started), set(lanes))


if __name__ == "__main__":
    unittest.main()
