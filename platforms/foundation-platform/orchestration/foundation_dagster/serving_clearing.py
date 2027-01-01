"""Takes away the files customers read from that no edition names any more, in this code location: one asset,
`serving/clearing`.

Its run is the publisher's clear-serving-files (foundation_serving_files::write::clear) through Dagster Pipes, under a
role that can delete a file or a list and nothing else (infra/aws serving-clearing.tf). It says which datasets the lanes
here make, by the folders they write: one that no lane makes leaves service, and its files go a day later, which no lane
of their own is left to do.
"""

import os

from foundation_dagster import collect_lane

KIND = "serving_clearing"
JOB = f"{KIND}_job"
ASSET = ("serving", "clearing")
COMMAND = "clear-serving-files"


def made(platform):
    """The datasets a lane here makes: the folders under serving/ that it writes."""
    written = (prefix.split("/") for lane in platform["collect"]["lanes"].values() for prefix in lane["write_prefixes"])
    return sorted({parts[1] for parts in written if parts[0] == "serving" and len(parts) > 2})


def command(platform):
    program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
    return [program, COMMAND, *(word for dataset in made(platform) for word in ("--dataset", dataset))]


def environment(platform):
    """The work store alone, reached as the run's own role."""
    return {collect_lane.env_name("WORK_BUCKET"): platform["collect"]["work_store"]["bucket"],
            collect_lane.env_name("WORK_REGION"): platform["region"]}


def run_tags(platform):
    return collect_lane.task_tags(platform, platform[KIND]["size"], KIND, platform[KIND]["role"])


def definitions(platform=None):
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         PipesSubprocessClient, asset, define_asset_job)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    key = AssetKey(ASSET)

    @asset(key=key, group_name=KIND, kinds={"s3"},
           automation_condition=AutomationCondition.cron_tick_passed(*collect_lane.cron_of(platform[KIND]["beat"])),
           description="The files customers read from, without those that no edition has named for a day.")
    def serving_clearing(context):
        return PipesSubprocessClient().run(context=context, command=command(platform),
                                           env=environment(platform)).get_materialize_result()

    tags = run_tags(platform)
    sensor = AutomationConditionSensorDefinition(
        f"{KIND}_automation", target=[key], run_tags=tags, default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the clearing at its beat.")
    job = define_asset_job(JOB, selection=[key], run_tags=tags, description="The clearing, by hand.")
    return Definitions(assets=[serving_clearing], sensors=[sensor], jobs=[job])
