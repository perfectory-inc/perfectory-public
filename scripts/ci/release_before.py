#!/usr/bin/env python3
"""Check out the release production runs, on the database this change makes (ci.yml `foundation-db-before`).

A rollout migrates while the services of the release before still answer, and going back moves the code back over the
new schema. So the release's own database tests are run on the change's migrations and grants: a column it reads that
is gone, a right it needs that is taken, a value it writes that is now refused each fail there by name.

What it does not see: a row the release writes without a column the change just added. The column takes it, so only a
constraint on the column (`NOT NULL`, `CHECK`) refuses it, and then these tests do too.
"""

from __future__ import annotations

import itertools
import json
import subprocess
import sys
from collections.abc import Callable, Iterable, Iterator
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FOUNDATION = "platforms/foundation-platform"
# What makes the database (foundation-disposable-database's `production.rs` runs them in the rollout's order).
DATABASE = (
    f"{FOUNDATION}/migrations",
    f":(glob){FOUNDATION}/infra/aws-base/*.sql",
    f":(glob){FOUNDATION}/infra/compose/*.sql",
)
# The change's own way of running them: which tests this run leaves out (the profile `before`), and what runs the rest.
RUNS_THEM = (f"{FOUNDATION}/.config/nextest.toml", "tools/xtask")
RELEASE = "release.yml"
# The job of a release that moves the services to it: the stack's own, and aws-apply.yml's inside it.
MOVES = "Apply platform / Apply"


def run(*command: str, root: Path = ROOT, may_fail: bool = False) -> str:
    done = subprocess.run(command, cwd=root, stdout=subprocess.PIPE, text=True, encoding="utf-8", check=False)
    if done.returncode != 0 and not may_fail:
        sys.exit(f"::error::{' '.join(command[:3])} failed")
    return done.stdout


def moved(jobs: list[dict]) -> dict | None:
    """The job of a release's run that moved the services, or None while none of it did."""
    return next((job for job in jobs if job["name"] == MOVES and job["conclusion"] not in (None, "skipped")), None)


def applied(releases: Iterable[dict], jobs: Callable[[int], list[dict]]) -> Iterator[tuple[str, str, str]]:
    """The releases that reached the services, the newest first: each one's commit, when it began to move them, and how
    that ended."""
    for release in releases:
        if job := moved(jobs(release["databaseId"])):
            yield release["headSha"], job["started_at"], job["conclusion"]


def applied_on_main() -> Iterator[tuple[str, str, str]]:
    # One that has not ended counts too: the services may have moved while it still applies another stack.
    listed = run("gh", "run", "list", "--branch", "main", "--limit", "20", "--workflow", RELEASE, "--json", "databaseId,headSha")

    def jobs(release: int) -> list[dict]:
        return json.loads(run("gh", "api", f"repos/{{owner}}/{{repo}}/actions/runs/{release}/jobs?per_page=100"))["jobs"]

    return itertools.chain(applied(json.loads(listed), jobs), applied_apart(jobs))


def applied_apart(jobs: Callable[[int], list[dict]]) -> Iterator[tuple[str, str, str]]:
    """The releases applied by runs of their own, before one run built and applied: each chose the newest release there
    was. The next deploy takes this away, once a release of the one run is the one production runs."""
    listed = ("gh", "run", "list", "--branch", "main", "--limit", "20", "--workflow")
    releases = json.loads(run(*listed, RELEASE, "--status", "success", "--json", "headSha,updatedAt"))
    for apply in json.loads(run(*listed, "aws-apply.yml", "--json", "databaseId")):
        named = {job["name"]: job for job in jobs(apply["databaseId"])}
        job = named.get("Apply platform", {})
        if job.get("conclusion") in (None, "skipped"):
            continue
        chosen = named["Choose the release to apply"]["started_at"]
        found = next((release["headSha"] for release in releases if release["updatedAt"] <= chosen), None)
        if not found:
            return
        yield found, job["started_at"], job["conclusion"]


def running(moves: Iterable[tuple[str, str, str]]) -> str:
    """The commit the services run: the last release's that moved them. One that failed elsewhere still moved them, and one
    that failed there left the release before."""
    for commit, _, ended in moves:
        if ended == "success":
            return commit
    sys.exit(f"::error::the last runs of {RELEASE} do not say which release production runs")


def check_out(before: str, change: str = "HEAD", root: Path = ROOT) -> bool:
    """`before`'s code on the database of `change` merged with it, or False when that is `before`'s own database.
    Merged, because a branch that left main before the release lacks the migrations production already has."""
    merge = ("git", "merge-tree", "--write-tree", "--name-only", "--no-messages", before, change)
    merged = run(*merge, root=root, may_fail=True).splitlines()
    if not merged:
        sys.exit(f"::error::git could not merge {before} with {change}")
    tree, clashes = merged[0], {name for name in merged[1:] if name.startswith(FOUNDATION) and name.endswith(".sql")}
    if clashes:
        sys.exit(f"::error::rebase onto main: the release production runs also changed {', '.join(sorted(clashes))}")
    if not run("git", "diff", "--name-only", before, tree, "--", *DATABASE, root=root):
        return False
    mine = run("git", "rev-parse", change, root=root).strip()
    run("git", "checkout", "--quiet", "--detach", before, root=root)
    run("git", "restore", f"--source={tree}", "--staged", "--worktree", "--", *DATABASE, root=root)
    run("git", "restore", f"--source={mine}", "--staged", "--worktree", "--", *RUNS_THEM, root=root)
    return True


def main() -> None:
    before = running(applied_on_main())
    if check_out(before):
        print(f"commit={before}")
        print(f"the tests of {before} run on this change's database", file=sys.stderr)
    else:
        print(f"this change's database is the one {before} has: nothing to run", file=sys.stderr)


if __name__ == "__main__":
    main()
