#!/usr/bin/env python3
"""Revert on main the commits main_health.py is certain turned it red, and check the revert.

  revert_culprit.py --sha "FULL_SHA [FULL_SHA ...]" --jobs '{"ci.yml": ["foundation-rust"]}' [--branch w/<topic>]

The SHAs, oldest first, are one push's commits (or one commit); one revert commit undoes them all and names each in a
"This reverts commit <sha>." line, so the once-only check finds every one.

main-health.yml's `revert` job runs this with the workflow token (contents: write, actions: write), which
`gh auth setup-git` hands to git, and the github-actions[bot] identity. It refuses, with a warning and nothing pushed:

- any commit main already has a "This reverts commit <sha>" for (once only), or one not on main;
- any revert (main_health.revert_target refuses it too; this reads the subject from git itself);
- any commit that touches a migration: a database may have applied it, and sqlx then refuses every later deploy
  (VersionMissing / VersionMismatch), so migrations go forward only and the alert stands in for the revert;
- a revert that conflicts (aborted): the branch's thread fixes forward instead;
- a push main refuses twice (once more after a rebase when another push moved main first) or for another reason.

A push made with the workflow token starts no `push` workflow, so the red jobs are then dispatched on main (ci.yml
takes the jobs to run; another workflow runs whole) and the next main-health run reads those runs.
Writes reverted=<the revert's SHA, empty when nothing was pushed> and note=<the alert's line> to $GITHUB_OUTPUT.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from main_health import annotate, redact  # noqa: E402  (redact: the shared orchestration/redaction/redact.py)


MIGRATION = re.compile(r"(^|/)migrations/[^/]+\.sql$")  # every area's and service's sqlx migrations

CI = "ci.yml"
# Every dispatched run has these two anyway; neither is a job to ask for.
UNASKED = frozenset({"plan", "required"})


class Refused(Exception):
    pass


def run(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    out = subprocess.run(list(args), capture_output=True, text=True, encoding="utf-8", check=False)
    if check and out.returncode != 0:
        raise Refused(f"{' '.join(args[:3])}: {redact(out.stderr or out.stdout).strip()[:400]}")
    return out


def warn(message: str) -> None:
    print(f"::warning title=main-revert::{annotate(message)}")


def subject(sha: str) -> str:
    return run("git", "log", "-1", "--format=%s", sha).stdout.strip()


def revert(shas: list[str], jobs: dict[str, list[str]], line: str) -> str:
    """The pushed revert's SHA; Refused names why nothing was pushed."""
    run("git", "fetch", "-q", "origin", "main")
    for sha in shas:
        if run("git", "merge-base", "--is-ancestor", sha, "origin/main", check=False).returncode != 0:
            raise Refused(f"{sha[:10]} is not on main")
        if run("git", "log", "--format=%H", f"--grep=This reverts commit {sha}", f"{sha}..origin/main").stdout.strip():
            raise Refused(f"{sha[:10]} was reverted on main already: once only")
        if subject(sha).startswith('Revert "'):
            raise Refused(f"{sha[:10]} is a revert: a revert is never reverted")
        changed = run("git", "diff-tree", "--no-commit-id", "--name-only", "-r", sha).stdout.split()
        if any(MIGRATION.search(path) for path in changed):
            raise Refused(f"{sha[:10]} touches a migration: migrations go forward only, its thread fixes forward"
                          " with a new migration")
    run("git", "checkout", "-q", "--detach", "origin/main")
    if run("git", "revert", "--no-commit", *reversed(shas), check=False).returncode != 0:
        run("git", "revert", "--abort", check=False)
        raise Refused(f"reverting {shas[0][:10]}.. conflicts with main: its thread fixes forward")
    title = f'Revert "{subject(shas[-1])}"' + (f" 외 같은 push 의 {len(shas) - 1}개" if len(shas) > 1 else "")
    body = "\n".join(f"This reverts commit {sha}." for sha in shas)
    run("git", "commit", "-q", "-m", title, "-m", body, "-m", line)
    for attempt in range(2):
        pushed = run("git", "push", "origin", "HEAD:main", check=False)
        if pushed.returncode == 0:
            break
        if attempt or "rejected" not in pushed.stderr:
            raise Refused(f"git push origin HEAD:main: {redact(pushed.stderr).strip()[:400]}")
        run("git", "fetch", "-q", "origin", "main")
        if run("git", "rebase", "-q", "origin/main", check=False).returncode != 0:
            run("git", "rebase", "--abort", check=False)
            raise Refused("main moved and the revert no longer applies on it")
    reverted = run("git", "rev-parse", "HEAD").stdout.strip()
    for workflow, red in jobs.items():
        asked = [job for job in red if job not in UNASKED]
        only = ["-f", f"jobs={' '.join(asked)}"] if workflow == CI and asked else []
        dispatched = run("gh", "workflow", "run", workflow, "--ref", "main", *only, check=False)
        if dispatched.returncode != 0:
            warn(f"{workflow} was not run on the revert: {redact(dispatched.stderr).strip()[:300]}")
    return reverted


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sha", required=True, help="the culprit commits' full SHAs, oldest first, space separated")
    parser.add_argument("--jobs", required=True, help="JSON object: red workflow file -> its red jobs")
    parser.add_argument("--branch", default="", help="the culprit's worker branch, when known")
    args = parser.parse_args(argv)
    jobs = json.loads(args.jobs)
    shas = args.sha.split()
    run_url = f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{os.environ.get('GITHUB_REPOSITORY', '')}" \
              f"/actions/runs/{os.environ.get('GITHUB_RUN_ID', '')}"
    line = f"main-health 자동 되돌림: 빨간 작업 {', '.join(job for red in jobs.values() for job in red)}, {run_url}"
    try:
        reverted = revert(shas, jobs, line)
        culprit = shas[0][:10] if len(shas) == 1 else f"{shas[0][:10]}..{shas[-1][:10]} ({len(shas)}개)"
        note = f"자동 되돌림: {culprit} {subject(shas[-1])} (작업 가지 {args.branch or '모름'}) → {reverted[:10]}"
        print(f"revert-culprit: {note}")
    except Refused as error:
        warn(f"nothing reverted: {error}")
        reverted = note = ""
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(f"reverted={reverted}\nnote={note}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
