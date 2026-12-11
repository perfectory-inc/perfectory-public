#!/usr/bin/env python3
"""Re-run a workflow run that failed only because its runner, or Sigstore's log, did (root ADR-0421).

A job whose conclusion is ``failure`` but none of whose steps failed never reached a verdict: the
runner died, lost its log blob (BlobNotFound) or ran out of disk before a step could report. Such a
run is retried once. A run with any failed step is a real failure and is left alone, and a run
already re-run (``run_attempt > 1``) is never retried again, so a broken runner cannot loop.

A run whose every failed job failed at an attestation step that the public-good Sigstore transparency log answered
with a 5xx (``error creating tlog entry - (500)``) is re-run the same way, failed jobs only: from 2026-12-11
07:50Z Rekor did so to one attestation in a few, and every main release build failed while the same payloads passed
in the next run (W136; status.sigstore.dev: Rekor v1's database hit a storage limit and fails some uploads, and a retried
upload may succeed). On main it is re-run as often as it fails so, while its commit is still main's newest: a newer
commit's build supersedes it and a success ends it, so that is the bound, not an attempt count. Elsewhere it is re-run
once. The attestation stays required: the re-run must attest.

merge_group runs are skipped: the merge queue has already removed the entry when its check failed,
so a re-run would spend runners on a commit nobody will merge. Fork pull request runs are re-run
like any other, because re-running reuses the approval and the code GitHub already accepted.

Usage: rerun_runner_failures.py [--dry-run] [--since-minutes N]   (GH_TOKEN with actions: write)
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone

SKIPPED_EVENTS = frozenset({"merge_group"})
# What actions/attest and actions/attest-build-provenance (sigstore-js) log when Rekor answers a 5xx.
TRANSPARENCY_LOG_5XX = re.compile(r"error creating tlog entry - \(5\d\d\)")
# The attestation steps of the release build are all named so (.github/workflows/foundation-release-build.yml).
ATTESTATION_STEP = "Attest "


def runner_failed_only(jobs: list[dict]) -> bool:
    """True when at least one job failed and every failed job failed without a failed step."""
    failed = [job for job in jobs if job.get("conclusion") == "failure"]
    if not failed:
        return False
    return all(
        not any(step.get("conclusion") == "failure" for step in job.get("steps") or [])
        for job in failed
    )


def failed_steps(job: dict) -> list[dict]:
    return [step for step in job.get("steps") or [] if step.get("conclusion") == "failure"]


def transparency_log_failed_only(jobs: list[dict], log_of) -> bool:
    """True when at least one job failed and every failed job failed at attestation steps alone, its log naming a
    transparency log 5xx. `log_of(job)` answers the job's log; it is read only for such a job."""
    failed = [job for job in jobs if job.get("conclusion") == "failure"]
    return bool(failed) and all(
        failed_steps(job)
        and all(step.get("name", "").startswith(ATTESTATION_STEP) for step in failed_steps(job))
        and TRANSPARENCY_LOG_5XX.search(log_of(job))
        for job in failed
    )


def newest_on_main(run: dict, newest_main: str | None) -> bool:
    """True when the run built main's newest commit (`newest_main`, None when unknown)."""
    return newest_main is not None and run.get("head_branch") == "main" and run.get("head_sha") == newest_main


def rerun_reason(run: dict, jobs: list[dict], log_of, newest_main: str | None = None) -> str | None:
    """Why the run is re-run, or None: only a failure outside the merge queue, only for a cause not its own, and only
    a first attempt's but for a transparency log 5xx of main's newest commit's build."""
    if run.get("conclusion") != "failure" or run.get("event") in SKIPPED_EVENTS:
        return None
    first = run.get("run_attempt", 1) == 1
    if first and runner_failed_only(jobs):
        return "failed with no failed step"
    if (first or newest_on_main(run, newest_main)) and transparency_log_failed_only(jobs, log_of):
        return "an attestation met a transparency log 5xx"
    return None


def should_rerun(run: dict, jobs: list[dict]) -> bool:
    return rerun_reason(run, jobs, lambda job: "") is not None


def gh_text(*args: str) -> str:
    return subprocess.run(["gh", "api", *args], check=True, capture_output=True, text=True, encoding="utf-8",
                          errors="replace").stdout


# A job's log is not served for a while after its run completes (2026-12-11 12:11Z: the re-run that the release
# build's completion started got an error for a log GitHub served a minute later), so it is asked again before
# the run is left for the next look.
LOG_TRIES = 5
LOG_WAIT_SECONDS = 20


def job_log(repo: str, job: dict, wait=time.sleep) -> str:
    """The job's log, or "" (no reason to re-run) when GitHub does not serve it after LOG_TRIES tries."""
    for attempt in range(LOG_TRIES):
        out = subprocess.run(["gh", "api", f"repos/{repo}/actions/jobs/{job['id']}/logs"], capture_output=True,
                             text=True, encoding="utf-8", errors="replace", check=False)
        if out.returncode == 0:
            return out.stdout
        print(f"rerun-runner-failures: job {job['id']}'s log not served (gh exit {out.returncode})")
        if attempt + 1 < LOG_TRIES:
            wait(LOG_WAIT_SECONDS)
    return ""


def gh_json(*args: str) -> dict:
    return json.loads(gh_text(*args))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--since-minutes", type=int, default=120)
    parser.add_argument("--repository", default=None, help="owner/name; default GITHUB_REPOSITORY")
    args = parser.parse_args(argv)
    import os

    repo = args.repository or os.environ["GITHUB_REPOSITORY"]
    since = (datetime.now(timezone.utc) - timedelta(minutes=args.since_minutes)).strftime("%Y-%m-%dT%H:%M:%SZ")
    runs = gh_json(f"repos/{repo}/actions/runs?status=failure&per_page=100&created=%3E{since}")["workflow_runs"]
    newest_main = gh_json(f"repos/{repo}/commits/main")["sha"]
    # The newest commit's builds however old: a Sigstore outage can outlast the window.
    seen = {run["id"] for run in runs}
    runs += [run for run in gh_json(f"repos/{repo}/actions/runs?status=failure&per_page=100&head_sha={newest_main}")[
        "workflow_runs"] if run["id"] not in seen]
    rerun = 0
    for run in runs:
        if run.get("event") in SKIPPED_EVENTS or (run.get("run_attempt", 1) != 1 and not newest_on_main(run, newest_main)):
            continue
        jobs = gh_json(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        reason = rerun_reason(run, jobs, lambda job: job_log(repo, job), newest_main)
        if reason is None:
            continue
        print(f"rerun-runner-failures: run {run['id']} {run['name']} ({run['event']}): {reason}")
        if not args.dry_run:
            subprocess.run(["gh", "api", "-X", "POST", f"repos/{repo}/actions/runs/{run['id']}/rerun-failed-jobs"], check=True)
        rerun += 1
    print(f"rerun-runner-failures: {rerun} run(s) re-run, {len(runs)} failed run(s) inspected since {since}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
