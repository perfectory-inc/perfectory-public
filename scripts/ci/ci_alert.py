#!/usr/bin/env python3
"""Tell Slack #alerts when a CI-health verdict changes, through the platform's alarm topic (W123).

  ci_alert.py decide  --workflow FILE --job NAME --count-title T --item-title T [--repository O/N]
  ci_alert.py publish --title TEXT --description TEXT

main-health.yml (whether main is red, root ADR-0554), dependency-advisories.yml (repository drift,
root ADR-0570), security-alerts.yml (the open security alerts on main, root ADR-0278) and read-only-access.yml
(a data read AWS's ReadOnlyAccess adds that the floor does not refuse, root ADR-0627) decide by failing
their run and naming each finding in annotations. Until 2026-12-02
the data host polled those runs anonymously and carried them to Slack through foundation-api's
/metrics, Prometheus and Alertmanager (the host's service checks, retired 2026-12-04); that host is retiring
(root ADR-0616, ADR-0625). Now the workflow itself says it, once per change:

- `decide` reads the verdict of this run's job and the last verdict #alerts heard: green when the job
  succeeded; red, with its findings, when it failed and left `failure` annotations titled --count-title
  or --item-title; no verdict otherwise (GitHub unreadable, a runner lost). The verdict #alerts heard is
  that of the newest earlier run of the same workflow on main whose alert job (ALERT_JOB) published, or
  that ran before there was one (the host relay carried it); none in the lookback, the newest earlier
  verdict. So a change whose publish failed or was skipped is told by the next run (W123n: run
  47215116513's green-after-red was skipped). It writes `changed`, `title` and `description` to
  $GITHUB_OUTPUT. The same red findings two runs in a row are not news; a new finding, a cleared one or
  green-after-red is.
- `publish` sends one AWS Chatbot custom notification to the topic config/aws-platform.contract.json
  names (the route the AWS apply alarms take, coordinator decision 2026-12-02), with the credentials
  of the role the job assumed (perfectory-ci-alarm, environment ci-alarm, main only).

The GitHub Slack app was weighed and not used: its workflow subscription posts every run (a run
every 10 minutes is 144 posts a day) and has no failures-only filter (github.com/integrations/slack).
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import time
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "platforms/foundation-platform/config/aws-platform.contract.json"
LOOKBACK = 10
# Runs listed to find LOOKBACK verdicts: main-health.yml's runs after a gating run that did not fail watch nothing
# (ADR-0661 덧붙임 2026-12-18), so verdicts sit among runs without one.
LISTED = 100
# Times one GitHub request is asked while it answers a server error (gh_api).
ATTEMPTS = 3
# The alert job of every such workflow; its success means #alerts heard that run's verdict.
ALERT_JOB = "Tell the alarm topic"


def gh_api(*args: str, attempts: int = ATTEMPTS, wait=time.sleep) -> str:
    """`gh api <args>`'s answer. A GitHub server error (5xx) is asked again, waiting 2, 4 s: on 2026-12-04 the jobs of
    one run answered 502 about every other time, and each such answer cost an hour's verdict (W123o). gh itself does
    not retry (cli/cli api). Anything else, or the last 5xx, raises."""
    for attempt in range(attempts):
        result = subprocess.run(["gh", "api", *args], capture_output=True, text=True, encoding="utf-8", check=False)
        if result.returncode == 0:
            return result.stdout
        if "(HTTP 5" not in result.stderr or attempt == attempts - 1:
            raise RuntimeError(f"gh api {args[-1].split('?')[0]}: {redact(result.stderr).strip()[-300:]}")
        wait(2 ** (attempt + 1))
    raise AssertionError("unreachable")


def gh_json(path: str) -> object:
    return json.loads(gh_api(path))


def run_jobs(repo: str, run_id: int) -> list[dict]:
    return gh_json(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")["jobs"]


def job_verdict(repo: str, run_id: int, job: str, count_title: str, item_title: str,
                jobs: list[dict] | None = None) -> frozenset[str] | None:
    """The findings of `job` in run `run_id`: an empty set when green, None when it has no verdict."""

    jobs = run_jobs(repo, run_id) if jobs is None else jobs
    match = next((j for j in jobs if j["name"] == job), None)
    if match is None or match["conclusion"] in (None, "cancelled", "skipped"):
        return None
    if match["conclusion"] == "success":
        return frozenset()
    annotations = gh_json(f"repos/{repo}/check-runs/{match['id']}/annotations?per_page=100")
    return findings(annotations, count_title, item_title)


def findings(annotations: list[dict], count_title: str, item_title: str) -> frozenset[str] | None:
    """A failed job's findings, or None when it failed without saying why (no verdict)."""

    failures = [a for a in annotations if a.get("annotation_level") == "failure"]
    if not any(a.get("title") in (count_title, item_title) for a in failures):
        return None
    return frozenset(a.get("message", "") for a in failures if a.get("title") == item_title)


