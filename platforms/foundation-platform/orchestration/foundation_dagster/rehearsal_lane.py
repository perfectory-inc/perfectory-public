"""A versions build's rehearsal: `<lane>_rehearsal` runs the lane's build with its keys, size and pool, every row built,
checked and compared with the table's head, and nothing committed (the publisher's kind_versions_build REHEARSAL_ENV).

It is an op's job and no run of the lane's assets: a materialization would take the moved inputs and the new code
version as handled, and the lane would not build them. The lanes that have one are those the contract launches it of
(checks.launch.lanes, `jobs` rehearsal); prod-check launch-run alone starts it."""

import json
import pathlib

from dagster import MetadataValue, Output, job, op

from foundation_dagster import collect_lane

REHEARSAL = "rehearsal"
# What a rehearsal records of its build's summary (kind_versions_build run_by_sido): counts and versions, no row.
REHEARSAL_FACTS = ("table", "served_edition", "code_version", "moved_inputs", "moved_code_or_edition", "rows", "diff",
                   "seconds", "phase_millis", "memory_peak_bytes", "duckdb_memory_limit_bytes", "pins", "compared")
# one-off: until the lane is built from its dataset folder. Its rehearsal builds one 시도 twice from the same inputs, by
# the lane's stage and by the folder, and compares the two (the publisher's dataset_rehearsal).
DATASET_BUILDS = {"gold_parcel_demolitions_versions_build": "build-parcel-demolitions-dataset-versions",
                  "gold_parcel_energy_versions_build": "build-parcel-energy-dataset-versions",
                  "gold_parcel_factories_versions_build": "build-parcel-factories-dataset-versions",
                  "gold_parcel_ownership_versions_build": "build-parcel-ownership-dataset-versions",
                  "gold_parcel_panel_versions_build": "build-parcel-land-dataset-versions",
                  "gold_parcel_register_masters_versions_build": "build-parcel-register-masters-dataset-versions"}


def rehearsal_job(job_id, lane, platform, job_list, launcher):
    @op(name=f"{job_id}_rehearse", pool=collect_lane.pool(job_id, lane, platform))
    def rehearse(context):
        import boto3

        launch = launcher(context, platform, None, None, checks=False)
        extra = {f"{lane['env_prefix']}_REHEARSAL": "1", **collect_lane.engine_log_environment()}
        if job_id in DATASET_BUILDS:
            extra[f"{lane['env_prefix']}_BUILD"] = DATASET_BUILDS[job_id]

        def rehearsed(argv, env):
            report = launch(argv, {**env, **extra})
            if report.failed:
                return report
            # The run's folder goes with the run, and an op's session carries no summary (pipes::outcome).
            summary = pathlib.Path(env[f"{lane['env_prefix']}_OUTPUT_DIR"]) / "summary.json"
            return report._replace(summary=json.loads(summary.read_text(encoding="utf-8")))

        def failure(why, report):
            return collect_lane.deterministic_failure(
                context, f"{job_id} rehearsal: {why}",
                collect_lane.memory_facts(platform, lane, report, context.log.warning, job_id))

        try:
            report = collect_lane.collect(
                job_id, context.run.run_id, boto3.client("secretsmanager", region_name=platform["region"]),
                boto3.client("ssm", region_name=platform["region"]),
                boto3.client("lambda", region_name=platform["region"]), context.log.info, rehearsed)["report"]
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            raise failure(error, error.report) from None
        if report.summary["outcome"] != "rehearsed":
            raise failure(f"the build says {report.summary['outcome']}, not rehearsed", report)
        facts = {**{name: report.summary.get(name) for name in REHEARSAL_FACTS},
                 **collect_lane.memory_facts(platform, lane, report, context.log.warning, job_id)}
        # The line a person reads through prod-check logs-query.
        context.log.info(f"{job_id} rehearsal: {json.dumps(facts, ensure_ascii=False, sort_keys=True)}")
        return Output(None, metadata={"rehearsal": MetadataValue.json(facts)})

    @job(name=f"{job_id}_{REHEARSAL}", run_tags=collect_lane.run_tags(platform, job_id, lane, job_list),
         description=f"Builds every row of {job_id} by hand, compares it with the head and commits nothing.")
    def rehearsal():
        rehearse()

    return rehearsal


def jobs(lanes, platform, job_list, launcher):
    """The rehearsal jobs of the lanes among `lanes`; `launcher` is lanes.pipes_launcher."""
    return [rehearsal_job(job_id, lanes[job_id], platform, job_list, launcher)
            for job_id, entry in sorted(platform["checks"]["launch"]["lanes"].items())
            if REHEARSAL in entry.get("jobs", ()) and job_id in lanes]
