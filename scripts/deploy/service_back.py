#!/usr/bin/env python3
"""Put the platform's services back on what they ran before, from a runner of GitHub's.

    service_back.py <commit>                    every service, on what it ran under that release (service-back.yml)
    service_back.py --since <time> <service>    one service, on what it ran until its first deployment after that time
                                                (infra/aws identity.tf, when the sign-in it just deployed fails)

What it does and leaves is orchestration/foundation_dagster/service_back.py's. The next deploy takes the first way and
service-back.yml away, once the word `back` has put the services back in production: until then this is the way that is known.
"""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "scripts" / "ci"), str(ROOT / "platforms/foundation-platform/orchestration/foundation_dagster")]
import release_before  # noqa: E402
import service_back as platform  # noqa: E402


def ecs(call: str, **parameters) -> dict:
    command = ["aws", "--region", platform.CONTRACT["region"], "--output", "json", "--no-paginate", "ecs", call.replace("_", "-"),
               "--cli-input-json", json.dumps(parameters)]
    return json.loads(subprocess.run(command, stdout=subprocess.PIPE, text=True, encoding="utf-8", check=True).stdout or "{}")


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
            platform.put_back(ecs, [service], since)
        case [commit]:
            since = left(commit)
            platform.put_back(ecs, platform.services(ecs), since)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
