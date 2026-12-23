"""The erasure run (owner 2026-12-19, items 13 and 16; config/privacy-retention.contract.json), in this code location:
one daily asset, defined once the member service runs (member_api.service.desired_count > 0).

`privacy/erasure` reads every request in the erasure ledger (the audit bucket, outside every database backup) and each
day erases again every one whose `after_leave_days` have passed since the request, so a restored database or Zitadel
loses what a leaving erased the first time the run follows the restore (the restore's runbook runs it before traffic
comes back). A leaving still inside them is erased only the papers of the contract's `at_once`; the run holds it as left
(a restore that took the leaving back would show the member again) and takes its listings down. One who asked not to wait
is erased by a run a person starts with their id (`erase_now`, run_config), and each day again as any other erased one:

1. the member API's `erase --at-once <document_type> --waiting <member_id>… <member_id…>` as the erasure role foundation_member_erase, deleting each one's data key
   (member_api.contact_keys, so their contact opens in no backup either): takes every id as left (it
   appends the leaving a restore took back), deletes its contact, interests, notifications and memberships, one JSON
   line a member (`skipped: unknown` for an id the store never had), then ends the kinds the member store keeps after
   a leaving once past their days and a closed listing's papers (file and rows) once it has been closed theirs
   (`--keep <kind>=<days>`, kept(terms, "member")), every day, also with no leaving;
2. the listing API's `erase-owner --keep dispute_record=<days> --keep listing_advertisement=<days> <member_id…>` as foundation_listing_eraser for
   every member who left, waiting or erased: closes each listing whose newest version is still open (a copy of it, status closed), so a
   restore's reopened listing closes again, then deletes every listing closed longer ago than its days with its outbox
   events, and every report decided, or filed and never decided, longer ago than its days, every day. Before it, `erase-owner --photos` names the
   photo keys only those listings name, and the run
   deletes them from R2 (its own alias of the credential vendor, the photo prefix alone) and from the copy bucket (its
   role alone may delete there), so a run that fails between leaves the listings for the next run to finish. After it,
   `erase-owner --shown-photos` names the photos a version the public sees names, and the run deletes every other
   photo's marker (r2-connections parcel_media.marked), so a closed or deleted listing's photos leave the parcel edge;
   the keys of the photos it deleted and of the markers it swept go to the photo purge queue (listing_api.photo_purge),
   from which the listing API purges them from Cloudflare's cache;
3. Zitadel's DeleteUser for each erased member's subject the first time, or again when the member store lost rows
   again (Zitadel's database is on the same instance, so a restore brings both back), through the state machine that
   starts a one-off task beside its own Zitadel with its command fixed (infra/aws privacy.tf);
4. a result per member under the ledger's results prefix when anything was deleted or none was written yet.

While the contract's `privacy.erase.delete` is false a run counts what it would erase and changes nothing.

A request with no result past its days and the deadline (after_leave_days + request_deadline_days) fails the run, which tells Slack, and so
does an id the member store does not know: the ledger, not the database, says who left.
"""

import datetime
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid

from foundation_dagster import collect_lane

KIND = "privacy"
JOB = "privacy_erasure_job"
RETENTION = collect_lane.PLATFORM_ROOT / "config" / "privacy-retention.contract.json"
MEMBER_API = "/opt/foundation-platform/release/foundation-member-api"
LISTING_API = "/opt/foundation-platform/release/foundation-listing-api"
# The op of the asset privacy/erasure, whose config a run by hand gives.
OP = "privacy__erasure"
# Who ordered an erasure before its days, as the audit chain names a GitHub account: perfectory-ops' prod-check workflow
# writes its own actor there.
ORDERED_BY = re.compile(r"^github:[0-9]+$")


def retention():
    return json.loads(RETENTION.read_text(encoding="utf-8"))


def enabled(platform):
    return platform["member_api"]["service"]["desired_count"] > 0


# ---------------------------------------------------------------- the ledger


def ledger(s3, bucket, ledger):
    """({member_id: requested time} of every request, {member_id} with a result)."""
    def keys(prefix):
        for page in s3.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix):
            for entry in page.get("Contents", []):
                name = entry["Key"][len(prefix):]
                if name.endswith(".json") and "/" not in name:
                    yield name[:-len(".json")], entry["LastModified"]

    return dict(keys(ledger["requests_prefix"])), {member for member, _at in keys(ledger["results_prefix"])}


