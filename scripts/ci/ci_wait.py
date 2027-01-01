#!/usr/bin/env python3
"""Wait for a worker branch's CI, then (optionally) land it on main: the one way every thread waits.

  ci_wait.py [--push] [--land] [--branch w/<topic>] [--sha SHA]
  ci_wait.py --passed <job> [--sha SHA]   true when that job already passed on that very commit, else false

Owner 2026-12-17 (option B): main takes a rebased commit only after the same change passed its CI on the worker
branch. Each thread wrote its own wait loop, and they failed the same ways: one polled every few seconds and
spent the 5,000-an-hour API limit every thread shares; one read an empty run list (the limit was spent) as
"nothing failed" and pushed to main unchecked (thread 5, 2026-12-17). So the rules live here:

- `--push` pushes HEAD to the branch (`--force-with-lease`), then waits a minute for GitHub to start the runs;
  it first waits until few branch runs are queued: GitHub Actions has no priority and serves its queue first come,
  first served, so main and an urgent fix pass only a queue that is kept short here (2026-12-23 a revert stood behind
  140 jobs). `--urgent`, for a fix of a broken main or production, does not wait;
- the runs of exactly that SHA are watched one at a time, `gh run watch -i 60` (at most one API call a minute);
- no run found, a GitHub error or the rate limit stops with exit 2: no answer is never a pass;
- any run that did not succeed stops with exit 1 and names it;
- `--land` then rebases onto origin/main, refuses a change to a file a database or a served document already holds
  (KEPT) and a migration version main took meanwhile (2026-12-21: two branches each passed and main got one version
  twice), and pushes HEAD to main, three tries when another thread moved main first;
  once the launch gate is on (tools/github/main-launch-gate.json, read from main's live rules, not the file), it opens
  the branch's pull request instead, asks GitHub to merge it through the merge queue, and waits until it is merged;
- `--pre-push` (the pre-push hook, the refs on stdin) refuses any other push to main: 2026-12-20 a commit pushed
  straight to main never ran its branch's infrastructure plan, and its CI policy past 90% of its size limit failed main's apply.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

INTERVAL_SECONDS = 60
START_WAIT_SECONDS = 60
# Queued runs of branches other than main at which a push waits: two branches' worth.
QUEUED_RUNS_LIMIT = 18
LAND_TRIES = 3
PASSING = frozenset({"success", "skipped", "neutral"})
# What land() sets on its own push to main, which --pre-push lets through.
LAND_ENV = "PERFECTORY_LAND"
ROOT = Path(__file__).resolve().parents[2]
MIGRATIONS = ":(glob)**/migrations/*.sql"
# What a branch may add to and move whole to another folder, and never edit, rename or delete. A database that applied a migration refuses every deploy
# once the file differs (sqlx VersionMismatch, VersionMissing: 2026-12-21, hours); only a folder's baseline, which folds
# every file up to its version into one, takes their place (foundation_api::migrations; ci.yml's repo job makes both
# databases and holds them to be the same). And documents are served under the
# recorded by-PNU version (#746 added fields without a new one).
KEPT = (MIGRATIONS, ":(glob)**/contracts/by-pnu-documents/**")


class NoAnswer(Exception):
    """GitHub gave no verdict: an empty list, an error, the rate limit."""


class QueueRefused(Exception):
    """The merge queue dropped the pull request: a verdict, like a failed run."""


class Refused(Exception):
    """HEAD rebased onto main breaks what main already holds: a verdict, like a failed run."""


def run(*args: str, check: bool = True, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    out = subprocess.run(list(args), capture_output=True, text=True, encoding="utf-8", check=False, env=env)
    if check and out.returncode != 0:
        raise NoAnswer(f"{' '.join(args[:4])}: {redact(out.stderr or out.stdout).strip()[:400]}")
    return out


def runs_of(branch: str, sha: str) -> list[dict]:
    listed = json.loads(run("gh", "run", "list", "--branch", branch, "--limit", "40",
                            "--json", "databaseId,headSha,name,status,conclusion").stdout)
    found = [r for r in listed if r["headSha"] == sha]
    if not found:
        raise NoAnswer(f"no CI run of {sha[:10]} on {branch}; a push starts them, so this is no answer, not a pass")
    return found


def wait_for_room() -> None:
    while True:
        queued = json.loads(run("gh", "run", "list", "--status", "queued", "--limit", "100", "--json", "headBranch").stdout)
        if sum(r["headBranch"] != "main" for r in queued) < QUEUED_RUNS_LIMIT:
            return
        time.sleep(INTERVAL_SECONDS)


def verdict(runs: list[dict]) -> list[str]:
    """The runs that did not pass, named; empty when all passed."""
    return [f"{r['name']}: {r.get('conclusion') or r.get('status')}" for r in runs if r.get("conclusion") not in PASSING]


def passed(job: str, sha: str) -> bool:
    """Whether `job` succeeded the last time it ran on exactly `sha`. A skipped run says nothing either way (main's own push
    leaves one after the branch's pass); no run, one that has not ended and any other conclusion are not a pass."""
    answer = run("gh", "api", f"repos/{{owner}}/{{repo}}/commits/{sha}/check-runs?check_name={job}&filter=all&per_page=100")
    ran = [each for each in json.loads(answer.stdout)["check_runs"]
           if each["status"] == "completed" and each["conclusion"] != "skipped"]
    return bool(ran) and max(ran, key=lambda each: each["completed_at"])["conclusion"] == "success"


def wait(branch: str, sha: str) -> list[dict]:
    # A workflow can start after the first list (sqlx-prepare, 2026-12-18), so read again until none is pending.
    while True:
        runs = runs_of(branch, sha)
        pending = [r for r in runs if r.get("status") != "completed"]
        if not pending:
            return runs
        for r in pending:
            # The exit status says only whether this run failed; the list is read again either way.
            run("gh", "run", "watch", str(r["databaseId"]), "-i", str(INTERVAL_SECONDS), check=False)


def keep_what_main_holds() -> None:
    changes = run("git", "diff", "--name-status", "-M100%", "--diff-filter=a", "origin/main...HEAD", "--", *KEPT).stdout.splitlines()
    held = run("git", "ls-files", "--", MIGRATIONS).stdout.split()
    # A folder with no migration left went with its service; the last one of a service that still runs breaks its image, which copies them.
    folders, names = ({path.rsplit("/", 1)[at] for path in held} for at in (0, 1))
    first = {folder: min(path.rsplit("/", 1)[1] for path in held if path.rsplit("/", 1)[0] == folder) for folder in folders}
    edited = []
    for change, path, *moved in (line.split("\t") for line in changes):
        folder, name = path.rsplit("/", 1)
        if moved and moved[0].rsplit("/", 1)[1] == name:
            continue  # the same bytes under the same name in another folder
        base, _, folds = first.get(folder, "").partition("_")
        if change == "D" and folds == "baseline.sql" and name.split("_")[0] <= base:
            continue  # its folder's first file holds what it made
        if not name.endswith(".sql") or folder in folders or name in names:
            edited.append(path)
    if edited:
        raise Refused(f"main already holds these; restore them and add a new file instead: {' '.join(edited)}")
    versions = Counter((path.rsplit("/", 1)[0], path.rsplit("/", 1)[1].split("_")[0]) for path in held)
    twice = [f"{folder}/{version}" for (folder, version), count in versions.items() if count > 1]
    if twice:
        raise Refused(f"two migrations hold one version, move this branch's to a new one: {' '.join(twice)}")


def land() -> str:
    for _ in range(LAND_TRIES):
        run("git", "fetch", "-q", "origin", "main")
        run("git", "rebase", "origin/main")
        keep_what_main_holds()
        pushed = run("git", "push", "origin", "HEAD:main", check=False, env={**os.environ, LAND_ENV: "ci_wait"})
        if pushed.returncode == 0:
            return run("git", "rev-parse", "HEAD").stdout.strip()
        if "cannot lock ref" not in pushed.stderr and "rejected" not in pushed.stderr:
            raise NoAnswer(f"git push origin HEAD:main: {redact(pushed.stderr).strip()[:400]}")
        time.sleep(5)
    raise NoAnswer(f"main moved under {LAND_TRIES} pushes in a row; run again")


def gate_on() -> bool:
    """Whether main's live rules hold the launch gate's merge queue; unreadable is no answer, never a guess."""
    rules = json.loads(run("gh", "api", "repos/{owner}/{repo}/rules/branches/main").stdout or "null")
    if not isinstance(rules, list):
        raise NoAnswer("main's rules unreadable")
    return any(rule.get("type") == "merge_queue" for rule in rules)


def queue(branch: str) -> str:
    """With the launch gate on, main takes a change only through a pull request the merge queue merges: open it (or
    keep the open one), ask for the queue (GitHub enqueues it once its required checks pass), wait for the merge."""
    state = json.loads(run("gh", "pr", "view", branch, "--json", "state", check=False).stdout or "{}").get("state")
    if state != "OPEN":
        run("gh", "pr", "create", "--base", "main", "--head", branch, "--fill-first")
    run("gh", "pr", "merge", branch, "--auto", "--squash")
    while True:
        time.sleep(INTERVAL_SECONDS)
        pr = json.loads(run("gh", "pr", "view", branch, "--json", "state,mergeCommit,autoMergeRequest").stdout)
        if pr["state"] == "MERGED":
            return pr["mergeCommit"]["oid"]
        if pr["state"] == "CLOSED" or pr.get("autoMergeRequest") is None:
            # GitHub turns auto-merge off when the queue drops the pull request (a failed group check).
            raise QueueRefused(f"the merge queue did not merge {branch}'s pull request ({pr['state']}); see its checks")


def pre_push(refs: str) -> int:
    """The pre-push hook: a push to main passes only from land(); git gives `<local ref> <sha> <remote ref> <sha>` lines."""
    if os.environ.get(LAND_ENV) == "ci_wait":
        return 0
    if any(line.split()[2:3] == ["refs/heads/main"] for line in refs.splitlines()):
        print("ci-wait: a push to main lands only through `python scripts/ci/ci_wait.py --push --land`, after the same "
              "change passed its w/<topic> branch's CI", file=sys.stderr)
        return 1
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--branch", default=None, help="default: the checked-out branch")
    parser.add_argument("--sha", default=None, help="default: HEAD")
    parser.add_argument("--push", action="store_true", help="push HEAD to the branch first")
    parser.add_argument("--urgent", action="store_true", help="push at once, however long the CI queue is")
    parser.add_argument("--land", action="store_true", help="rebase onto origin/main and push to main after a pass")
    parser.add_argument("--passed", metavar="JOB", help="print whether JOB already passed on the commit, and wait for nothing")
    parser.add_argument("--pre-push", action="store_true", help="the pre-push hook: refuse a push to main not from --land")
    args = parser.parse_args(argv)
    if args.pre_push:
        return pre_push(sys.stdin.read())
    try:
        if args.passed:
            sha = args.sha or run("git", "rev-parse", "HEAD").stdout.strip()
            print("true" if passed(args.passed, sha) else "false")
            return 0
        branch = args.branch or run("git", "branch", "--show-current").stdout.strip()
        if not branch.startswith("w/"):
            raise NoAnswer(f"{branch or 'a detached HEAD'} is not a worker branch (w/<topic>)")
        if args.push:
            if not args.urgent:
                wait_for_room()
            run("git", "push", "-q", f"--force-with-lease={branch}", "origin", f"HEAD:{branch}")
            time.sleep(START_WAIT_SECONDS)
        head = run("git", "rev-parse", "HEAD").stdout.strip()
        sha = args.sha or head
        if args.land and sha != head:
            raise NoAnswer("--land pushes HEAD, so it waits for HEAD's runs; leave out --sha")
        failed = verdict(runs := wait(branch, sha))
        for r in runs:
            print(f"ci-wait: {r['name']}: {r.get('conclusion')}")
        if failed:
            print("ci-wait: FAIL " + "; ".join(failed), file=sys.stderr)
            return 1
        if args.land:
            print(f"ci-wait: landed {(queue(branch) if gate_on() else land())[:10]} on main")
        return 0
    except (QueueRefused, Refused) as error:
        print(f"ci-wait: FAIL {error}", file=sys.stderr)
        return 1
    except NoAnswer as error:
        print(f"ci-wait: STOP {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
