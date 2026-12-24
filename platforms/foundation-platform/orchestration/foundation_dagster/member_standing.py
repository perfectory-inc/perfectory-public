"""The daily standing run (EGM review item 5, 2026-12-21), in this code location: one daily asset, defined once the
member service runs (member_api.service.desired_count > 0).

`members/standing` runs the member API's `check-standing` as the member service's role (database.foundation
member_secret) with the tax office's key (member_api.business_registry_key): it ends the office memberships the
roster no longer bears out (the office left out of two loads in a row, or 폐업) and the memberships of a
business the National Tax Service says closed, and keeps each business's standing when it changed, so a suspended
(휴업, an office's 업무정지 too) office or business keeps its members and lists nothing new (the listing service asks the membership answer). The old Gongzzang's
imported memberships are checked with the rest. Then it holds the listings to the same standing (12-02 notifications
brief 11.4, 11.8): the listing API's `listers` (as the listing hold role, database.foundation listing_holder_secret) names
the offices and businesses with a listing not closed, the member API's `lister-standing` says which stopped
(suspended, or with no member left) and which closed for good (the one rule of an open one), and the listing API's `hold`
pauses a stopped one's published listings, closes a closed one's and publishes an open one's paused listings again. A failed run tells Slack and the next day's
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


def hold_listings(listing_url, member_url, run=subprocess.run):
    """Pauses the listings of the offices and businesses that stopped, closes those of the closed ones and publishes
    those of the open ones again: the counts of `hold`."""
    listing_env = {collect_lane.env_name("LISTING_HOLD_DATABASE_URL"): listing_url}
    listers = one_line([privacy.LISTING_API, "listers"], listing_env, run)
    if not listers["brokerages"] and not listers["businesses"]:
        return {"paused": 0, "resumed": 0, "closed": 0}
    ask = [os.environ.get("FOUNDATION_PLATFORM_MEMBER_API_BIN", privacy.MEMBER_API), "lister-standing"]
    for flag, ids in (("--brokerages", listers["brokerages"]), ("--businesses", listers["businesses"])):
        if ids:
            ask += [flag, *ids]
    said = one_line(ask, {collect_lane.env_name("MEMBER_API_DATABASE_URL"): member_url}, run)
    standing = {**said["brokerages"], **said["businesses"]}
    unanswered = set(listers["brokerages"] + listers["businesses"]) - set(standing)
    if unanswered:
        raise RuntimeError(f"lister-standing did not answer for {len(unanswered)} office(s) or business(es)")
    hold = [privacy.LISTING_API, "hold"]
    for flag, kind in (("--stopped", "stopped"), ("--closed", "closed"), ("--open", "open")):
        ids = sorted(lister for lister, said in standing.items() if said == kind)
        if ids:
            hold += [flag, *ids]
    return one_line(hold, listing_env, run)


def count_for_move(listing_url, run=subprocess.run):
    """The listing API's `count-for-move` as one line to log, or why there is none: a count that fails fails no run."""
    try:
        counts = one_line([privacy.LISTING_API, "count-for-move"],
                          {collect_lane.env_name("LISTING_HOLD_DATABASE_URL"): listing_url}, run)
    except (RuntimeError, ValueError) as error:
        return f"listing count-for-move gave no count: {error}"
    return f"listing count-for-move: {json.dumps(counts)}"


def definitions(platform=None):
    """The standing asset and its automation sensor, or nothing while the member service does not run."""
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions,
                         MaterializeResult, asset)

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
        ended = counts.pop("brokerage_ended")
        # The numbers the move to one organization table is checked against; it goes with that move.
        context.log.info(f"member rows to move: {json.dumps(counts.pop('to_move', None))}")
        listing_url = collect_lane.database_url(secrets, platform, "listing_holder")
        held = hold_listings(listing_url, member_url)
        context.log.info(count_for_move(listing_url))
        done = {**counts, **{f"brokerage_ended_{why}": n for why, n in ended.items()}, "listings_paused": held["paused"],
                "listings_resumed": held["resumed"], "listings_closed": held["closed"]}
        # The run's counts in its log too, where prod-check reads them.
        context.log.info(f"member standing: {json.dumps(done)}")
        return MaterializeResult(metadata=done)

    sensor = AutomationConditionSensorDefinition(
        "member_standing_automation", target=[key], run_tags=run_tags(platform),
        default_status=instigators.job_status(standing),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts members/standing after the roster's load and at its beat with its run's role and size.")
    return Definitions(assets=[member_standing], sensors=[sensor])
