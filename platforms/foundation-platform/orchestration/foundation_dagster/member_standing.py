"""The daily standing run (EGM review item 5, 2026-12-21), in this code location: one daily asset, defined once the
member service runs (member_api.service.scaling.min_tasks > 0).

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

`member_standing_rehearsal`, by hand alone (prod-check launch-run, `job` rehearsal), is the same run with --preview: both
commands do everything in a transaction they roll back. It is an op's job and no run of the asset: a materialization would
take the roster's change as handled, and the day's run would not start.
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


def check_standing(url, key, preview=False, run=subprocess.run):
    """The member API's `check-standing`: its one JSON line of counts, a preview's with the organizations it would change."""
    env = {**os.environ, collect_lane.env_name("MEMBER_API_DATABASE_URL"): url, "DATA_GO_KR_SERVICE_KEY": key}
    command = [os.environ.get("FOUNDATION_PLATFORM_MEMBER_API_BIN", privacy.MEMBER_API), "check-standing"]
    done = run([*command, *(["--preview"] if preview else [])],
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


def wind_up(listing_url, changed=None, run=subprocess.run):
    """The listing API's `wind-up`: how many listings went back to their owners, how many of the offices and businesses
    that are over it ended, how many it asked of whether they are offered still and how many are shown no more. With what
    the member API's preview `changed`, its preview over them, with how many listings of each organization that touches."""
    command = [privacy.LISTING_API, "wind-up", "--after-leave-days", str(privacy.retention()["after_leave_days"])]
    if changed is not None:
        command.append("--preview")
        closing = [each["organization_id"] for each in changed if each["why"] == "closed"]
        stopping = [each["organization_id"] for each in changed if each["why"] != "closed" and not each["open"]]
        for flag, named in (("--closing", closing), ("--stopping", stopping)):
            command += [flag, *named] if named else []
    return one_line(command, {collect_lane.env_name("LISTING_HOLD_DATABASE_URL"): listing_url}, run)


def stand(platform, log, preview=False):
    """The run, or its preview: its counts, in its log too, where prod-check reads them. A preview says each organization it
    would close, stop or tell by its id alone, why, and how many of its listings that touches, the most first."""
    import boto3

    secrets = boto3.Session(region_name=platform["region"]).client("secretsmanager")
    counts = check_standing(collect_lane.database_url(secrets, platform, "member"), service_key(secrets, platform), preview)
    changed = counts.pop("organizations") if preview else None
    listings = wind_up(collect_lane.database_url(secrets, platform, "listing_holder"), changed)
    done = {**counts, "listings_released": listings["released"], "listings_closed": listings["closed"],
            "listings_asked": listings["asked"], "listings_lapsed": listings["lapsed"]}
    log(f"member standing{' preview' if preview else ''}: {json.dumps(done)}")
    if preview:
        why = {each["organization_id"]: each["why"] for each in changed}
        touched = listings["organizations"]
        # One the member API did not change now closed before, or no one has been in it for long.
        for each in sorted({*why, *touched}, key=lambda each: (-touched.get(each, 0), each)):
            log("member standing preview organization: " + json.dumps(
                {"organization_id": each, "why": why.get(each, "over_before"), "listings": touched.get(each, 0)}))
    return done


def definitions(platform=None):
    """The standing asset, its automation sensor and its jobs by hand, or nothing while the member service does not run."""
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         MaterializeResult, asset, define_asset_job, job, op)

    from foundation_dagster import instigators, rehearsal_lane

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
           freshness_policy=instigators.each_beat(standing["beat"]),
           automation_condition=lanes.inputs_changed(lanes.INPUTS_CHANGED | beat),
           description="Each membership the broker roster and the tax office no longer bear out, ended; each "
                       "business's standing kept when it changed.")
    def member_standing(context):
        return MaterializeResult(metadata=stand(platform, context.log.info))

    sensor = AutomationConditionSensorDefinition(
        "member_standing_automation", target=[key], run_tags=run_tags(platform),
        default_status=instigators.job_status(standing),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts members/standing after the roster's load and at its beat with its run's role and size.")
    by_hand = define_asset_job(f"{KIND}_job", selection=[key], run_tags=run_tags(platform), description=(
        "The standing run by hand: after the old members' import, before the site opens. It ends what it finds over."))

    @op(name=f"{KIND}_rehearse")
    def rehearse(context):
        stand(platform, context.log.info, preview=True)

    @job(name=f"{KIND}_{rehearsal_lane.REHEARSAL}", run_tags=run_tags(platform),
         description="What the standing run would close, stop and tell now, none of it done.")
    def rehearsal():
        rehearse()

    return Definitions(assets=[member_standing], sensors=[sensor], jobs=[by_hand, rehearsal])