def split(requests, early, now, days):
    """(the members whose `days` since they asked to leave have passed or who are in `early`: erased already, or told
    not to wait; the ones still waiting), each sorted. The ledger's time counts, so a restored database moves no one's day."""
    limit = now - datetime.timedelta(days=days)
    due = sorted(member for member, at in requests.items() if at <= limit or member in early)
    return due, sorted(set(requests) - set(due))


def overdue(requests, results, erased, now, days):
    """The requests older than `days` that no run has finished: no result before this run, and not erased by it."""
    limit = now - datetime.timedelta(days=days)
    return sorted(member for member, at in requests.items() if at < limit and member not in results | erased)


def run_config(lane, args, platform):
    """launch-run's run config of a run told to erase members before their days (`erase_now`, their ids, and `ordered_by`),
    else empty; ValueError when they are not such an order."""
    if not {"erase_now", "ordered_by"} & set(args):
        return {}
    members, by = args.get("erase_now"), args.get("ordered_by")
    if f"{lane}_job" != JOB:
        raise ValueError("erase_now and ordered_by are privacy_erasure's")
    if not platform["privacy"]["erase"]["delete"]:
        raise ValueError("privacy.erase.delete is false: a run erases nobody")
    if not isinstance(members, list) or not members or not all(isinstance(each, str) for each in members):
        raise ValueError("erase_now is the ids of the members who left and asked to be erased now")
    if not isinstance(by, str) or not ORDERED_BY.match(by):
        raise ValueError("ordered_by is github:<account id>, which the prod-check workflow writes")
    config = {"erase_now": sorted({str(uuid.UUID(each)) for each in members}), "ordered_by": by, "reason": args["reason"].strip()}
    return {"ops": {OP: {"config": config}}}


# ---------------------------------------------------------------- the stores


def owner(kind):
    """The store a kind belongs to: its first store's schema (member, listing, gongzzang, cloudwatch)."""
    return kind["stores"][0].split(".", 1)[0]


def kept(terms, store):
    """{kind: days} of each kind `store`'s own run ends by its days: kept after a leaving (on_leave keep), or after the
    listing it is on closes (days_after_close)."""
    return {kind["kind"]: kind["days"] if kind["on_leave"] == "keep" else kind["days_after_close"]
            for kind in terms["kinds"]
            if (kind["on_leave"] == "keep" or "days_after_close" in kind) and owner(kind) == store}


def at_once(terms):
    """The document types a leaving member's papers go by at the next run, before their after_leave_days."""
    return sorted(each for kind in terms["kinds"] for each in kind.get("at_once", []))


def keep_arguments(days):
    return [argument for kind, count in sorted(days.items()) for argument in ("--keep", f"{kind}={count}")]


def contact_keys(platform):
    """Where the members' data keys are (contract member_api.contact_keys): erase deletes the erased members'."""
    keys = platform["member_api"]["contact_keys"]
    return f"s3://{keys['bucket']}/{keys['prefix']}"


def order_arguments(order):
    """The arguments of an order to erase before the days (the asset's config), or none."""
    if not order["erase_now"]:
        return []
    return [*(argument for member in order["erase_now"] for argument in ("--now", member)),
            f"--ordered-by={order['ordered_by']}", f"--reason={order['reason']}"]


def member_papers(platform):
    """Where the members' papers are (contract member_api.papers): erase deletes the erased members' and those past
    their days."""
    papers = platform["member_api"]["papers"]
    return f"s3://{papers['bucket']}/{papers['prefix']}"


def erase_members(members, waiting, url, days, keys, papers_at, papers, order, run=subprocess.run):
    """The member API's `erase` as the erasure role, deleting each of `members`' data key at `keys` and
    papers at `papers_at`, holding each of `waiting` as left and deleting their papers of the types `papers` alone,
    recording who gave `order`, and ending each kept kind past its `days` ({kind: days}): {member_id: its line}."""
    env = {**os.environ, collect_lane.env_name("MEMBER_API_DATABASE_URL"): url,
           collect_lane.env_name("MEMBER_API_CONTACT_KEYS"): keys,
           collect_lane.env_name("MEMBER_API_PAPERS"): papers_at}
    done = run([os.environ.get("FOUNDATION_PLATFORM_MEMBER_API_BIN", MEMBER_API), "erase", *keep_arguments(days),
                *(argument for paper in papers for argument in ("--at-once", paper)), *order_arguments(order),
                *(argument for member in waiting for argument in ("--waiting", member)), *members],
               env=env, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"erase exited {done.returncode}: {collect_lane.redact(done.stderr[-2000:])}")
    lines = [json.loads(line) for line in done.stdout.splitlines() if line.strip()]
    found = {line["member_id"]: line for line in lines}
    if set(found) != {*members, *waiting}:
        raise RuntimeError("erase did not answer for every member it was given")
    return found


