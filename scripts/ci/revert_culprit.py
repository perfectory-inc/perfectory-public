#!/usr/bin/env python3
"""Revert on main the one commit main_health.py is certain turned it red, and check the revert (ADR-0661 덧붙임 2026-12-18).

  revert_culprit.py --sha FULL_SHA --workflows '["foundation-ci.yml"]' [--branch w/<topic>]

main-health.yml's `revert` job runs this with the workflow token (contents: write, actions: write), which
`gh auth setup-git` hands to git, and the github-actions[bot] identity. It refuses, with a warning and nothing pushed:

- a commit main already has a "This reverts commit <sha>" for (once only), or one not on main;
- a revert (main_health.revert_target refuses it too; this reads the subject from git itself);
- a revert that conflicts (aborted): the branch's thread fixes forward instead;
- a push main refuses twice (once more after a rebase when another push moved main first) or for another reason.

A push made with the workflow token starts no `push` workflow, so each red workflow is then dispatched on main
(workflow_dispatch runs every job, change_scope.py ALWAYS_RUN_EVENTS) and the next main-health run reads those runs.
Writes reverted=<the revert's SHA, empty when nothing was pushed> and note=<the alert's line> to $GITHUB_OUTPUT.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from main_health import annotate, redact  # noqa: E402  (redact: the shared orchestration/redaction/redact.py)


class Refused(Exception):
    pass


def run(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    out = subprocess.run(list(args), capture_output=True, text=True, encoding="utf-8", check=False)
    if check and out.returncode != 0:
        raise Refused(f"{' '.join(args[:3])}: {redact(out.stderr or out.stdout).strip()[:400]}")
    return out


def warn(message: str) -> None:
    print(f"::warning title=main-revert::{annotate(message)}")


def revert(sha: str, workflows: list[str], line: str) -> str:
    """The pushed revert's SHA; Refused names why nothing was pushed."""
    run("git", "fetch", "-q", "origin", "main")
    if run("git", "merge-base", "--is-ancestor", sha, "origin/main", check=False).returncode != 0:
        raise Refused(f"{sha[:10]} is not on main")
    if run("git", "log", "--format=%H", f"--grep=This reverts commit {sha}", f"{sha}..origin/main").stdout.strip():
        raise Refused(f"{sha[:10]} was reverted on main already: once only")
    if run("git", "log", "-1", "--format=%s", sha).stdout.startswith('Revert "'):
        raise Refused(f"{sha[:10]} is a revert: a revert is never reverted")
    run("git", "checkout", "-q", "--detach", "origin/main")
    if run("git", "revert", "--no-edit", sha, check=False).returncode != 0:
        run("git", "revert", "--abort", check=False)
        raise Refused(f"reverting {sha[:10]} conflicts with main: its thread fixes forward")
    run("git", "commit", "-q", "--amend", "-m", run("git", "log", "-1", "--format=%B").stdout.strip(), "-m", line)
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
    for workflow in workflows:
        dispatched = run("gh", "workflow", "run", workflow, "--ref", "main", check=False)
        if dispatched.returncode != 0:  # docs.yml, secret-scan.yml, monorepo-guard.yml have no workflow_dispatch
            warn(f"{workflow} was not run on the revert: {redact(dispatched.stderr).strip()[:300]}")
    return reverted


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--sha", required=True, help="the culprit's full SHA")
    parser.add_argument("--workflows", required=True, help="JSON list of the red workflow files")
    parser.add_argument("--branch", default="", help="the culprit's worker branch, when known")
    args = parser.parse_args(argv)
    workflows = json.loads(args.workflows)
    run_url = f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{os.environ.get('GITHUB_REPOSITORY', '')}" \
              f"/actions/runs/{os.environ.get('GITHUB_RUN_ID', '')}"
    line = f"main-health 자동 되돌림(ADR-0661 덧붙임 2026-12-18): 빨간 워크플로 {', '.join(workflows)}, {run_url}"
    try:
        reverted = revert(args.sha, workflows, line)
        subject = run("git", "log", "-1", "--format=%s", args.sha).stdout.strip()
        note = f"자동 되돌림: {args.sha[:10]} {subject} (작업 가지 {args.branch or '모름'}) → {reverted[:10]}"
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
