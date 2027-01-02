#!/usr/bin/env python3
"""Check out the release production runs, on the database this change makes (ci.yml `foundation-db-before`).

A rollout migrates while the services of the release before still answer, and going back moves the code back over the
new schema. So the release's own database tests are run on the change's migrations and grants: a column it reads that
is gone, a right it needs that is taken, a value it writes that is now refused each fail there by name.

What it does not see: a row the release writes without a column the change just added. The column takes it, so only a
constraint on the column (`NOT NULL`, `CHECK`) refuses it, and then these tests do too.
"""

from __future__ import annotations

import json
import subprocess
import sys
from collections.abc import Callable, Iterable, Iterator
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# What makes the database (foundation-disposable-database's `production.rs` runs them in the rollout's order).
DATABASE = (
    "migrations",
    ":(glob)infra/aws-base/*.sql",
    ":(glob)infra/compose/*.sql",
)
# The change's own way of running them: which tests this run leaves out (the profile `before`), and what runs the rest.
RUNS_THEM = (".config/nextest.toml", "tools/xtask")
RELEASE, APPLY = "release.yml", "aws-apply.yml"
# aws-apply.yml's job that chooses the release, and the one that moves the services to it.
CHOOSES, MOVES = "Choose the release to apply", "Apply platform"


def run(*command: str, root: Path = ROOT, may_fail: bool = False) -> str:
    done = subprocess.run(command, cwd=root, stdout=subprocess.PIPE, text=True, encoding="utf-8", check=False)
    if done.returncode != 0 and not may_fail:
        sys.exit(f"::error::{' '.join(command[:3])} failed")
    return done.stdout


def applied(
    applies: Iterable[int], jobs: Callable[[int], list[dict]], releases: list[dict]
) -> Iterator[tuple[str, str, str]]:
    """The applies that reached the services, the newest first: the commit each chose (the newest release there was),
    when it began to move them, and how that ended."""
    for apply in applies:
        named = {job["name"]: job for job in jobs(apply)}
        moved = named.get(MOVES, {})
        if moved.get("conclusion") in (None, "skipped"):
            continue
        chosen = named[CHOOSES]["started_at"]
        found = next((release["headSha"] for release in releases if release["updatedAt"] <= chosen), None)
        if not found:
            return
        yield found, moved["started_at"], moved["conclusion"]


def applied_on_main() -> Iterator[tuple[str, str, str]]:
    listed = ("gh", "run", "list", "--branch", "main", "--limit", "20", "--workflow")
    # One that has not ended counts too: the services may have moved while it still applies another stack.
    applies = json.loads(run(*listed, APPLY, "--json", "databaseId"))
    releases = json.loads(run(*listed, RELEASE, "--status", "success", "--json", "headSha,updatedAt"))

    def jobs(apply: int) -> list[dict]:
        return json.loads(run("gh", "api", f"repos/{{owner}}/{{repo}}/actions/runs/{apply}/jobs?per_page=100"))["jobs"]

    return applied((apply["databaseId"] for apply in applies), jobs, releases)


def running(moves: Iterable[tuple[str, str, str]]) -> str:
    """The commit the services run: the one the last apply that moved them chose. An apply that failed elsewhere still
    moved them, and one that failed there left the release before."""
    for commit, _, ended in moves:
        if ended == "success":
            return commit
    sys.exit(f"::error::the last runs of {APPLY} and {RELEASE} do not say which release production runs")


def check_out(before: str, change: str = "HEAD", root: Path = ROOT) -> bool:
    """`before`'s code on the database of `change` merged with it, or False when that is `before`'s own database.
    Merged, because a branch that left main before the release lacks the migrations production already has."""
    # The release before the folders moved has its migrations elsewhere: the move changed none of them.
    former = run("git", "rev-parse", "--quiet", "--verify", f"{before}:platforms/foundation-platform/migrations", root=root, may_fail=True)
    if former and former == run("git", "rev-parse", f"{change}:migrations", root=root):
        return False
    merge = ("git", "merge-tree", "--write-tree", "--name-only", "--no-messages", before, change)
    merged = run(*merge, root=root, may_fail=True).splitlines()
    if not merged:
        sys.exit(f"::error::git could not merge {before} with {change}")
    tree, clashes = merged[0], {name for name in merged[1:] if name.startswith(("migrations/", "infra/")) and name.endswith(".sql")}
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
