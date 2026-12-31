"""The audit chain on AWS, in this code location: two assets, defined only while the contract's
`audit.enabled` is true (the switch PR turns it on with the host's audit_import and audit_digest off).

- `audit/import`, daily (`audit.import.beat`): reads CloudTrail's event history (LookupEvents) in each of
  `audit.cloudtrail.regions` for write events by people and CI (§2), and the GitHub events the audit-events workflow
  wrote under the bucket's `audit.github_prefix` (merged pull requests, aws-apply runs), from the last run's end less
  the overlap (90 days the first time), and hands them to the publisher's import-audit-events as one events file
  (FOUNDATION_AUDIT_EVENTS_FILE); the importer appends them through audit.append, each row once.
- `audit/digest`, hourly (`audit.digest.beat`): prepare-audit-digest, then each digest not there yet goes with its rows
  into the record's locked copy in the audit bucket (`audit.copy`), then the pinned cosign
  signs each pending digest with the KMS witness key (`awskms:///<alias>`, the key never leaves KMS) into the public
  Rekor log, then record-audit-digest keeps each bundle; the first run of each week also verifies every kept bundle
  against a declared key (the KMS key, or a retired one under config/audit-witness-keys) and the whole copy against the
  record.

Each run carries its own role (infra/aws-base audit.tf) under the run path and reads the audit writer's database secret,
which logs in as foundation_audit_importer (§4).
"""

import datetime
import functools
import json
import os
import pathlib
import re
import subprocess
import tempfile

from foundation_dagster import collect_lane

KIND = "audit"
COSIGN = "/usr/local/bin/cosign"
RETIRED_KEYS = collect_lane.PLATFORM_ROOT / "config" / "audit-witness-keys"
EVENTS_CONTRACT = collect_lane.PLATFORM_ROOT / "config" / "audit-events.contract.json"
CREATE = ("Create", "Run", "Allocate", "Register", "Import", "Issue", "Request", "Copy", "Add")
REMOVE = ("Delete", "Remove", "Terminate", "Deregister", "Release", "Detach", "Revoke", "Disassociate", "Disable",
          "ScheduleKeyDeletion")


# ---------------------------------------------------------------- what an event becomes


def name(text):
    """A name in the characters the chain's actor shapes allow (the migration's CHECK), 2 to 64 of them."""
    cleaned = re.sub(r"[^A-Za-z0-9+=,.@_-]", "_", str(text or "unknown"))[:64]
    return cleaned if len(cleaned) >= 2 else cleaned + "_"


def actor(identity, ci_paths, quiet_roles=lambda path, role: False):
    """(actor_external, actor_kind) of a CloudTrail userIdentity the chain keeps (§2), or None for what it leaves out:
    AWS services (their own identity, or a service-linked role) and the platform's own workload roles (`quiet_roles`),
    whose work Dagster's run records hold. Any other role session is kept, as unlinked: a role nobody declared is
    exactly what the chain should show (fail closed)."""
    kind = identity.get("type")
    if kind == "Root":
        return f"aws-root:{identity['accountId']}", "unlinked"
    if kind == "IAMUser":
        return f"aws-user:{name(identity['userName'])}", "unlinked"
    if kind != "AssumedRole":
        # Another account's principal, a web or SAML identity: kept under its kind (fail closed).
        return None if kind == "AWSService" else (f"aws-role:{name(kind)}/{name(identity.get('principalId'))}", "unlinked")
    issuer = identity.get("sessionContext", {}).get("sessionIssuer", {})
    role_arn = issuer.get("arn", "")
    session = identity.get("arn", "").rsplit("/", 1)[-1]
    tail = role_arn.split(":role/", 1)[-1]
    path = "/" + tail.rsplit("/", 1)[0] + "/" if "/" in tail else "/"
    role = issuer.get("userName", "")
    if path.startswith("/aws-reserved/sso.amazonaws.com/"):
        person = identity.get("onBehalfOf", {}).get("userId")
        return (f"aws-sso:{person}", "unlinked") if person else (f"aws-role:{name(role)}/{name(session)}", "unlinked")
    if role == "OrganizationAccountAccessRole" and path == "/":
        return f"aws-role:{name(role)}/{name(session)}", "unlinked"
    if path in ci_paths:
        return f"aws-role:{name(role)}/{name(session)}", "service"
    if path.startswith("/aws-service-role/") or quiet_roles(path, role):
        return None
    return f"aws-role:{name(role)}/{name(session)}", "unlinked"


