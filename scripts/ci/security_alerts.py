#!/usr/bin/env python3
"""Say which security alerts are open on main, by source and severity (root ADR-0278, 2026-12-04 덧붙임, W123o).

  security_alerts.py      (GH_TOKEN, GITHUB_REPOSITORY)

The job's verdict, in the shape scripts/ci/ci_alert.py reads (like main_health.py and repository_drift.py):
green when nothing is open; otherwise it fails with a `security-alert-count` annotation and one
`security-alert` annotation per source that has something open. security-alerts.yml then tells Slack
#alerts once per change. The sources are the three the data host's service checks read (root ADR-0278)
until the host stopped relaying CI verdicts (W123, root ADR-0616):

- dependabot: the open Dependabot alerts, counted by their advisory's severity (the workflow token's
  `vulnerability-alerts: read`);
- code-scanning: the open code scanning alerts on main, counted by their rule's security severity, else its
  severity: CodeQL's (codeql.yml) and the OSV scan's (dependency-advisories.yml), `security-events: read`;
- cargo-advisories: the advisories `Cargo advisories` (dependency-advisories.yml) names in `advisory`
  annotations in main's newest whole-tree run with a verdict (the nightly or a manual run, root ADR-0628).
  cargo-deny also refuses RustSec's unmaintained and unsound notices (deny.toml), which GitHub's advisory
  database, and so Dependabot, does not carry.

A run's annotations are public, so a count says that an alert is open, not which: the rule and file stay
on the security tab, which only maintainers read (as codeql.yml's verdict did). Cargo's advisory names are
already public in that run's own annotations.

When GitHub cannot be read the job fails without a count: no verdict, and the one before stands.
"""

from __future__ import annotations

import importlib.util
import json
import os
import sys
from collections import Counter
from collections.abc import Callable, Iterable
from pathlib import Path

# The CI alarm's GitHub reader (a server error is asked again), beside this file.
_spec = importlib.util.spec_from_file_location("ci_alert", Path(__file__).with_name("ci_alert.py"))
ci_alert = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(ci_alert)

COUNT_TITLE = "security-alert-count"
ITEM_TITLE = "security-alert"
# Dependabot's and a security rule's levels, then a quality rule's (GitHub's code scanning `severity`).
SEVERITIES = ("critical", "high", "medium", "low", "error", "warning", "note")
CARGO_WORKFLOW = "dependency-advisories.yml"
CARGO_JOB = "Cargo advisories"
ADVISORY_TITLE = "advisory"
# The runs that scan the whole tree (root ADR-0628); a push's run judges only its own change.
WHOLE_TREE_EVENTS = ("schedule", "workflow_dispatch")
# Runs looked at for a verdict: a nightly that failed before the check spoke says nothing.
RUNS_READ = 3

Api = Callable[..., object]


class Unreadable(Exception):
    pass


def gh(path: str, paginate: bool = False) -> object:
    """One GitHub answer; with `paginate`, every page's items in one list."""
    try:
        answer = json.loads(ci_alert.gh_api(*(["--paginate", "--slurp"] if paginate else []), path))
    except RuntimeError as error:
        raise Unreadable(str(error)) from error
    return [item for page in answer for item in page] if paginate else answer


def counts(severities: Iterable[str]) -> str | None:
    """`high 19, medium 1` in severity order, or None when nothing is open."""
    tally = Counter(severities)
    rank = {severity: index for index, severity in enumerate(SEVERITIES)}
    return ", ".join(f"{severity} {tally[severity]}"
                     for severity in sorted(tally, key=lambda s: (rank.get(s, len(SEVERITIES)), s))) or None


def dependabot(repo: str, api: Api = gh) -> str | None:
    alerts = api(f"repos/{repo}/dependabot/alerts?state=open&per_page=100", paginate=True)
    return counts(alert["security_advisory"]["severity"] for alert in alerts)


def code_scanning(repo: str, api: Api = gh) -> str | None:
    alerts = api(f"repos/{repo}/code-scanning/alerts?state=open&ref=refs/heads/main&per_page=100", paginate=True)
    return counts(alert["rule"].get("security_severity_level") or alert["rule"].get("severity") or "unknown"
                  for alert in alerts)


def cargo_run_verdict(repo: str, run_id: int, api: Api = gh) -> list[str] | None:
    """The `<advisory> <package>` pairs a run's Cargo check names; None when it says nothing."""
    jobs = api(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100")["jobs"]
    job = next((job for job in jobs if job["name"] == CARGO_JOB), None)
    if job is None or job["conclusion"] not in ("success", "failure"):
        return None
    if job["conclusion"] == "success":
        return []
    notes = api(f"repos/{repo}/check-runs/{job['id']}/annotations?per_page=100")
    named = {note["message"].strip() for note in notes
             if note.get("annotation_level") == "failure" and note.get("title") == ADVISORY_TITLE}
    return sorted(named) or None  # a failed setup is not an advisory


def cargo_advisories(repo: str, api: Api = gh) -> str | None:
    runs = []
    for event in WHOLE_TREE_EVENTS:
        listed = api(f"repos/{repo}/actions/workflows/{CARGO_WORKFLOW}/runs"
                     f"?branch=main&event={event}&status=completed&per_page={RUNS_READ}")
        runs += listed["workflow_runs"]
    for run in sorted(runs, key=lambda run: run["created_at"], reverse=True)[:RUNS_READ]:
        named = cargo_run_verdict(repo, run["id"], api)
        if named is not None:
            return f"{len(named)} ({', '.join(named)})" if named else None
    # A check that has not spoken for days is news too: nothing else would say so.
    return f"no verdict in main's last {RUNS_READ} nightly or manual runs of {CARGO_WORKFLOW}"


SOURCES: dict[str, Callable[[str, Api], str | None]] = {
    "dependabot": dependabot, "code-scanning": code_scanning, "cargo-advisories": cargo_advisories}


def findings(repo: str, api: Api = gh) -> list[str]:
    """One `<source>: <what is open>` per source with something open."""
    return [f"{name}: {found}" for name, read in SOURCES.items() if (found := read(repo, api))]


def escape(message: str) -> str:
    """A workflow command's message (GitHub's toolkit escaping)."""
    return message.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def main(api: Api = gh) -> int:
    repo = os.environ["GITHUB_REPOSITORY"]
    try:
        found = findings(repo, api)
    except (Unreadable, KeyError, TypeError, ValueError) as error:
        # No count annotation: ci_alert.py reads no verdict, and the one before stands.
        print(f"security-alerts: GitHub unreadable, no verdict: {type(error).__name__}: {error}", file=sys.stderr)
        return 1
    if not found:
        print("security-alerts: nothing open")
        return 0
    print(f"::error title={COUNT_TITLE}::{len(found)}")
    for item in found:
        print(f"::error title={ITEM_TITLE}::{escape(item)}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