def erase_owner(arguments, url, run):
    """The listing API's `erase-owner <arguments>` as the listing eraser role: its one JSON line."""
    env = {**os.environ, collect_lane.env_name("LISTING_ERASE_DATABASE_URL"): url}
    done = run([LISTING_API, "erase-owner", *arguments], env=env, capture_output=True, text=True, check=False)
    if done.returncode != 0:
        raise RuntimeError(f"erase-owner exited {done.returncode}: {collect_lane.redact(done.stderr[-2000:])}")
    [answer] = [json.loads(line) for line in done.stdout.splitlines() if line.strip()]
    return answer


def listing_photos(url, days, run=subprocess.run):
    """The photo keys only the listings past their period ({kind: days}) name; the listing store changes nothing."""
    return erase_owner(["--photos", *keep_arguments(days)], url, run)


def shown_photos(url, run=subprocess.run):
    """The photo keys a version the public sees names (whose markers stay); the listing store changes nothing."""
    return erase_owner(["--shown-photos"], url, run)


def erase_owners(members, url, days, run=subprocess.run):
    """Closes the members' listings and deletes the listings past their period ({kind: days}): its counts."""
    counts = erase_owner([*keep_arguments(days), *members], url, run)
    if counts["owners"] != len(set(members)):
        raise RuntimeError("erase-owner did not take every member it was given")
    return counts


# S3's DeleteObjects takes at most this many keys a call (R2's too).
DELETE_BATCH = 1000
# SQS's SendMessageBatch takes at most this many messages a call.
SEND_BATCH = 10


def delete_objects(client, bucket, keys):
    """Deletes `keys` from `bucket`; a key already gone counts as deleted. Any refusal fails the run."""
    for start in range(0, len(keys), DELETE_BATCH):
        batch = keys[start:start + DELETE_BATCH]
        answer = client.delete_objects(Bucket=bucket, Delete={"Objects": [{"Key": key} for key in batch], "Quiet": True})
        if answer.get("Errors"):
            first = answer["Errors"][0]
            raise RuntimeError(f"{len(answer['Errors'])} photo(s) not deleted from {bucket}: {first.get('Code')} "
                               f"on {first.get('Key')}")


def photo_prefixes(platform):
    """The customers' photo keys: the prefixes the copy lane reads (contract customer_photos.lane)."""
    return platform["collect"]["lanes"][platform["customer_photos"]["lane"]]["read_prefixes"]


def customer_photos(platform, keys):
    """The `keys` under a photo prefix."""
    return [key for key in keys if key.startswith(tuple(photo_prefixes(platform)))]


def delete_photos(session, platform, keys, run_id):
    """Deletes `keys` (each under a photo prefix) from R2, with the vendor's credentials of the run's own alias, and
    from the copy bucket."""
    if not keys:
        return
    credentials = collect_lane.vended(session.client("lambda"), collect_lane.vendor_function(platform),
                                      platform["privacy"]["erase"]["vend_alias"], run_id)
    delete_objects(collect_lane.object_store(credentials), credentials["bucket"], keys)
    delete_objects(session.client("s3"), platform["customer_photos"]["copy_bucket"], keys)


def purge(sqs, platform, keys):
    """Sends each photo key of `keys` once to the photo purge queue (listing_api.photo_purge). Any refusal fails the
    run; a key sent again by the next run is purged again, which is harmless."""
    url = (f"https://sqs.{platform['region']}.amazonaws.com/{platform['account']['id']}/"
           f"{platform['listing_api']['photo_purge']['queue']}")
    keys = sorted(set(keys))
    for start in range(0, len(keys), SEND_BATCH):
        batch = keys[start:start + SEND_BATCH]
        answer = sqs.send_message_batch(QueueUrl=url, Entries=[{"Id": str(at), "MessageBody": key}
                                                                for at, key in enumerate(batch)])
        if answer.get("Failed"):
            first = answer["Failed"][0]
            raise RuntimeError(f"{len(answer['Failed'])} photo purge(s) not queued: {first.get('Code')} "
                               f"on {batch[int(first['Id'])]}")