def operation(name):
    if name.startswith(CREATE):
        return "create"
    if name.startswith(REMOVE):
        return "remove"
    return "modify"


def workload_roles(platform):
    """The platform's own workload roles, left out (§2): the run roles under the run path and the stack's service roles
    (`<project>-*` at the root path), which only the CI apply makes (and that is recorded)."""
    run_path, prefix = platform["ecs"]["run_role_path"], f"{platform['tags']['project']}-"
    return lambda path, role: path == run_path or (path == "/" and role.startswith(prefix))


def cloudtrail_event(record, resources, ci_paths, access_events, quiet_roles=lambda path, role: False):
    """The chain's event for one CloudTrail record (its CloudTrailEvent, parsed) or None (§2). Only what names the
    change is kept: the service, the call, the region, the resources CloudTrail lists and an error code; never the
    request's parameters, which can carry a value nobody should keep."""
    if record.get("readOnly") or record.get("eventName") in access_events:
        return None
    who = actor(record.get("userIdentity", {}), ci_paths, quiet_roles)
    if who is None:
        return None
    error = record.get("errorCode")
    refused = bool(error) and ("AccessDenied" in error or "Unauthorized" in error)
    names = [entry.get("ResourceName") for entry in resources or [] if entry.get("ResourceName")]
    return {
        "source": "aws",
        "source_event_id": f"cloudtrail:{record['eventID']}",
        "occurred_at": record["eventTime"],
        "action": "aws.change",
        "actor_kind": who[1],
        "actor_external": who[0],
        "object_type": "aws_resource",
        "object_id": (names[0] if names else f"{record['eventSource']}:{record['eventName']}")[:300],
        "after": {"event_source": record["eventSource"], "event_name": record["eventName"],
                  "operation": operation(record["eventName"]), "region": record.get("awsRegion"),
                  "resources": names[:20]},
        "applied_via_kind": "api",
        "applied_via_ref": f"{record['eventSource']}:{record['eventName']}"[:200],
        "result": "refused" if refused else "failed" if error else "succeeded",
        # The code only: an error message can echo a request's value, and the chain cannot forget.
        "error": error[:200] if error else None,
        "pull_request": None,
    }


def github_events(key, body):
    """The chain's events for one object the audit-events workflow wrote (§2): a merged pull request is one `github`
    event; an aws-apply run is one `deploy` event and one more for each pull request it shipped."""
    if body.get("kind") == "pull_request":
        merger = body.get("merged_by")  # who merged it, or nobody named: never its author in its place
        return [{
            "source": "github",
            "source_event_id": f"pr:{body['number']}:merged",
            "occurred_at": body["merged_at"],
            "action": "github.pull_request_merged",
            "actor_kind": "unlinked",
            "actor_external": f"github:{merger['id']}" if merger else None,
            "object_type": "pull_request",
            "object_id": str(body["number"]),
            "after": {"commit": body.get("merge_commit_sha"), "base": body.get("base")},
            "applied_via_kind": "pull_request",
            "applied_via_ref": str(body["number"]),
            "result": "succeeded",
            "error": None,
            "pull_request": body["number"],
        }]
    if body.get("kind") != "deploy":
        raise ValueError(f"{key} is neither a pull request nor a deploy")
    run = f"aws-apply:{body['run_id']}-{body['run_attempt']}"
    result = {"success": "succeeded", "failure": "failed"}.get(body.get("conclusion"), "refused")
    action = {"succeeded": "deploy.succeeded", "failed": "deploy.failed"}.get(result, "deploy.refused")
    who = body.get("actor")
    common = {"source": "deploy", "occurred_at": body["finished_at"], "action": action, "actor_kind": "system", "actor_external": f"github:{who['id']}" if who else None,
              "applied_via_kind": "deploy", "applied_via_ref": body["head_sha"], "result": result}
    events = [{**common, "source_event_id": run, "object_type": "commit", "object_id": body["head_sha"],
               "after": {"run": body["url"], "since": body.get("since_sha")},
               "error": None if result == "succeeded" else f"aws-apply concluded {body.get('conclusion')}",
               "pull_request": None}]
    for number in body.get("shipped") or []:
        events.append({**common, "source_event_id": f"{run}:pr:{number}", "object_type": "pull_request",
                       "object_id": str(number), "after": {"commit": body["head_sha"]}, "error": None,
                       "pull_request": number})
    return events


