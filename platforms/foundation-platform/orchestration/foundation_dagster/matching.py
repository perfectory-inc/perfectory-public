"""The masked-lot models' training (root ADR-0662 §5), in this code location: the nation a 시도 at a time.

Three assets, none with an automation condition, sensor or schedule (a run costs money and is approved run by run,
coordinator 2026-12-18): one backfill of all three (prod_check launch-training) trains the nation, Dagster running each
asset once what it reads is done.
- `matching/masked_lot_fits`, a 시도 partition each (contract collect.sido_partitions): the 시도's m and u, fitted by
  Splink on its scoring pairs (train_masked_lots.py `fit`);
- `matching/masked_lot_bands`, the same partitions: the 시도's band counts under the national weights, which the run
  combines from every 시도's newest fit before it starts its task (`national`, train_masked_lots.py `combined`); a 시도
  whose fit is missing stops it;
- `matching/masked_lot_models`, whole, in the run itself: every 시도's counts added into each dataset's measured bands
  (train_masked_lots.py `summed`) beside the model of those weights, refused unless every 시도 was measured under the
  weights the newest fits give. Its metadata is what a contract change copies into place_inference: the weight change.
A 시도 is one run of the small size of a run that only waits, under the contract's matching role, and one ECS task of
the matching task definition (aws-platform.contract.json matching, infra/aws matching.tf) through Dagster Pipes
(dagster_aws.pipes.PipesECSClient), in the run's own cluster and network on the runs' capacity
(collect_lane.child_task_kwargs): its first container, the code location's image, runs the publisher's
export-scoring-pairs for the 시도 into the task's own volume as the matching principal; its second, the release's
matching image, fits or measures on it. One 시도 runs at a time (the pool `matching`, one slot). Where a failure
restarts: a 시도 whose task failed is that partition's run alone (Dagster's run retries, then a retry of the backfill's
failed partitions); every 시도 done stays done, its result in its materialization. Nothing is written to object storage.
"""

import json

from foundation_dagster import collect_lane

RT_CONTRACT = collect_lane.PLATFORM_ROOT / "datasets/sources/rt-molit/rt-molit-real-transaction.contract.json"
KIND = "matching"
# The task's volume, where the export container writes and the training container reads (infra/aws matching.tf).
EXPORT = "/work/export"
SIDO_ENV = collect_lane.env_name("SCORING_PAIRS_SIDO")
DEALS_ENV = collect_lane.env_name("SCORING_PAIRS_DEALS")
# The three assets' keys, in the order a training builds them; prod_check launches their backfill by these paths (it
# imports no dagster, so neither does this file at its top).
ASSETS = (["matching", "masked_lot_fits"], ["matching", "masked_lot_bands"], ["matching", "masked_lot_models"])


def key(path):
    from dagster import AssetKey

    return AssetKey(path)


def fits_key():
    return key(ASSETS[0])


def bands_key():
    return key(ASSETS[1])


def models_key():
    return key(ASSETS[2])


def place_inference():
    return json.loads(RT_CONTRACT.read_text(encoding="utf-8"))["place_inference"]


def role_arn(platform):
    """The training runs' role, under the run path Dagster may pass (infra/aws matching.tf), as a lane's is."""
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{platform['matching']['role']}")


def run_tags(platform):
    """Every training run's: the matching role, the small size and its kind. A backfill carries them (prod_check
    launch-training), so every run it starts has them."""
    size = platform["matching"]["size"]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def training_task(platform, network, sido):
    """run_task's parameters: the run's cluster, network and capacity (`network`); the 시도 and the most deals of a
    dataset one 시도 keeps (contract matching.deals_per_dataset) to the export container."""
    matching = platform["matching"]
    environment = [{"name": SIDO_ENV, "value": sido}, {"name": DEALS_ENV, "value": str(matching["deals_per_dataset"])}]
    return {
        **network,
        "taskDefinition": matching["family"],
        "overrides": {"containerOverrides": [{"name": matching["export_container"], "environment": environment}]},
    }


def extras(platform, weights=None):
    """The training container's session: to fit without `weights`, else to measure under them. The place_inference
    the pairs were made under comes in the export (place_inference.json), not here: the session rides in the task's
    overrides, which ECS holds to 8 KiB, and the contract's comparisons alone are 6.5 KiB of it compressed."""
    out = {"export": EXPORT, "memory": platform["matching"]["train_memory"]}
    return out if weights is None else {**out, "weights": weights}