def marker_prefix():
    """Where a shown listing photo's marker lives, beside the photo's own key (r2-connections parcel_media.marked)."""
    return json.loads(collect_lane.R2_CONNECTIONS.read_text(encoding="utf-8"))["parcel_media"]["marked"]["marker_prefix"]


def stale_markers(store, bucket, prefix, photo_prefix, shown):
    """The markers under `prefix` whose photo (`photo_prefix` + the same name) no shown version names. The markers are
    listed before `shown()` reads the store, so a marker a publish puts meanwhile is not listed and stays."""
    listed = [each["Key"] for page in store.get_paginator("list_objects_v2").paginate(Bucket=bucket, Prefix=prefix)
              for each in page.get("Contents", [])]
    named = set(shown())
    return [key for key in listed if f"{photo_prefix}{key[len(prefix):]}" not in named]


def delete_stale_markers(session, platform, shown, run_id, sqs, delete=True):
    """Deletes the marker of every photo no shown version names (`shown()`), with the run's own alias of the vendor,
    after sending those photos to be purged (a failed send leaves the markers for the next run): their count. Counts
    them alone unless `delete`."""
    credentials = collect_lane.vended(session.client("lambda"), collect_lane.vendor_function(platform),
                                      platform["privacy"]["erase"]["vend_alias"], run_id)
    store = collect_lane.object_store(credentials)
    [photo_prefix] = photo_prefixes(platform)
    stale = stale_markers(store, credentials["bucket"], marker_prefix(), photo_prefix, shown)
    if not delete:
        return len(stale)
    purge(sqs, platform, [f"{photo_prefix}{key[len(marker_prefix()):]}" for key in stale])
    delete_objects(store, credentials["bucket"], stale)
    return len(stale)


def database_url(client, platform, role="member_erase"):
    """The foundation database as one of the erasure roles (its `<role>_username` and `<role>_password` in the contract's
    erasure_secret), over TLS."""
    secret = json.loads(client.get_secret_value(
        SecretId=platform["database"]["foundation"]["erasure_secret"])["SecretString"])
    return "postgres://{}:{}@{}:{}/{}?sslmode=require&application_name=privacy-erasure".format(
        urllib.parse.quote(secret[f"{role}_username"], safe=""), urllib.parse.quote(secret[f"{role}_password"], safe=""),
        secret["host"], secret["port"], secret["dbname"])


def batches(subjects, size):
    return [subjects[start:start + size] for start in range(0, len(subjects), size)]


def launcher_arn(platform):
    return (f"arn:aws:states:{platform['region']}:{platform['account']['id']}:stateMachine:"
            f"{platform['privacy']['erase']['launcher']}")


def delete_users(sfn, platform, subjects, sleep=time.sleep):
    """Zitadel's DeleteUser for `subjects`, one execution of the launcher each batch; fails unless each succeeds."""
    erase = platform["privacy"]["erase"]
    for batch in batches(subjects, erase["subjects_per_task"]):
        execution = sfn.start_execution(stateMachineArn=launcher_arn(platform),
                                        input=json.dumps({"subjects": ",".join(batch)}))["executionArn"]
        while (status := sfn.describe_execution(executionArn=execution))["status"] == "RUNNING":
            sleep(15)
        if status["status"] != "SUCCEEDED":
            raise RuntimeError(f"Zitadel's erase ended {status['status']}: {status.get('error', '')}")


def changed(line, results):
    """Whether this run erased the member for the first time, or again after a restore."""
    return "skipped" not in line and (line["member_id"] not in results or any(line["deleted"].values()))


def result(line, now):
    return {"member_id": line["member_id"], "erased_at": now.isoformat(), "deleted": line["deleted"], "zitadel": "gone"}


def record(s3, bucket, ledger, lines, results, now):
    """A result for each erased member whose run deleted something or has none yet; the members written."""
    written = []
    for member, line in sorted(lines.items()):
        if not changed(line, results):
            continue
        s3.put_object(Bucket=bucket, Key=f"{ledger['results_prefix']}{member}.json",
                      Body=json.dumps(result(line, now)).encode(), ContentType="application/json")
        written.append(member)
    return written


