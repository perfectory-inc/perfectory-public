"""The maintenance code location (root ADR-0632): Iceberg's own maintenance procedures, in the stock Spark image this
location runs (Dockerfile.maintenance), on each table of the Lakekeeper catalog once on the day it changed.

- one asset per table of the generated declaration (config/lakekeeper-declaration.v1.json), `maintenance/<ns>/<table>`,
  on the table's own asset `iceberg/<ns>/<table>` (the load lanes', orchestration/dagster/aws/definitions.py);
- it starts by AutomationCondition.on_cron at the beat of lakehouse-maintenance.contract.json `aws.beat`: after the
  beat, once the table changed since it (Dagster 1.13 "on_cron"); one automation sensor, evaluated every
  `dagster.automation.minimum_interval_seconds` of the platform contract (root ADR-0630 §2), whose runs carry the
  maintenance role and the contract's size (runner.run_tags);
- a run does its tables in one spark-submit (runner.maintain); each done table is materialized with its steps as
  metadata, and a table not done fails the run once the others are done (the AWS location's run failure alarm
  watches every location); the next beat tries it again.
"""

import pathlib
import sys

from dagster import (AssetKey, AssetSpec, AutomationCondition, AutomationConditionSensorDefinition,
                     DefaultSensorStatus, Definitions, Failure, MaterializeResult, multi_asset)

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import runner  # noqa: E402


def table_key(table):
    namespace, name = table.split(".", 1)
    return AssetKey(["iceberg", namespace, name])


def maintenance_key(table):
    namespace, name = table.split(".", 1)
    return AssetKey(["maintenance", namespace, name])


def definitions(platform=None, maintenance=None, declaration=None, maintain=runner.maintain):
    platform = platform or runner.read(runner.PLATFORM_CONTRACT)
    maintenance = maintenance or runner.read(runner.MAINTENANCE_CONTRACT)
    declaration = declaration or runner.read(runner.DECLARATION)
    beat = maintenance["aws"]["beat"]
    condition = AutomationCondition.on_cron(beat["cron"], cron_timezone=beat["timezone"])
    specs = [AssetSpec(maintenance_key(table), deps=[table_key(table)], automation_condition=condition,
                       group_name=runner.KIND, skippable=True, metadata={"table": table},
                       description=f"Iceberg's own maintenance of {table}, the day it changed (root ADR-0632).")
             for table in sorted(declaration["tables"])]
    if not specs:
        return Definitions()

    @multi_asset(name="lakehouse_maintenance", specs=specs, can_subset=True)
    def lakehouse_maintenance(context):
        import boto3

        chosen = [".".join(key.path[1:]) for key in sorted(context.selected_asset_keys, key=lambda key: key.path)]
        secrets = boto3.client("secretsmanager", region_name=platform["region"])
        slot = runner.catalog_slot(secrets, platform, runner.read(runner.CATALOG_CONTRACT))
        outcome = maintain(chosen, slot, maintenance, context.log.info)
        failed = []
        for table in chosen:
            done, steps = outcome[table]
            if not done:
                failed.append(table)
                continue
            yield MaterializeResult(asset_key=maintenance_key(table), metadata={
                step["step"]: {key: value for key, value in step.items() if key not in ("table", "step")}
                for step in steps})
        if failed:
            raise Failure(f"maintenance failed on {failed}; the other tables are done and the next beat tries again")

    sensor = AutomationConditionSensorDefinition(
        "lakehouse_maintenance_automation", target=[spec.key for spec in specs],
        run_tags=runner.run_tags(platform, maintenance), default_status=DefaultSensorStatus.RUNNING,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts each table's maintenance by its condition (ADR-0632) with its run's tags.")
    return Definitions(assets=[lakehouse_maintenance], sensors=[sensor])


defs = definitions()
