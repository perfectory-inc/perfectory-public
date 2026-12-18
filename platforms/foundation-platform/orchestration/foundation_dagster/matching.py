"""The masked-lot models' training (root ADR-0662 §5), in this code location.

- one asset, `matching/masked_lot_models`, with no automation condition, sensor or schedule: it runs only when its job,
  `masked_lot_training_job`, is launched (a run costs money and is approved run by run, coordinator 2026-12-18), with
  the 시도 as the run's config (two digits each, comma separated, one export of them all; the contract's matching.sido
  by default);
- the run, under the contract's matching role and the small size of a run that only waits, starts one ECS task of the
  matching task definition (aws-platform.contract.json matching, infra/aws matching.tf) through Dagster Pipes
  (dagster_aws.pipes.PipesECSClient), in the run's own cluster and network on the runs' capacity
  (collect_lane.child_task_kwargs). Its first container, the code location's image, runs the publisher's
  export-scoring-pairs into the task's own volume as the matching principal (a reader of every declared table); its
  second, the release's matching image, trains on that export when the first succeeded (train_masked_lots.py), with
  the contract's place_inference in the session's extras, and reports one materialization whose metadata holds each
  dataset's model and measured bands;
- nothing is written to object storage: the export lives and dies with the task, and the canon is the weights a
  contract change copies from that metadata into place_inference.
"""

import json

from foundation_dagster import collect_lane

RT_CONTRACT = collect_lane.LAKEHOUSE_CONTRACTS / "rt-molit-real-transaction.contract.json"
KIND = "matching"
JOB = "masked_lot_training_job"
# The task's volume, where the export container writes and the training container reads (infra/aws matching.tf).
EXPORT = "/work/export"
SIDO_ENV = collect_lane.env_name("SCORING_PAIRS_SIDO")


def models_key():
    from dagster import AssetKey

    return AssetKey(["matching", "masked_lot_models"])


def place_inference():
    return json.loads(RT_CONTRACT.read_text(encoding="utf-8"))["place_inference"]


def role_arn(platform):
    """The training runs' role, under the run path Dagster may pass (infra/aws matching.tf), as a lane's is."""
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{platform['matching']['role']}")


def run_tags(platform):
    size = platform["matching"]["size"]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def training_task(platform, network, sido):
    """run_task's parameters: the run's cluster, network and capacity (`network`), the 시도 to the export container."""
    matching = platform["matching"]
    return {
        **network,
        "taskDefinition": matching["family"],
        "overrides": {"containerOverrides": [
            {"name": matching["export_container"], "environment": [{"name": SIDO_ENV, "value": sido}]}]},
    }


def extras(platform):
    return {"export": EXPORT, "place_inference": place_inference(), "memory": platform["matching"]["train_memory"]}


def run_training(context, sido, platform):
    """One matching task through Pipes, the training container's messages read: the invocation, once the task ended."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    return client.run(context=context, run_task_params=training_task(platform, network, sido), extras=extras(platform),
                      pipes_container_name=platform["matching"]["train_container"])


def definitions(platform=None, train=run_training):
    from dagster import Config, Definitions, asset, define_asset_job

    platform = platform or collect_lane.contract()
    default_sido = platform["matching"]["sido"]

    class Training(Config):
        sido: str = default_sido

    @asset(key=models_key(), group_name=KIND,
           description="Each masked-lot dataset's Splink model and its measured bands, trained on the scoring pairs "
                       "of the 시도 its config lists (two digits each, comma separated; root ADR-0662 §5). "
                       "Launched by hand only.")
    def masked_lot_models(context, config: Training):
        yield from train(context, config.sido, platform).get_results()

    job = define_asset_job(JOB, selection=[models_key()], run_tags=run_tags(platform),
                           description="One training of the masked-lot models; each run is approved on its own.")
    return Definitions(assets=[masked_lot_models], jobs=[job])