# ---------------------------------------------------------------- Zitadel's side, in the one-off task


def delete_subjects(zitadel_url, issuer_host, token, subjects, urlopen=urllib.request.urlopen):
    """DeleteUser (user service v2) for each subject that is a member: (deleted, already gone). A machine user (a
    workload principal), a user holding any project grant (staff: Admin, Operator) or any Zitadel membership (a
    manager of the instance, an organization or a project) fails the task before anything is deleted from it, so a run started with
    someone else's subject deletes nobody it should not. Zitadel finds its instance by the issuer's host, as
    Login V2 calls it in the service's task."""
    headers = {"Authorization": f"Bearer {token}", "Host": issuer_host, "X-Forwarded-Proto": "https",
               "Content-Type": "application/json"}

    def call(method, path, body=None):
        request = urllib.request.Request(f"{zitadel_url}{path}", method=method, headers=headers,
                                         data=None if body is None else json.dumps(body).encode())
        with urlopen(request, timeout=30) as response:
            return json.loads(response.read() or b"{}")

    deleted = absent = 0
    for subject in subjects:
        if not subject.isdigit():
            raise RuntimeError("a subject is not a Zitadel user id")
        try:
            user = call("GET", f"/v2/users/{subject}").get("user") or {}
            if "human" not in user:
                raise RuntimeError("a subject is not a human user: refused")
            # A project grant (staff: Admin, Operator), then every Zitadel management role the user holds anywhere
            # (instance, organization, project, project grant; ListUserMemberships).
            for path, body, what in (
                    ("/management/v1/users/grants/_search", {"queries": [{"userIdQuery": {"userId": subject}}]},
                     "a project grant (staff)"),
                    (f"/management/v1/users/{subject}/memberships/_search", {}, "a Zitadel membership")):
                if call("POST", path, body).get("result"):
                    raise RuntimeError(f"a subject holds {what}: refused")
            call("DELETE", f"/v2/users/{subject}")
            deleted += 1
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise RuntimeError(f"Zitadel refused a call: HTTP {error.code}") from None
            absent += 1
    return deleted, absent


# ---------------------------------------------------------------- the asset


def count(due, waiting, results, photos, markers):
    """What a run would erase, counted while the contract's `delete` is false. Of what goes by age alone it counts the
    photos (the contract's delete_reason says from when the rest can go)."""
    return {"requests": len(due) + len(waiting), "members_waiting": len(waiting),
            "members_to_erase": len(set(due) - results),
            "photos_to_delete": len(photos), "markers_to_delete": markers}