# ---------------------------------------------------------------- reading the sources


def window(last_until, now, cloudtrail):
    """The span a run reads, ending the overlap before now: an event can reach the history some minutes after its call,
    so a run never claims the last minutes, and the next starts from this end less the overlap again (a row read twice
    is one row). The history's first days the first time."""
    lag = datetime.timedelta(minutes=cloudtrail["overlap_minutes"])
    until = now - lag
    if last_until is None:
        return now - datetime.timedelta(days=cloudtrail["first_days"]), until
    return datetime.datetime.fromisoformat(last_until) - lag, until


def read_cloudtrail(session, audit, ci_paths, quiet_roles, since, until):
    events = []
    cloudtrail = audit["cloudtrail"]
    from botocore.config import Config

    for region in cloudtrail["regions"]:
        # LookupEvents allows two calls a second per region: the adaptive mode waits when AWS says so.
        client = session.client("cloudtrail", region_name=region, config=Config(retries={"mode": "adaptive"}))
        pages = client.get_paginator("lookup_events").paginate(
            LookupAttributes=[{"AttributeKey": "ReadOnly", "AttributeValue": "false"}], StartTime=since, EndTime=until)
        for page in pages:
            for entry in page["Events"]:
                event = cloudtrail_event(json.loads(entry["CloudTrailEvent"]), entry.get("Resources"),
                                         ci_paths, set(cloudtrail["access_events"]), quiet_roles)
                if event is not None:
                    events.append(event)
    return events


def read_github(session, audit, since):
    """Every object written since `since` (all of them the first time), as the chain's events."""
    s3 = session.client("s3")
    events = []
    for page in s3.get_paginator("list_objects_v2").paginate(Bucket=audit["bucket"], Prefix=audit["github_prefix"]):
        for entry in page.get("Contents", []):
            if since is not None and entry["LastModified"] < since:
                continue
            body = json.loads(s3.get_object(Bucket=audit["bucket"], Key=entry["Key"])["Body"].read())
            events.extend(github_events(entry["Key"], body))
    return events


# ---------------------------------------------------------------- the staff's access record, reviewed

STAFF_ACCESS = "staff_access_in_order"
# Every event of a staff member's own carries `address` (foundation-shared-kernel staff_address.rs), and no other does.
STAFF_EVENTS = ("SELECT actor_subject, action, object_id, after FROM audit.event WHERE occurred_at >= %s "
                "AND source IN ('member', 'listing') AND jsonb_exists(after, 'address')")


