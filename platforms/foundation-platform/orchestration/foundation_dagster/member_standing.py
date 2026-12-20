"""The daily standing run (EGM review item 5, 2026-12-21), in this code location: one daily asset, defined once the
member service runs (member_api.service.desired_count > 0).

`members/standing` runs the member API's `check-standing` as the member service's role (database.foundation
member_secret) with the tax office's key (member_api.business_registry_key): it ends the office memberships the
roster no longer bears out (the office dropped or 업무정지, the person gone from it) and the memberships of a
business the National Tax Service says closed, and keeps each business's standing when it changed, so a suspended
(휴업) office or business lists nothing new (the listing service asks the membership answer). The old Gongzzang's
imported memberships are checked with the rest. A failed run tells Slack and the next day's run asks again.
"""

import json
import os
import subprocess

from foundation_dagster import collect_lane, privacy

KIND = "member_standing"


def run_tags(platform):
    standing = platform["member_api"]["standing"]
    size = platform["collect"]["size_classes"][standing["size"]]
    role = (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{standing['role']}")
    return {"ecs/task_overrides": json.dumps({"taskRoleArn": role}), "ecs/cpu": str(size["cpu"]),
            "ecs/memory": str(size["memory"]), collect_lane.KIND_TAG: KIND}


def service_key(client, platform):
    """The tax office's key from its source slot; NotReady while the slot holds no value."""
    name = platform["member_api"]["business_registry_key"]
    slot = f"{platform['tags']['project']}/source/{platform['collect']['source_secrets'][name]}"
    value = client.get_secret_value(SecretId=slot)["SecretString"].strip()
    if not value:
        raise collect_lane.NotReady(f"the source key slot {slot} has no value yet")
    return value


def check_standing(url, key, run=subprocess.run):
    """The member API's `check-standing`: its one JSON line of counts."""
    env = {**os.environ, collect_lane.env_name("MEMBER_API_DATABASE_URL"): url, "DATA_GO_KR_SERVICE_KEY": key}
    done = run([os.environ.get("FOUNDATION_PLATFORM_MEMBER_API_BIN", privacy.MEMBER_API), "check-standing"],
               env=env, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"check-standing exited {done.returncode}: {collect_lane.redact(done.stderr[-2000:])}")
    [counts] = [json.loads(line) for line in done.stdout.splitlines() if line.strip()]
    return counts


def definitions(platform=None):
    """The standing asset and its automation sensor, or nothing while the member service does not run."""
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         MaterializeResult, asset)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    if not privacy.enabled(platform):
        return Definitions()
    key = AssetKey(["members", "standing"])

    @asset(key=key, group_name=KIND, kinds={"postgres"},
           automation_condition=AutomationCondition.on_cron(platform["member_api"]["standing"]["cron"],
                                                            cron_timezone="UTC"),
           description="Each membership the broker roster and the tax office no longer bear out, ended; each "
                       "business's standing kept when it changed.")
    def member_standing(_context):
        import boto3

        secrets = boto3.Session(region_name=platform["region"]).client("secretsmanager")
        counts = check_standing(privacy.database_url(secrets, platform, "member"), service_key(secrets, platform))
        ended = counts.pop("brokerage_ended")
        return MaterializeResult(metadata={**counts, **{f"brokerage_ended_{why}": n for why, n in ended.items()}})

    sensor = AutomationConditionSensorDefinition(
        "member_standing_automation", target=[key], run_tags=run_tags(platform),
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts members/standing on its cron with its run's role and size.")
    return Definitions(assets=[member_standing], sensors=[sensor])