def run_tags(platform):
    erase = platform["privacy"]["erase"]
    size = platform["collect"]["size_classes"][erase["size"]]
    role = (f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{erase['role']}")
    return {"ecs/task_overrides": json.dumps({"taskRoleArn": role}), "ecs/cpu": str(size["cpu"]),
            "ecs/memory": str(size["memory"]), collect_lane.KIND_TAG: KIND}


def definitions(platform=None, terms=None):
    """The erasure asset and its automation sensor, or nothing while the member service does not run."""
    from dagster import (AssetKey, AutomationCondition, AutomationConditionSensorDefinition, Definitions, Field,
                         MaterializeResult, asset, define_asset_job)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    if not enabled(platform):
        return Definitions()
    terms = terms or retention()
    bucket, entries = platform["audit"]["bucket"], terms["ledger"]
    key = AssetKey(["privacy", "erasure"])

    @asset(key=key, group_name=KIND, kinds={"postgres", "s3"},
           # A person's order alone fills these (run_config); the cron's run gives none.
           config_schema={"erase_now": Field([str], default_value=[]), "ordered_by": Field(str, default_value=""),
                          "reason": Field(str, default_value="")},
           automation_condition=AutomationCondition.on_cron(*collect_lane.cron_of(platform["privacy"]["erase"]["beat"])),
           description="Every leaving in the erasure ledger, erased again from the member store, its listings and Zitadel "
                       "(config/privacy-retention.contract.json).")
    def privacy_erasure(context):
        import boto3

        session = boto3.Session(region_name=platform["region"])
        s3 = session.client("s3")
        now = datetime.datetime.now(datetime.timezone.utc)
        requests, results = ledger(s3, bucket, entries)
        order = context.op_execution_context.op_config
        strangers = set(order["erase_now"]) - set(requests)
        if strangers:
            raise RuntimeError(f"{len(strangers)} of erase_now never asked to leave (the ledger holds no request): nothing "
                               "is erased; the member leaves first")
        due, waiting = split(requests, results | set(order["erase_now"]), now, terms["after_leave_days"])
        deadline = terms["after_leave_days"] + terms["request_deadline_days"]
        listing_url = database_url(session.client("secretsmanager"), platform, "listing_eraser")
        listing_days = kept(terms, "listing")
        sqs = session.client("sqs")
        if not platform["privacy"]["erase"]["delete"]:
            found = count(due, waiting, results, customer_photos(platform, listing_photos(listing_url, listing_days)),
                          delete_stale_markers(session, platform, lambda: shown_photos(listing_url), context.run_id, sqs,
                                               delete=False))
            context.log.info(f"privacy/erasure counted alone: {json.dumps(found)}")
            late = overdue(requests, results, set(), now, deadline)
            if late:
                raise RuntimeError(f"{len(late)} leaving(s) past the {deadline}-day deadline wait for "
                                   "privacy.erase.delete")
            return MaterializeResult(metadata=found)
        answers = erase_members(due, waiting, database_url(session.client("secretsmanager"), platform),
                                kept(terms, "member"), contact_keys(platform), member_papers(platform),
                                at_once(terms), order)
        known = {member for member, line in answers.items() if "skipped" not in line}
        lines = {member: answers[member] for member in due}
        erased = known & set(due)
        photos = listing_photos(listing_url, listing_days)
        # A key under no photo prefix is no customer photo of this store (an old import's shared key): left, counted.
        ours = customer_photos(platform, photos)
        purge(sqs, platform, ours)
        delete_photos(session, platform, ours, context.run_id)
        closed = erase_owners(sorted(known), listing_url, listing_days)
        markers = delete_stale_markers(session, platform, lambda: shown_photos(listing_url), context.run_id, sqs)
        subjects = sorted(line["zitadel_sub"] for line in lines.values() if changed(line, results))
        if subjects:
            delete_users(session.client("stepfunctions"), platform, subjects)
        written = record(s3, bucket, entries, lines, results, now)
        unknown = len(answers) - len(known)
        late = overdue(requests, results, erased, now, deadline)
        if unknown or late:
            raise RuntimeError(f"{unknown} leaving(s) of a member the store does not know, {len(late)} past the "
                               f"{deadline}-day deadline unerased")
        return MaterializeResult(metadata={"requests": len(requests), "members_waiting": len(waiting),
                                           "papers_at_once": sum(line.get("papers", 0) for line in answers.values()),
                                           "erased": len(erased), "skipped": unknown, "results_written": len(written),
                                           "listings_closed": closed["listings_closed"],
                                           "listings_expired": closed["listings_expired"],
                                           "reports_expired": closed["reports_expired"],
                                           "photos_deleted": len(ours), "photos_elsewhere": len(photos) - len(ours),
                                           "markers_deleted": markers})

    sensor = AutomationConditionSensorDefinition(
        "privacy_erasure_automation", target=[key], run_tags=run_tags(platform),
        default_status=instigators.job_status(platform["privacy"]["erase"]),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description="Starts privacy/erasure on its cron with its run's role and size.")
    job = define_asset_job(JOB, selection=[key], run_tags=run_tags(platform), description=(
        "The erasure run by hand: after a restore, before traffic comes back, or for members who asked not to wait."))
    return Definitions(assets=[privacy_erasure], sensors=[sensor], jobs=[job])


if __name__ == "__main__":
    if sys.argv[1:] != ["delete-subjects"]:
        sys.exit(f"usage: {sys.argv[0]} delete-subjects")
    _names = collect_lane.contract()["privacy"]["erase"]
    _subjects = [each for each in os.environ.get(_names["subjects_env"], "").split(",") if each]
    _deleted, _absent = delete_subjects(os.environ["ZITADEL_URL"], os.environ["ISSUER_HOST"], os.environ["ADMIN_TOKEN"],
                                        _subjects)
    print(f"privacy erasure: {_deleted} Zitadel user(s) deleted, {_absent} already gone")
