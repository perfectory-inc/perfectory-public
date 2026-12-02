"""The catalog outbox's relay on AWS (root ADR-0636), in this code location.

- one asset, `outbox/catalog`, downstream of every collector here: a collector's Bronze write adds its
  orphan_candidate.displaced rows to catalog.outbox_event in the same transaction (bronze_repository), so the relay
  starts when a collector's data version changes (definitions.inputs_changed(), ADR-0623 §1-2), never by a schedule,
  and the code server, whose role reads no job's secret (infra/aws dagster.tf), never polls the database;
- its run, under the contract's outbox role and a collect size class, runs the publisher's publish-outbox-once through
  Dagster Pipes (PipesSubprocessClient, as a lane's command) with the database role and no object storage: the events
  whose delivery writes objects stay pending and visible until the manifest is an asset (§3); the lease, the retries
  and the quarantine stay foundation-outbox's;
- one automation sensor at the platform contract's interval (root ADR-0630 §2), whose runs carry that role and size.
"""

import json
import os

import collect_lane

COMMAND = "publish-outbox-once"
KIND = "outbox"


def role_arn(platform):
    """The relay runs' role, under the run path Dagster may pass (infra/aws outbox.tf), as a lane's is."""
    return (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{platform['outbox']['role']}")


def run_tags(platform):
    size = platform["collect"]["size_classes"][platform["outbox"]["size"]]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": role_arn(platform)}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        collect_lane.KIND_TAG: KIND,
    }


def database_url(platform):
    """The foundation database as its runtime role, read by the run's own role (collect_lane.database_url)."""
    import boto3

    return collect_lane.database_url(boto3.client("secretsmanager", region_name=platform["region"]), platform)


def environment(url):
    """The publisher's environment: the database role and no object storage (ADR-0636 §2)."""
    return {
        "FOUNDATION_PLATFORM_RUNTIME_ENV": "production",
        "FOUNDATION_PLATFORM_EXECUTION_CONTEXT": "service",
        "FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER": "none",
        "DATABASE_URL": url,
    }


def definitions(collectors, condition, platform=None):
    """The relay asset downstream of `collectors` (asset keys), started by `condition`, and its automation sensor."""
    from dagster import (AssetKey, AutomationConditionSensorDefinition, DefaultSensorStatus, Definitions,
                         PipesSubprocessClient, asset)

    platform = platform or collect_lane.contract()
    key = AssetKey(["outbox", "catalog"])

    @asset(key=key, deps=collectors, group_name=KIND, kinds={"postgres"}, automation_condition=condition,
           description="The catalog outbox delivered (root ADR-0636): publish-outbox-once after a collector wrote.")
    def catalog_outbox(context):
        program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
        return PipesSubprocessClient().run(context=context, command=[program, COMMAND],
                                           env=environment(database_url(platform))).get_materialize_result()

    sensor = AutomationConditionSensorDefinition(
        "outbox_automation", target=[key], run_tags=run_tags(platform), default_status=DefaultSensorStatus.RUNNING,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts the outbox relay when a collector's data version changes (ADR-0636) with its run's tags.")
    return Definitions(assets=[catalog_outbox], sensors=[sensor])