def reviewed(rows, most_seen):
    """(what is out of order, the counts) of the staff events `rows` (STAFF_EVENTS). The counts and findings name no
    person and no address: they go to Slack and Dagster's pages, the record itself stays in the database."""
    seen, places, unknown, sign_ins = {}, set(), 0, 0
    for subject, action, object_id, after in rows:
        person = seen.setdefault(subject.removeprefix("staff:"), set())
        unknown += after["address"] is None
        # Asked without the console's word, the edge names one address and there is no `through`.
        places.add(after.get("through"))
        sign_ins += action == "staff.sign_in"
        if not action.startswith("staff.sign_"):
            many = after.get("member_ids") or after.get("seen")
            if isinstance(many, dict):  # the ids of the rows an answer listed, by what they are of
                many = max(many.values(), key=len, default=None)
            person.update(many if isinstance(many, list) else [object_id])
    most = max(map(len, seen.values()), default=0)
    findings = [text for wrong, text in (
        (unknown, f"{unknown} staff event(s) have no address"),
        (len(places) > 1, f"staff requests came through {len(places)} places, not the console's alone"),
        (most > most_seen, f"one staff member saw {most} members, listings and reports, over {most_seen}"),
    ) if wrong]
    return findings, {"staff": len(seen), "sign_ins": sign_ins, "events": len(rows), "most_seen_by_one": most}


def asked(url, sql, *values):
    import psycopg2

    connection = psycopg2.connect(url, connect_timeout=10)
    try:
        with connection.cursor() as cursor:
            cursor.execute(sql, values)
            return cursor.fetchall()
    finally:
        connection.close()


# ---------------------------------------------------------------- the record's copy outside the database


def copied(s3, audit):
    """The digests of the copy, each with its object's MD5 (the ETag of an object put whole under SSE-S3). A locked object is
    never deleted or changed, only covered by a marker or another version: one that is, is refused by name."""
    prefix, found, covered = audit["copy"]["prefix"], {}, set()
    for page in s3.get_paginator("list_object_versions").paginate(Bucket=audit["bucket"], Prefix=prefix):
        for entry in [*page.get("Versions", []), *page.get("DeleteMarkers", [])]:
            number = int(entry["Key"].removeprefix(prefix).removesuffix(".jsonl"))
            if number in found:
                covered.add(number)
            found[number] = entry.get("ETag", "").strip('"')
    covered |= {number for number, md5 in found.items() if not md5}
    if covered:
        raise RuntimeError(f"the audit copy of digest(s) {sorted(covered)} was covered by another version or a delete marker")
    return found


def ahead(found, ask):
    """Refuses to go on from a record older than its copy: the next digest would be another of a number the copy has."""
    [(last,)] = ask("SELECT coalesce(max(digest_no), 0) FROM audit.digest")
    if max(found, default=0) > last:
        raise RuntimeError(f"the record ends at digest {last} and its copy at {max(found)}: the database was put back to an "
                           "earlier time, and the rollout's migrate step puts back what it lost")


def copy(s3, audit, found, ask, now, whole):
    """Puts every digest the copy lacks there with its rows, oldest first, so that the copy is always the record's beginning;
    `whole` first holds every object there against what the record says now."""
    if whole:
        differ = [number for number, md5 in ask("SELECT digest_no, md5(audit.digest_object(digest_no)) FROM audit.digest")
                  if found.get(number, md5) != md5]
        if differ:
            raise RuntimeError(f"digest(s) {differ} of the record are not what their locked copy says")
    until = now + datetime.timedelta(days=audit["copy"]["locked_days"])
    missing = [number for number, in ask("SELECT digest_no FROM audit.digest ORDER BY digest_no") if number not in found]
    for number in missing:
        [(text,)] = ask("SELECT audit.digest_object(%s)", number)
        s3.put_object(Bucket=audit["bucket"], Key=f"{audit['copy']['prefix']}{number}.jsonl", Body=text.encode(),
                      ContentType="application/x-ndjson", IfNoneMatch="*", ChecksumAlgorithm="SHA256",
                      ObjectLockMode="COMPLIANCE", ObjectLockRetainUntilDate=until)
    return len(missing)


# ---------------------------------------------------------------- the runs


def run_tags(platform, which):
    return collect_lane.task_tags(platform, platform["audit"][which]["size"], KIND, platform["audit"][which]["role"])