def run_task(context, sido, platform, weights=None):
    """One matching task through Pipes, the training container's messages read: the invocation, once the task ended."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    return client.run(context=context, run_task_params=training_task(platform, network, sido),
                      extras=extras(platform, weights), pipes_container_name=platform["matching"]["train_container"])


def newest(context, asset_key, codes):
    """{시도: the metadata of asset `asset_key`'s newest materialization of it}; refused when a 시도 has none."""
    from foundation_dagster import sido_partitions

    found, missing = {}, []
    for code in codes:
        event = sido_partitions.latest(context.instance, asset_key, code)
        if event is None:
            missing.append(code)
        else:
            found[code] = {name: value.value for name, value in event.asset_materialization.metadata.items()}
    if missing:
        # Running again changes nothing until those 시도 run: not retried.
        raise collect_lane.deterministic_failure(
            context, f"{asset_key.to_user_string()} has no materialization of 시도 {', '.join(missing)}: run those first")
    return found


def national(context, codes, train):
    """Each dataset's national weights from every 시도's newest fit (`train`: train_masked_lots)."""
    fits = newest(context, fits_key(), codes).values()
    datasets = sorted({dataset for fit in fits for dataset in fit})
    return {dataset: train.combined([fit[dataset] for fit in fits if dataset in fit]) for dataset in datasets}


def trainer():
    """train_masked_lots, the one copy of the weights' arithmetic: the code location's image carries the matching
    program beside this file (Dockerfile.aws), and it imports nothing at its top that this image lacks."""
    import importlib.util

    path = collect_lane.PLATFORM_ROOT / "orchestration" / "dagster" / "matching" / "train_masked_lots.py"
    spec = importlib.util.spec_from_file_location("train_masked_lots", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def definitions(platform=None, task=run_task, train=None):
    from dagster import AllPartitionMapping, AssetDep, Definitions, MaterializeResult, MetadataValue, asset

    from foundation_dagster import sido_partitions

    platform = platform or collect_lane.contract()
    train = train or trainer()
    partitions = sido_partitions.definition(platform)
    codes = sido_partitions.codes(platform)
    bar = place_inference()["precision_bar"]

    @asset(key=fits_key(), group_name=KIND, partitions_def=partitions, pool=KIND,
           description="Each masked-lot dataset's m and u, fitted by Splink on the scoring pairs of the partition's "
                       "시도 (root ADR-0662 §5). Launched by hand only.")
    def masked_lot_fits(context):
        yield from task(context, context.partition_key, platform).get_results()

    @asset(key=bands_key(), group_name=KIND, partitions_def=partitions, pool=KIND, deps=[AssetDep(fits_key(), partition_mapping=AllPartitionMapping())],
           description="Each masked-lot dataset's band counts on the partition's 시도 under the national weights, "
                       "combined from every 시도's newest fit. Launched by hand only.")
    def masked_lot_bands(context):
        weights = national(context, codes, train)
        yield from task(context, context.partition_key, platform, weights).get_results()

    @asset(key=models_key(), group_name=KIND, deps=[AssetDep(bands_key())],
           description="Each masked-lot dataset's Splink model and its measured bands: every 시도's band counts "
                       "added, all under the weights of the newest fits. Launched by hand only.")
    def masked_lot_models(context):
        weights = {dataset: train.digest(fixed) for dataset, fixed in national(context, codes, train).items()}
        measured = newest(context, bands_key(), codes)
        metadata = {}
        for dataset, digest in weights.items():
            taken = [each[dataset] for each in measured.values() if dataset in each]
            if not taken:
                raise collect_lane.deterministic_failure(context, f"{dataset} has weights but no 시도 measured it")
            stale = sorted(code for code, each in measured.items()
                           if dataset in each and each[dataset]["counts"]["weights"] != digest)
            if stale:
                raise collect_lane.deterministic_failure(context, f"{dataset} was measured in 시도 {', '.join(stale)} under weights older than the newest "
                              "fits: run those 시도's bands again")
            metadata[dataset] = MetadataValue.json({"model": taken[0]["model"], "measured": train.summed(
                dataset, [each["counts"] for each in taken], bar)})
        return MaterializeResult(metadata=metadata)

    return Definitions(assets=[masked_lot_fits, masked_lot_bands, masked_lot_models])