def previous_verdict(repo: str, workflow: str, job: str, count_title: str, item_title: str,
                     current_run: int) -> frozenset[str] | None:
    runs = gh_json(f"repos/{repo}/actions/workflows/{workflow}/runs?branch=main&status=completed"
                   f"&per_page={LISTED}")["workflow_runs"]
    newest = None
    verdicts = 0
    for run in runs:
        if run["id"] == current_run or run.get("conclusion") in ("cancelled", "skipped"):
            continue
        jobs = run_jobs(repo, run["id"])
        verdict = job_verdict(repo, run["id"], job, count_title, item_title, jobs)
        if verdict is None:
            continue
        if heard(jobs):
            return verdict
        newest = verdict if newest is None else newest
        verdicts += 1
        if verdicts >= LOOKBACK:
            break
    return newest


def heard(jobs: list[dict]) -> bool:
    """Whether #alerts heard a run's verdict: its alert job published it, or the run had none (the host relay)."""

    alert = next((j for j in jobs if j["name"] == ALERT_JOB), None)
    return alert is None or alert["conclusion"] == "success"


def identity(item: str) -> str:
    """What makes a finding the same finding: a JSON finding's `blame` (main_health.py's suspects, read again
    each run) is news about it, not a new finding."""
    try:
        value = json.loads(item)
    except ValueError:
        return item
    if not isinstance(value, dict) or "blame" not in value:
        return item
    return json.dumps({k: v for k, v in value.items() if k != "blame"}, ensure_ascii=False)


def identities(items: frozenset[str] | None) -> frozenset[str] | None:
    return None if items is None else frozenset(map(identity, items))


def message(workflow: str, before: frozenset[str] | None, now: frozenset[str], run_url: str) -> tuple[str, str]:
    if not now:
        return (f":white_check_mark: CI `{workflow}`: green again",
                f"Every finding of the last red verdict cleared. {run_url}")
    seen = identities(before) or frozenset()
    added = sorted(item for item in now if identity(item) not in seen)
    cleared = sorted(seen - identities(now))
    lines = [f"{len(now)} finding(s) on main. {run_url}"]
    lines += [f"- new: {item}" for item in added[:10]]
    lines += [f"- cleared: {item}" for item in cleared[:10]]
    return (f":rotating_light: CI `{workflow}`: red", "\n".join(lines))


def decide(args: argparse.Namespace) -> int:
    repo = args.repository or os.environ["GITHUB_REPOSITORY"]
    current_run = int(os.environ["GITHUB_RUN_ID"])
    now = job_verdict(repo, current_run, args.job, args.count_title, args.item_title)
    before = previous_verdict(repo, args.workflow, args.job, args.count_title, args.item_title, current_run)
    changed = now is not None and identities(now) != identities(before) and not (before is None and not now)
    run_url = f"{os.environ.get('GITHUB_SERVER_URL', 'https://github.com')}/{repo}/actions/runs/{current_run}"
    title, description = message(args.workflow, before, now, run_url) if changed and now is not None else ("", "")
    print(f"ci-alert: {args.workflow} now={sorted(now) if now is not None else 'no verdict'} "
          f"before={sorted(before) if before is not None else 'no verdict'} changed={changed}")
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(f"changed={'true' if changed else 'false'}\n")
            for name, value in (("title", title), ("description", description)):
                handle.write(f"{name}<<CI_ALERT_EOF\n{value}\nCI_ALERT_EOF\n")
    return 0


def publish(args: argparse.Namespace) -> int:
    contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
    topic = f"arn:aws:sns:{contract['region']}:{contract['account']['id']}:{contract['alarms']['topic']}"
    body = {"version": "1.0", "source": "custom", "content": {
        "textType": "client-markdown", "title": args.title, "description": args.description}}
    subprocess.run(["aws", "sns", "publish", "--region", contract["region"], "--topic-arn", topic,
                    "--message", json.dumps(body)], check=True, stdout=subprocess.DEVNULL)
    print(f"ci-alert: told the alarm topic: {args.title}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    d = commands.add_parser("decide")
    d.add_argument("--workflow", required=True)
    d.add_argument("--job", required=True)
    d.add_argument("--count-title", required=True)
    d.add_argument("--item-title", required=True)
    d.add_argument("--repository", default=None)
    p = commands.add_parser("publish")
    p.add_argument("--title", required=True)
    p.add_argument("--description", required=True)
    args = parser.parse_args(argv)
    return decide(args) if args.command == "decide" else publish(args)


if __name__ == "__main__":
    sys.exit(main())