def environment(url, **extra):
    return {collect_lane.env_name("RUNTIME_ENV"): "production", collect_lane.env_name("EXECUTION_CONTEXT"): "service",
            "FOUNDATION_AUDIT_EVENTS_CONTRACT": str(EVENTS_CONTRACT), "DATABASE_URL": url, **extra}


def publisher(command, env, log):
    program = os.environ.get("FOUNDATION_PLATFORM_PUBLISHER_BIN", collect_lane.PUBLISHER)
    done = subprocess.run([program, command], env={**os.environ, **env}, capture_output=True, text=True, check=False)
    for line in (done.stdout + done.stderr).splitlines():
        log(collect_lane.redact(line))
    if done.returncode != 0:
        raise RuntimeError(f"{command} exited {done.returncode}")
    return done.stdout


def declared_keys(platform):
    """Every key a kept bundle may verify against: the KMS witness key, then each retired one (§3)."""
    retired = sorted(str(path) for path in RETIRED_KEYS.glob("*.pub")) if RETIRED_KEYS.is_dir() else []
    return [f"awskms:///{platform['audit']['witness_key_alias']}", *retired]


def witness(directory, platform, log, cosign=COSIGN, run=subprocess.run):
    """Signs each pending digest, oldest first, into Rekor; stops at the first that fails (it stays pending for the next
    run, as the host's audit-witness.sh). On the weekly check every kept bundle must verify against a declared key."""
    key = f"awskms:///{platform['audit']['witness_key_alias']}"
    verify = directory / "verify"
    checked = 0
    for text in sorted(verify.glob("*.txt")) if verify.is_dir() else []:
        bundle = text.with_suffix(".bundle.json")
        if not any(run([cosign, "verify-blob", "--key", each, "--bundle", str(bundle), str(text)],
                       capture_output=True, check=False).returncode == 0 for each in declared_keys(platform)):
            raise RuntimeError(f"digest {text.stem} does not verify against Rekor with any declared key")
        checked += 1
    witnessed = 0
    pending = directory / "pending"
    numbers = sorted(int(path.stem) for path in pending.glob("*.txt") if path.stem.isdigit()) if pending.is_dir() else []
    for number in numbers:
        bundle = pending / f"{number}.bundle.json"
        done = run([cosign, "sign-blob", "--yes", "--key", key, "--bundle", str(bundle), str(pending / f"{number}.txt")],
                   capture_output=True, check=False)
        if done.returncode != 0:
            bundle.unlink(missing_ok=True)
            log(f"digest {number} was not witnessed; it stays pending for the next run")
            break
        witnessed += 1
    return {"verified": checked, "witnessed": witnessed, "pending": len(numbers)}


def weekly(now):
    """The week's first digest run (Monday, the hour after midnight UTC) also verifies every kept bundle."""
    return now.weekday() == 0 and now.hour == 0


