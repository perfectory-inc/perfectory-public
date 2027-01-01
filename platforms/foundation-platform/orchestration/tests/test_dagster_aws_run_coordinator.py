"""Every run that enters the queue gets its job's tags and its task's size (foundation_dagster/run_coordinator.py)."""

import json
import pathlib
import re
import types
import unittest

from test_dagster_aws_collectors import AWS, dagster
from test_dagster_aws_run_queue import aws_instance

from foundation_dagster import run_sizes

LANE = {run_sizes.LANE_TAG: "a_lane", run_sizes.KIND_TAG: "silver",
        "ecs/task_overrides": json.dumps({"taskRoleArn": "arn:of-the-lane"})}
PRICE = {"vcpu_hour_usd": 0.04, "gb_hour_usd": 0.01}
SMALL = {"cpu": 256, "memory": 1024, "ephemeral_storage_gib": 21}
LARGE = {"cpu": 4096, "memory": 16384, "ephemeral_storage_gib": 50}


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryRunThatEntersTheQueue(unittest.TestCase):
    def setUp(self):
        from foundation_dagster.run_coordinator import LaneRunCoordinator

        entered = dagster.DagsterInstance.ephemeral()
        self.instance = entered.__enter__()
        self.addCleanup(entered.__exit__, None, None, None)
        self.queue = LaneRunCoordinator(price=PRICE)
        self.queue.register_instance(self.instance)
        self.job_tags = {"a_job": LANE}

    def run_of(self, job="a_job", status=None, **tags):
        from dagster._core.remote_origin import RegisteredCodeLocationOrigin, RemoteJobOrigin, RemoteRepositoryOrigin

        @dagster.job(name=job)
        def made():
            pass

        origin = RemoteRepositoryOrigin(RegisteredCodeLocationOrigin("foundation-aws"), "__repository__")
        return self.instance.create_run_for_job(made, tags=tags, status=status or dagster.DagsterRunStatus.NOT_STARTED,
                                                remote_job_origin=RemoteJobOrigin(origin, job))

    def ended(self, size, job="a_job", **tags):
        """A run of the lane that had `size` and ended."""
        return self.run_of(job, dagster.DagsterRunStatus.FAILURE, **{**self.job_tags[job], **run_sizes.own_tags(size), **tags})

    def submitted(self, run):
        """The run as the queue holds it once it was submitted, in a workspace whose jobs carry `job_tags`."""
        from dagster._core.run_coordinator import SubmitRunContext

        workspace = types.SimpleNamespace(get_full_job=lambda job: types.SimpleNamespace(run_tags=self.job_tags[job.job_name]))
        return self.queue.submit_run(SubmitRunContext(run, workspace))

    def size(self, run):
        return run_sizes.own_size(self.submitted(run).tags)

    def test_a_run_its_job_s_condition_asked_for_gets_the_lane_s_role_and_the_first_size(self):
        run = self.submitted(self.run_of())
        self.assertEqual(run.status, dagster.DagsterRunStatus.QUEUED)
        self.assertEqual({**LANE, **run_sizes.own_tags(run_sizes.FIRST)}.items() - run.tags.items(), set())
        self.assertNotIn("dagster/max_runtime", run.tags)

    def test_what_the_request_said_itself_stays(self):
        self.assertEqual(self.submitted(self.run_of(**{run_sizes.KIND_TAG: "told"})).tags[run_sizes.KIND_TAG], "told")

    def test_it_has_the_size_of_the_lane_s_run_before_it_however_that_one_ended(self):
        self.ended(LARGE)
        self.ended(SMALL)
        self.assertEqual(self.size(self.run_of()), SMALL)
        self.ended(LARGE, **{run_sizes.LANE_TAG: "another_lane"})
        self.assertEqual(self.size(self.run_of()), SMALL)

    def test_a_job_follows_its_own_runs_once_it_has_some_and_its_lane_s_before(self):
        self.job_tags["a_step"] = LANE
        self.ended(SMALL)
        self.assertEqual(self.size(self.run_of("a_step")), SMALL)
        self.ended(LARGE, "a_step")
        self.ended(SMALL)
        self.assertEqual(self.size(self.run_of("a_step")), LARGE)

    def test_a_retry_of_a_run_that_was_short_has_twice_that_and_so_has_the_next_run(self):
        short = self.ended(run_sizes.FIRST, **{run_sizes.SHORT_TAG: run_sizes.MEMORY})
        # Dagster's retry copies the tags of the run it retries (create_reexecuted_run use_parent_run_tags).
        retry = self.submitted(self.run_of(**short.tags))
        twice = {"cpu": 2048, "memory": 12288, "ephemeral_storage_gib": 21}
        self.assertEqual((run_sizes.own_size(retry.tags), retry.tags[run_sizes.SHORT_TAG]), (twice, ""))
        self.assertEqual(self.size(self.run_of()), twice, "it was short of nothing")

    def test_a_size_a_person_gives_a_run_is_its_own_and_the_next_one_s(self):
        self.ended(LARGE)
        self.assertEqual(self.size(self.run_of(**run_sizes.own_tags(SMALL))), SMALL)
        self.assertEqual(self.size(self.run_of()), SMALL)

    def test_the_task_it_starts_follows_such_tasks_and_grows_by_what_they_were_short_of(self):
        self.job_tags["a_job"] = {**LANE, run_sizes.STARTS_TASK_TAG: "true"}
        self.assertEqual(run_sizes.task_size(self.submitted(self.run_of()).tags), run_sizes.FIRST)
        self.ended(SMALL, **{run_sizes.TASK_SIZE_TAG: json.dumps(LARGE), run_sizes.TASK_SHORT_TAG: run_sizes.DISK})
        run = self.submitted(self.run_of())
        self.assertEqual(run_sizes.own_size(run.tags), SMALL, "its own task was short of nothing")
        self.assertEqual(run_sizes.task_size(run.tags), {**LARGE, "ephemeral_storage_gib": 100})

    def test_a_cost_is_a_ceiling_on_the_time_its_size_buys(self):
        # One core and 6 GiB are 0.10 an hour here, a restored database beside them 0.10 more.
        self.assertEqual(self.submitted(self.run_of(**{run_sizes.MAX_COST_TAG: "0.05"})).tags["dagster/max_runtime"], "1800")
        beside = {run_sizes.MAX_COST_TAG: "0.05", run_sizes.BESIDE_TAG: "0.1"}
        self.assertEqual(self.submitted(self.run_of(**beside)).tags["dagster/max_runtime"], "900")

    def test_a_job_that_is_no_lane_follows_the_runs_of_its_kind(self):
        self.job_tags.update(a_job={run_sizes.KIND_TAG: "audit"}, another={run_sizes.KIND_TAG: "audit"})
        self.ended(SMALL, "another")
        self.assertEqual(self.size(self.run_of()), SMALL)

    def test_a_run_submitted_twice_is_queued_once_with_the_size_it_has(self):
        run = self.submitted(self.run_of())
        self.ended(LARGE)
        self.assertEqual(self.submitted(run).tags, run.tags)


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheInstanceQueuesThroughIt(unittest.TestCase):
    def test_dagster_loads_it_with_the_contract_s_prices(self):
        from foundation_dagster import collect_lane
        from foundation_dagster.run_coordinator import LaneRunCoordinator

        asked = aws_instance()["run_coordinator"]
        self.assertEqual((asked["module"], asked["class"]), (LaneRunCoordinator.__module__, LaneRunCoordinator.__name__))
        price = collect_lane.contract()["checks"]["code_changed"]
        self.assertEqual(asked["config"]["price"], {name: price[name] for name in ("vcpu_hour_usd", "gb_hour_usd")})

    def test_the_dagster_image_holds_every_module_of_ours_it_imports(self):
        image = (AWS.parent / "deploy" / "Dockerfile.aws-dagster").read_text(encoding="utf-8")
        held = set(re.findall(r"orchestration/foundation_dagster/(\w+)\.py", image))
        package, todo, needed = pathlib.Path(run_sizes.__file__).parent, ["run_coordinator"], set()
        while todo:
            needed.add(module := todo.pop())
            text = (package / f"{module}.py").read_text(encoding="utf-8")
            todo += [name for name in re.findall(r"^from foundation_dagster import (\w+)|^from foundation_dagster\.(\w+) import", text, re.M)
                     for name in name if name and name not in needed]
        self.assertEqual(held, needed)


if __name__ == "__main__":
    unittest.main()
