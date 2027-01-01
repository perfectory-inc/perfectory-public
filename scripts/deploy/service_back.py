#!/usr/bin/env python3
"""Put the platform's services back on what they ran before, with the database as it is.

    service_back.py <commit>                    every service, on what it ran under that release (aws-apply.yml `back_to`)
    service_back.py --since <time> <service>    one service, on what it ran until its first deployment after that time
                                                (infra/aws identity.tf, when the sign-in it just deployed fails)

ECS itself rolls back only a deployment that has not completed. The database stays because the release before was tested
on this one (ci.yml `foundation-db-before`), so one change of the database back and no further. The lanes, the front and
what a role may do stay too. infra/aws keeps the definitions a service ran (`skip_destroy`).

Main still names the newer release, so a revert there comes next, and its release applies. Until then the daily apply stops
rather than bring the newer one back (aws-stack.py `put_back`).
"""

from __future__ import annotations

import datetime
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "ci"))
import release_before  # noqa: E402

CONTRACT = json.loads((ROOT / "platforms/foundation-platform/config/aws-platform.contract.json").read_text(encoding="utf-8"))
CLUSTER = CONTRACT["ecs"]["cluster"]


def ecs(*arguments: str) -> dict:
    command = ["aws", "--region", CONTRACT["region"], "--output", "json", "ecs", *arguments]
    return json.loads(subprocess.run(command, stdout=subprocess.PIPE, text=True, encoding="utf-8", check=True).stdout or "{}")


def services() -> list[str]:
    """What answers people. Dagster's own (`dagster-...`, `code-...`) stay with the lanes, which run the newer release."""
    names = [arn.rsplit("/", 1)[1] for arn in ecs("list-services", "--cluster", CLUSTER)["serviceArns"]]
    return [name for name in names if name.startswith(CONTRACT["tags"]["project"])]


def ran_before(service: str, since: str) -> str | None:
    """The task definition `service` ran when `since` came: what its first deployment after it replaced, however that
    one ended. None when there was none, or when it made the service."""
    deployed = ecs("list-service-deployments", "--cluster", CLUSTER, "--service", service,
                   "--created-at", f"after={since}", "--max-results", "100")["serviceDeployments"]
    if not deployed:
        return None
    first = min(deployed, key=lambda each: datetime.datetime.fromisoformat(each["createdAt"]))
    [deployment] = ecs("describe-service-deployments", "--service-deployment-arns", first["serviceDeploymentArn"])["serviceDeployments"]
    if not deployment.get("sourceServiceRevisions"):
        return None
    replaced = deployment["sourceServiceRevisions"][0]["arn"]
    return ecs("describe-service-revisions", "--service-revision-arns", replaced)["serviceRevisions"][0]["taskDefinition"]


def put_back(names: list[str], since: str) -> None:
    before = {name: definition for name in names if (definition := ran_before(name, since))}
    if not before:
        sys.exit(f"::error::nothing to put back: none of {', '.join(names)} was deployed after {since}")
    for service, definition in before.items():
        ecs("update-service", "--cluster", CLUSTER, "--service", service, "--task-definition", definition)
        print(f"{service} goes back to {definition.rsplit('/', 1)[-1]}", flush=True)
    ecs("wait", "services-stable", "--cluster", CLUSTER, "--services", *before)
    runs = {each["serviceName"]: each["taskDefinition"]
            for each in ecs("describe-services", "--cluster", CLUSTER, "--services", *before)["services"]}
    if stayed := [service for service, definition in before.items() if runs[service] != definition]:
        sys.exit(f"::error::{', '.join(stayed)} did not start on the definition before, so ECS kept the one it ran")


def left(commit: str) -> str:
    """When production left release `commit`: the start of the first apply of the release after it."""
    commit = release_before.run("git", "rev-parse", "--verify", f"{commit}^{{commit}}", root=ROOT).strip()
    moves = list(release_before.applied_on_main())
    at = next((at for at, (release, _, ended) in enumerate(moves) if release == commit and ended == "success"), 0)
    if at == 0:
        ran = " ".join(dict.fromkeys(release[:10] for release, _, _ in moves))
        sys.exit(f"::error::{commit[:10]} is no release before the one production runs. The newest first: {ran}")
    (newest, _, _), (after, since, _) = moves[0], moves[at - 1]
    if release_before.run("git", "diff", "--name-only", after, newest, "--", *release_before.DATABASE, root=ROOT):
        sys.exit(f"::error::the database changed again after {after[:10]}, so {commit[:10]} was never tested on this one")
    return since


def main() -> None:
    match sys.argv[1:]:
        case ["--since", since, service]:
            put_back([service], since)
        case [commit]:
            since = left(commit)
            put_back(services(), since)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
