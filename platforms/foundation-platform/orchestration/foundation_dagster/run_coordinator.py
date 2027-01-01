"""Where every run enters the queue (deploy/dagster.yaml run_coordinator), whatever asked for it: a job's automation
condition, a sensor, a backfill, a retry, a person. It is Dagster's own queue, and gives each run two things on the way in:

- its job's run tags (its lane's role, its kind, its capacity), which a run that a job's condition asks for carries none of
  (Dagster 1.13.27 _core/execution/submit_asset_runs.py submits the request's tags alone);
- the size of its task, and of the one it starts, from the run before it (run_sizes.next_size), and, for a run held to a
  cost, the time that cost buys at that size.

The Dagster image holds this file, run_sizes.py and dagster_internals.py, and no other of ours."""

import json

from dagster import DagsterRunStatus, RunsFilter

from foundation_dagster import run_sizes
from foundation_dagster.dagster_internals import JobSelector, QueuedRunCoordinator

MAX_RUNTIME_TAG = "dagster/max_runtime"  # Dagster's run monitoring ends a run past it (1.13.27 MAX_RUNTIME_SECONDS_TAG)


class LaneRunCoordinator(QueuedRunCoordinator):
    def __init__(self, price, **queue):
        super().__init__(**queue)
        self._price = price

    @classmethod
    def config_type(cls):
        return {**super().config_type(), "price": {"vcpu_hour_usd": float, "gb_hour_usd": float}}

    @classmethod
    def from_config_value(cls, inst_data, config_value):
        return cls(inst_data=inst_data, **config_value)

    def submit_run(self, context):
        run = context.dagster_run
        if run.status == DagsterRunStatus.NOT_STARTED:
            self._instance.add_run_tags(run.run_id, self.given(context.workspace, run))
        return super().submit_run(context)

    def given(self, workspace, run):
        """The tags `run` gets: its job's that it lacks, its sizes, and its ceiling on time. What the run before was short of
        is emptied in a retry, to which Dagster copies that one's tags."""
        origin = run.remote_job_origin.repository_origin
        job = workspace.get_full_job(JobSelector(origin.code_location_origin.location_name, origin.repository_name, run.job_name))
        of_job = {name: value for name, value in job.run_tags.items() if name not in run.tags}
        tags = {**of_job, **run.tags}
        before = self.before(run.job_name, tags)

        def sized(size_of, short_tag):
            # A run may come with a size: a retry with that of the run it retries, or one a person gave it.
            told = tags if size_of(tags) else before
            return run_sizes.next_size(size_of(told), told.get(short_tag))

        given = {**of_job, **run_sizes.own_tags(sized(run_sizes.own_size, run_sizes.SHORT_TAG)),
                 **{tag: "" for tag in (run_sizes.SHORT_TAG, run_sizes.TASK_SHORT_TAG) if tags.get(tag)}}
        if tags.get(run_sizes.STARTS_TASK_TAG):
            given[run_sizes.TASK_SIZE_TAG] = json.dumps(sized(run_sizes.task_size, run_sizes.TASK_SHORT_TAG))
        if tags.get(run_sizes.MAX_COST_TAG):
            hourly = run_sizes.run_hourly_usd({**tags, **given}, self._price)
            given[MAX_RUNTIME_TAG] = str(int(float(tags[run_sizes.MAX_COST_TAG]) / hourly * 3600))
        return given

    def before(self, job_name, tags):
        """The tags of the newest run with a size before one of `job_name`: of its job, as the steps of a lane with several
        differ in size, or else of its lane, or of its kind when it is no lane's; {} when there was none."""
        told = next((tag for tag in (run_sizes.LANE_TAG, run_sizes.KIND_TAG) if tags.get(tag)), None)
        if told is None:
            return {}
        sized = {told: tags[told], run_sizes.OWN["cpu"]: [str(cpu) for cpu in run_sizes.MOST_GIB]}
        for of in ({"job_name": job_name}, {}):
            if runs := self._instance.get_runs(RunsFilter(**of, tags=sized), limit=1):
                return runs[0].tags
        return {}
