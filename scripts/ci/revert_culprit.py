#!/usr/bin/env python3
"""Revert on main the commits main_health.py is certain turned it red, and check the revert.

  revert_culprit.py --sha "FULL_SHA [FULL_SHA ...]" --jobs '{"ci.yml": ["foundation-rust"]}' [--branch w/<topic>] [--retry "RUN_ID ..."]

The SHAs, oldest first, are one push's commits (or one commit); one revert commit undoes them all and names each in a
"This reverts commit <sha>." line, so the once-only check finds every one.

The runs of --retry failed for the first time: their failed jobs are run once more on the same commit first. When they
pass, nothing is reverted and the note names the tests that failed only once (2026-12-25: one test's timeout on a busy
runner took thirteen sound commits off main). When they fail again the commits are reverted, unless main moved
meanwhile: then the newer push's own run brings main-health back, which finds a second failure and reverts at once.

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
Writes reverted=<the revert's SHA, empty when nothing was pushed>, note=<the alert's line> and flaky=true (nothing reverted,
the second try passed) to $GITHUB_OUTPUT.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from main_health import GitHubUnreadable, annotate, api, failed_jobs, redact  # noqa: E402  (redact: the shared orchestration/redaction/redact.py)


MIGRATION = re.compile(r"(^|/)migrations/[^/]+\.sql$")  # every area's and service's sqlx migrations

CI = "ci.yml"
# Every dispatched run has these two anyway; neither is a job to ask for.
UNASKED = frozenset({"plan", "required"})
# How cargo-nextest, pytest, unittest, Vitest and Playwright name a failed test in a job's log.
FAILED_TEST = re.compile(r"^\S+Z\s+(?:(?:FAIL|TIMEOUT) \[[^]]*\]|FAILED|(?:FAIL|ERROR):|×|✘|\d+\) (?=\[))\s*(\S.*)$", re.MULTILINE)
COLOUR = re.compile(r"\x1b\[[0-9;]*m")
NAMED_TESTS = 5
POLL_SECONDS = 60
# A job's log is not served for a while after its run completes.
LOG_TRIES = 5
LOG_WAIT_SECONDS = 20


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


def failed_tests(log: str) -> list[str]:
    """The tests a job's log names as failed, each once, the first NAMED_TESTS."""
    return list(dict.fromkeys(name.strip()[:160] for name in FAILED_TEST.findall(COLOUR.sub("", log))))[:NAMED_TESTS]


def job_log(repo: str, job: dict, wait=time.sleep) -> str:
    """The job's log, or "" when GitHub does not serve it after LOG_TRIES tries."""
    for attempt in range(LOG_TRIES):
        out = subprocess.run(["gh", "api", f"repos/{repo}/actions/jobs/{job['id']}/logs"], capture_output=True,
                             text=True, encoding="utf-8", errors="replace", check=False)
        if out.returncode == 0:
            return out.stdout
        warn(f"job {job['id']}'s log not served (gh exit {out.returncode})")
        if attempt + 1 < LOG_TRIES:
            wait(LOG_WAIT_SECONDS)
    return ""


def passed_on_a_second_try(repo: str, runs: list[str], wait=time.sleep) -> list[str] | None:
    """Runs the failed jobs of each run once more and waits: what had failed when every run then passes, else None."""
    flaky = []
    for run_id in runs:
        jobs = api(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")["jobs"]
        names = failed_jobs(jobs)
        for job in jobs:
            if job["name"] in names and job["name"] not in UNASKED:
                flaky.append(f"{job['name']}: {', '.join(failed_tests(job_log(repo, job))) or job['html_url']}")
        asked = run("gh", "api", "-X", "POST", f"repos/{repo}/actions/runs/{run_id}/rerun-failed-jobs", check=False)
        if asked.returncode != 0:  # someone may have re-run it already: its end is still the answer
            warn(f"run {run_id} was not run again: {redact(asked.stderr).strip()[:300]}")
    passed = True
    for run_id in runs:
        while (now := api(f"repos/{repo}/actions/runs/{run_id}"))["status"] != "completed":
            wait(POLL_SECONDS)
        passed = passed and now["conclusion"] == "success"
    return flaky if passed else None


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
    parser.add_argument("--retry", default="", help="the red runs to run once more first, space separated")
    args = parser.parse_args(argv)
    jobs = json.loads(args.jobs)
    shas = args.sha.split()
    run_url = f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{os.environ.get('GITHUB_REPOSITORY', '')}" \
              f"/actions/runs/{os.environ.get('GITHUB_RUN_ID', '')}"
    line = f"main-health 자동 되돌림: 빨간 작업 {', '.join(job for red in jobs.values() for job in red)}, {run_url}"
    flaky = None
    try:
        if args.retry:
            run("git", "fetch", "-q", "origin", "main")
            before = run("git", "rev-parse", "origin/main").stdout
            flaky = passed_on_a_second_try(os.environ["GITHUB_REPOSITORY"], args.retry.split())
            if flaky is None:
                run("git", "fetch", "-q", "origin", "main")
                if run("git", "rev-parse", "origin/main").stdout != before:
                    raise Refused("main moved while the failed jobs ran again: the newer push's run brings this back")
        reverted = "" if flaky is not None else revert(shas, jobs, line)
        culprit = shas[0][:10] if len(shas) == 1 else f"{shas[0][:10]}..{shas[-1][:10]} ({len(shas)}개)"
        note = f"다시 돌리니 초록, 되돌리지 않음. 흔들린 시험(오늘 고칠 것): {' / '.join(flaky)}" if flaky is not None else \
            f"자동 되돌림: {culprit} {subject(shas[-1])} (작업 가지 {args.branch or '모름'}) → {reverted[:10]}"
        print(f"revert-culprit: {note}")
    except (Refused, GitHubUnreadable) as error:
        warn(f"nothing reverted: {error}")
        reverted = note = ""
        flaky = None
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(f"reverted={reverted}\nnote={note}\n" + ("flaky=true\n" if flaky is not None else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