def definitions(platform=None):
    """The two audit assets and their automation sensor, or nothing while `audit.enabled` is false."""
    from dagster import (AssetCheckResult, AssetCheckSpec, AssetKey, AutomationCondition,
                         AutomationConditionSensorDefinition, Definitions, MaterializeResult, asset)

    from foundation_dagster import instigators

    platform = platform or collect_lane.contract()
    audit = platform.get("audit") or {}
    if not audit.get("enabled"):
        return Definitions()
    ci_paths = {platform["ci"]["path"], platform["ci"]["root"]["path"]}
    import_key, digest_key = AssetKey(["audit", "import"]), AssetKey(["audit", "digest"])

    @asset(key=import_key, group_name=KIND, kinds={"postgres"},
           freshness_policy=instigators.each_beat(audit["import"]["beat"]),
           automation_condition=AutomationCondition.on_cron(*collect_lane.cron_of(audit["import"]["beat"])),
           check_specs=[AssetCheckSpec(STAFF_ACCESS, asset=import_key, description=(
               "What staff saw since the last run is in order (contract audit.staff_access)."))],
           description="CloudTrail's changes and GitHub's merged pull requests and deploys, into the audit chain "
                       ".")
    def audit_import(context):
        import boto3

        event = context.instance.get_latest_materialization_event(import_key)
        metadata = event.asset_materialization.metadata if event is not None and event.asset_materialization else {}
        last = getattr(metadata.get("read_until"), "value", None)
        now = datetime.datetime.now(datetime.timezone.utc)
        since, until = window(last, now, audit["cloudtrail"])
        session = boto3.Session(region_name=platform["region"])
        events = read_cloudtrail(session, audit, ci_paths, workload_roles(platform), since, until)
        events += read_github(session, audit, None if last is None else since)
        mark = until.isoformat()
        with tempfile.TemporaryDirectory() as scratch:
            path = pathlib.Path(scratch) / "events.json"
            path.write_text(json.dumps({"events": events, "cursors": {"aws": mark, "github": mark, "deploy": mark}}),
                            encoding="utf-8")
            url = collect_lane.database_url(session.client("secretsmanager"), platform, "audit_importer")
            publisher("import-audit-events", environment(url, FOUNDATION_AUDIT_EVENTS_FILE=str(path)), context.log.info)
        findings, looked = reviewed(asked(url, STAFF_EVENTS, since), audit["staff_access"]["most_seen"])
        counts = {source: sum(1 for each in events if each["source"] == source) for source in ("aws", "github", "deploy")}
        return MaterializeResult(
            metadata={"read_until": mark, "read_since": since.isoformat(), **counts},
            check_results=[AssetCheckResult(check_name=STAFF_ACCESS, passed=not findings,
                                            metadata={**looked, "findings": "; ".join(findings)})])

    @asset(key=digest_key, group_name=KIND, kinds={"postgres"},
           freshness_policy=instigators.each_beat(audit["digest"]["beat"]),
           automation_condition=AutomationCondition.on_cron(*collect_lane.cron_of(audit["digest"]["beat"])),
           description="The hourly digest of the audit chain, copied with its rows to the locked place and witnessed in "
                       "Rekor with the KMS key.")
    def audit_digest(context):
        import boto3

        session = boto3.Session(region_name=platform["region"])
        url = collect_lane.database_url(session.client("secretsmanager"), platform, "audit_importer")
        now = datetime.datetime.now(datetime.timezone.utc)
        s3, ask = session.client("s3"), functools.partial(asked, url)
        found = copied(s3, audit)
        ahead(found, ask)
        with tempfile.TemporaryDirectory() as scratch:
            directory = pathlib.Path(scratch)
            extra = {"RUNTIME_DIRECTORY": scratch, **({"FOUNDATION_AUDIT_VERIFY_ALL": "1"} if weekly(now) else {})}
            publisher("prepare-audit-digest", environment(url, **extra), context.log.info)
            added = copy(s3, audit, found, ask, now, weekly(now))
            os.environ.setdefault("AWS_REGION", platform["region"])
            os.environ["HOME"] = scratch  # cosign keeps Sigstore's trust root under $HOME/.sigstore
            outcome = witness(directory, platform, context.log.info)
            if outcome["witnessed"]:
                publisher("record-audit-digest", environment(url, RUNTIME_DIRECTORY=scratch), context.log.info)
        if outcome["witnessed"] < outcome["pending"]:
            raise RuntimeError(f"{outcome['pending'] - outcome['witnessed']} digest(s) stay pending for the next run")
        return MaterializeResult(metadata={**outcome, "copied": added})

    sensors = [AutomationConditionSensorDefinition(
        f"audit_{which}_automation", target=[key], run_tags=run_tags(platform, which),
        default_status=instigators.job_status(audit[which]),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Starts audit/{which} on its cron with its run's role and size.")
        for which, key in (("import", import_key), ("digest", digest_key))]
    return Definitions(assets=[audit_import, audit_digest], sensors=sensors)
