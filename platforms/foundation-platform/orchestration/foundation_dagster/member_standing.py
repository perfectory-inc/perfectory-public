"""The daily standing run (EGM review item 5, 2026-12-21), in this code location: one daily asset, defined once the
member service runs (member_api.service.desired_count > 0).

`members/standing` runs the member API's `check-standing` as the member service's role (database.foundation
member_secret) with the tax office's key (member_api.business_registry_key): it ends the office memberships the
roster no longer bears out (the office left out of two loads in a row, or 폐업) and the memberships of a
business the National Tax Service says closed, and keeps each business's standing when it changed, so a suspended
(휴업, an office's 업무정지 too) office or business keeps its members and lists nothing new (the listing service asks the membership answer). The old Gongzzang's
imported memberships are checked with the rest. The same command asks the members whose buying requests have been still for a month
whether they still look. Then the listing API's `wind-up` (as the listing hold role,
database.foundation listing_holder_secret) gives the listings whose contract with the platform's brokerage is over back to
their owners, and ends the listings of an office or business closed for good, or with no one in
it for longer than one who left may come back (after_leave_days, config/privacy-retention.contract.json); one that only
stopped writes nothing, its listings are not shown while it is stopped; and it asks of the listings whose day it is
whether they are offered still. A failed run tells Slack and the next day's
run asks again.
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


def one_line(command, env, run):
    """`command`'s one JSON line, the run failed when it exits otherwise than 0."""
    done = run(command, env={**os.environ, **env}, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"{command[1]} exited {done.returncode}: {collect_lane.redact(done.stderr[-2000:])}")
    [line] = [json.loads(line) for line in done.stdout.splitlines() if line.strip()]
    return line


def wind_up(listing_url, run=subprocess.run):
    """The listing API's `wind-up`: how many listings went back to their owners, how many of the offices and businesses
    that are over it ended, how many it asked of whether they are offered still and how many are shown no more."""
    days = str(privacy.retention()["after_leave_days"])
    return one_line([privacy.LISTING_API, "wind-up", "--after-leave-days", days], {collect_lane.env_name("LISTING_HOLD_DATABASE_URL"): listing_url}, run)


def definitions(platform=None):
    """The standing asset and its automation sensor, or nothing while the member service does not run."""
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         MaterializeResult, asset, define_asset_job)

    from foundation_dagster import instigators

    # Imported here: lanes imports this module to merge its definitions.
    from foundation_dagster import lanes

    platform = platform or collect_lane.contract()
    if not privacy.enabled(platform):
        return Definitions()
    key = AssetKey(["members", "standing"])
    standing = platform["member_api"]["standing"]
    # Once the roster's load changed it (its data version, as a load's inputs), and at the day's beat for the tax office,
    # which no asset holds; a beat while the roster loads waits for it (eager's no input in progress).
    beat = AutomationCondition.cron_tick_passed(*collect_lane.cron_of(standing["beat"])).with_label("beat")

    @asset(key=key, group_name=KIND, kinds={"postgres"}, deps=[lanes.asset_key(standing["after"])],
           automation_condition=lanes.inputs_changed(lanes.INPUTS_CHANGED | beat),
           description="Each membership the broker roster and the tax office no longer bear out, ended; each "
                       "business's standing kept when it changed.")
    def member_standing(context):
        import boto3

        secrets = boto3.Session(region_name=platform["region"]).client("secretsmanager")
        member_url = collect_lane.database_url(secrets, platform, "member")
        counts = check_standing(member_url, service_key(secrets, platform))
        listing_url = collect_lane.database_url(secrets, platform, "listing_holder")
        listings = wind_up(listing_url)
        done = {**counts, "listings_released": listings["released"], "listings_closed": listings["closed"],
                "listings_asked": listings["asked"], "listings_lapsed": listings["lapsed"]}
        # The run's counts in its log too, where prod-check reads them.
        context.log.info(f"member standing: {json.dumps(done)}")
        return MaterializeResult(metadata=done)

    sensor = AutomationConditionSensorDefinition(
        "member_standing_automation", target=[key], run_tags=run_tags(platform),
        default_status=instigators.job_status(standing),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts members/standing after the roster's load and at its beat with its run's role and size.")
    job = define_asset_job(f"{KIND}_job", selection=[key], run_tags=run_tags(platform), description=(
        "The standing run by hand: after the old members' import, before the site opens. It ends what it finds over."))
    return Definitions(assets=[member_standing], sensors=[sensor], jobs=[job])
