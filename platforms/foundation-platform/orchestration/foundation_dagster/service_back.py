#!/usr/bin/env python3
"""Put the services that answer people back on what they ran under an earlier release, with the database as it is: the
task of the word `back` (infra/say; infra/aws says.tf).

    service_back.py <commit>

ECS itself rolls back only a deployment that has not completed. The database stays because the release before was tested
on this one (ci.yml `foundation-db-before`), so one change of the database back and no further. The lanes, the front and
what a role may do stay too. infra/aws keeps the definitions a service ran (`skip_destroy`).

Which release moved production when is read from the records each apply leaves (scripts/deploy/aws-stack.py `moving`),
since GitHub may be what is down. Main still names the newer release, so a revert there comes next, and its release
applies. Until then the daily apply stops rather than bring the newer one back (aws-stack.py `put_back`).
"""

from __future__ import annotations

import datetime
import json
import pathlib
import sys
import time
from collections.abc import Callable

CONTRACT = json.loads((pathlib.Path(__file__).resolve().parents[2] / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
CLUSTER = CONTRACT["ecs"]["cluster"]
# An answer of ECS's: the call as boto3 names it, and its parameters.
Ecs = Callable[..., dict]
# How far back a release is looked for, and how long the services may take to stand.
DAYS = 60
TRIES, PAUSE = 60, 15


def at(moment: str | datetime.datetime) -> datetime.datetime:
    return moment if isinstance(moment, datetime.datetime) else datetime.datetime.fromisoformat(moment)


def services(ecs: Ecs) -> list[str]:
    """What answers people. Dagster's own (`dagster-...`, `code-...`) stay with the lanes, which run the newer release."""
    names, page = [], {}
    while True:
        listed = ecs("list_services", cluster=CLUSTER, maxResults=100, **page)
        names += [arn.rsplit("/", 1)[1] for arn in listed["serviceArns"]]
        if not listed.get("nextToken"):
            return [name for name in names if name.startswith(CONTRACT["tags"]["project"])]
        page = {"nextToken": listed["nextToken"]}


def ran_before(ecs: Ecs, service: str, since: str) -> str | None:
    """The task definition `service` ran when `since` came: what its first deployment after it replaced, however that
    one ended. None when there was none, or when it made the service."""
    deployed = ecs("list_service_deployments", cluster=CLUSTER, service=service, createdAt={"after": since}, maxResults=100)["serviceDeployments"]
    if not deployed:
        return None
    first = min(deployed, key=lambda each: at(each["createdAt"]))
    [deployment] = ecs("describe_service_deployments", serviceDeploymentArns=[first["serviceDeploymentArn"]])["serviceDeployments"]
    if not deployment.get("sourceServiceRevisions"):
        return None
    replaced = deployment["sourceServiceRevisions"][0]["arn"]
    return ecs("describe_service_revisions", serviceRevisionArns=[replaced])["serviceRevisions"][0]["taskDefinition"]


def stand(ecs: Ecs, names: list[str]) -> dict[str, str]:
    """What each service runs once all of them stand: one deployment left, with every task it wants."""
    for _ in range(TRIES):
        # DescribeServices takes ten.
        found = [each for start in range(0, len(names), 10)
                 for each in ecs("describe_services", cluster=CLUSTER, services=names[start:start + 10])["services"]]
        if all(len(each["deployments"]) == 1 and each["runningCount"] == each["desiredCount"] for each in found):
            return {each["serviceName"]: each["taskDefinition"] for each in found}
        time.sleep(PAUSE)
    sys.exit(f"::error::the services did not stand within {TRIES * PAUSE // 60} minutes: look at the cluster {CLUSTER}")


def put_back(ecs: Ecs, names: list[str], since: str) -> None:
    before = {name: definition for name in names if (definition := ran_before(ecs, name, since))}
    if not before:
        sys.exit(f"::error::nothing to put back: none of {', '.join(names)} was deployed after {since}")
    for service, definition in before.items():
        ecs("update_service", cluster=CLUSTER, service=service, taskDefinition=definition)
        print(f"{service} goes back to {definition.rsplit('/', 1)[-1]}", flush=True)
    runs = stand(ecs, list(before))
    if stayed := [service for service, definition in before.items() if runs[service] != definition]:
        sys.exit(f"::error::{', '.join(stayed)} did not start on the definition before, so ECS kept the one it ran")


def moves(s3, today: datetime.date) -> list[dict]:
    """What the applies wrote of themselves, the newest first: {commit, database, began}, and `ended` once it did."""
    place, prefix = CONTRACT["says"]["bucket"], CONTRACT["says"]["moves_prefix"]
    pages = s3.get_paginator("list_objects_v2").paginate(Bucket=place, Prefix=prefix, StartAfter=f"{prefix}{today - datetime.timedelta(days=DAYS)}")
    keys = {each["Key"] for page in pages for each in page.get("Contents", [])}

    def read(key: str) -> dict:
        return json.loads(s3.get_object(Bucket=place, Key=key)["Body"].read())

    found = []
    for key in sorted((key for key in keys if not key.endswith(".done.json")), reverse=True):
        done = key.removesuffix(".json") + ".done.json"
        found.append(read(key) | (read(done) if done in keys else {}))
    return found


def left(moved: list[dict], commit: str) -> str:
    """When production left release `commit`: the start of the first apply of the release after it."""
    index = next((index for index, each in enumerate(moved) if each["commit"].startswith(commit) and each.get("ended") == "success"), 0)
    if index == 0:
        ran = " ".join(dict.fromkeys(each["commit"][:10] for each in moved)) or "none is written down"
        sys.exit(f"::error::{commit[:10]} is no release before the one production runs. The newest first: {ran}")
    newest, after = moved[0], moved[index - 1]
    if after["database"] != newest["database"]:
        sys.exit(f"::error::the database changed again after {after['commit'][:10]}, so {commit[:10]} was never tested on this one")
    return after["began"]


def main() -> None:
    import boto3

    [commit] = sys.argv[1:]
    client = boto3.client("ecs", region_name=CONTRACT["region"])
    moved = moves(boto3.client("s3", region_name=CONTRACT["region"]), datetime.datetime.now(datetime.UTC).date())
    since = left(moved, commit)
    if "ended" not in moved[0]:
        print(f"the apply of {moved[0]['commit'][:10]}, begun {moved[0]['began']}, has not said it ended: if it still runs, cancel it", flush=True)

    def ecs(call: str, **parameters) -> dict:
        return getattr(client, call)(**parameters)

    put_back(ecs, services(ecs), since)


if __name__ == "__main__":
    main()
