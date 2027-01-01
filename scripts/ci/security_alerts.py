#!/usr/bin/env python3
"""Say which security alerts are open on main, by source and severity.

  security_alerts.py      (GH_TOKEN, GITHUB_REPOSITORY)

The job's verdict, in the shape scripts/ci/ci_alert.py reads (like main_health.py and repository_drift.py):
green when nothing is open; otherwise it fails with a `security-alert-count` annotation and one
`security-alert` annotation per source that has something open. security-alerts.yml then tells Slack
#alerts once per change. The sources:

- dependabot: the open Dependabot alerts, counted by their advisory's severity (the workflow token's
  `vulnerability-alerts: read`);
- code-scanning: the open code scanning alerts on main, counted by their rule's security severity, else its
  severity: CodeQL's (codeql.yml) and the OSV scan's (dependency-advisories.yml), `security-events: read`;
- osv-scan: the daily OSV scan of main, when it has not run for SCAN_DAYS;
- images: the advisories a deployed image's own project published against the version we pin
  (tools/technology-versions.contract.json), and Node's security releases newer than ours. A project's advisory
  reaches OSV and Dependabot weeks later or never: ten of Zitadel's, one critical, were in neither on 2026-12-22.

A run's annotations are public, so a count says that an alert is open, not which: the rule and file stay
on the security tab, which only maintainers read (as codeql.yml's verdict did).

When GitHub cannot be read the job fails without a count: no verdict, and the one before stands.
"""

from __future__ import annotations

import json
import os
import re
import sys
import urllib.request
from collections import Counter
from collections.abc import Callable, Iterable
from datetime import datetime, timedelta, timezone
from pathlib import Path

# The CI alarm's GitHub reader (a server error is asked again), beside this file. A plain import, so
# test_workflow_sparse_checkouts.py follows it to ci_alert.py and its redact.py.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import ci_alert  # noqa: E402

COUNT_TITLE = "security-alert-count"
ITEM_TITLE = "security-alert"
# Dependabot's and a security rule's levels, then a quality rule's (GitHub's code scanning `severity`).
SEVERITIES = ("critical", "high", "medium", "low", "error", "warning", "note")

# The OSV scan is daily; a scan that stopped files no alert, so its silence is a finding.
SCAN_DAYS = 3

CONTRACT = Path(__file__).resolve().parents[2] / "tools" / "technology-versions.contract.json"
# The project behind each image AWS runs that is not ours nor an operating system's.
IMAGE_PROJECTS = {
    "caddy": "caddyserver/caddy",
    "cloudflare/cloudflared": "cloudflare/cloudflared",
    "getmeili/meilisearch": "meilisearch/meilisearch",
    "ghcr.io/openfga/openfga": "openfga/openfga",
    "ghcr.io/zitadel/zitadel": "zitadel/zitadel",
    "quay.io/lakekeeper/catalog": "lakekeeper/lakekeeper",
}
NODE_RELEASES = "https://nodejs.org/dist/index.json"
# `1.2.3`, `v1.2.3`, `openfga-0.2.58`, `4.0.0-rc.1`; a pre-release is read as its release.
VERSION = r"(?:[a-z]+-)?v?(\d+(?:\.\d+)*)(?:-[a-z][0-9a-z.]*)?"
SPAN = re.compile(rf"{VERSION}\s*-\s*{VERSION}", re.IGNORECASE)
BOUND = re.compile(rf"(>=|<=|>|<|=)?\s*{VERSION}(?=[\s,|]|$)", re.IGNORECASE)

Api = Callable[..., object]


class Unreadable(Exception):
    pass


UNREAD = (Unreadable, OSError, KeyError, TypeError, ValueError)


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


def osv_scan(repo: str, api: Api = gh) -> str | None:
    newest = api(f"repos/{repo}/code-scanning/analyses?ref=refs/heads/main&tool_name=osv-scanner&per_page=1")
    since = datetime.now(timezone.utc) - timedelta(days=SCAN_DAYS)
    if newest and datetime.fromisoformat(newest[0]["created_at"]) >= since:
        return None
    return f"no scan of main in {SCAN_DAYS} days (dependency-advisories.yml)"


def version(text: str) -> tuple[int, ...]:
    return tuple(([int(part) for part in re.findall(r"\d+", text)] + [0, 0, 0])[:3])


def affected(pinned: str, ranges: str | None) -> bool:
    """Whether `pinned` is in an advisory's range. Each project writes its own way (229 read on 2026-12-23):
    `>= 1.0.0, < 1.2.3`, `>=1.8.5 <=1.11.2`, `3.0.0 - 3.4.15`, `<2.71.6, <2.70.8`, `2.57.0, 2.58.0`. A lower bound and
    the upper one after it are one span; any other bound is a span of its own. Text this cannot read counts."""
    text = SPAN.sub(r">=\1 <=\2", ranges or "")
    if BOUND.sub("", text).strip(" ,|") or not BOUND.search(text):
        return True
    held = version(pinned)
    compare = {">=": held.__ge__, "<=": held.__le__, ">": held.__gt__, "<": held.__lt__}
    for part in text.split("||"):
        spans: list[list[tuple[str, tuple[int, ...]]]] = []
        for sign, bound in BOUND.findall(part):
            if sign.startswith("<") and spans and len(spans[-1]) == 1 and spans[-1][0][0].startswith(">"):
                spans[-1].append((sign, version(bound)))
            else:
                spans.append([(sign, version(bound))])
        # `<2.41.6, <2.39.9, >=2.39.0`: a lower bound written last, under those upper ones, opens no span.
        if spans and len(spans[-1]) == 1 and spans[-1][0][0].startswith(">") and any(
                span[0][0].startswith("<") and span[0][1] > spans[-1][0][1] for span in spans):
            spans.pop()
        if any(all(compare.get(sign, held.__eq__)(bound) for sign, bound in span) for span in spans):
            return True
    return False


def node_releases() -> list[dict]:
    with urllib.request.urlopen(NODE_RELEASES, timeout=30) as answer:
        return json.load(answer)


def images(_repo: str, api: Api = gh, releases: Callable[[], list[dict]] = node_releases) -> str | None:
    contract = json.loads(CONTRACT.read_text(encoding="utf-8"))
    pins: dict[str, str] = {}
    for reference in contract["container_images"]:
        name, _, tag = reference.rpartition(":")
        # The newest of an image's tags is the one AWS runs; an older one is a local compose file's.
        if name in IMAGE_PROJECTS and version(tag) > version(pins.get(name, "")):
            pins[name] = tag
    found = []
    for name, project in IMAGE_PROJECTS.items():
        published = api(f"repos/{project}/security-advisories?state=published&per_page=100", paginate=True)
        ours = counts(advisory["severity"] or "unknown" for advisory in published
                      if any(affected(pins[name], hit["vulnerable_version_range"])
                             for hit in advisory["vulnerabilities"] or [{"vulnerable_version_range": None}]))
        if ours:
            found.append(f"{project.split('/')[1]} {ours}")
    node = version(contract["manifest_exact_pins"]["node"])
    fixes = [release["version"] for release in releases()
             if release["security"] and version(release["version"])[0] == node[0] and version(release["version"]) > node]
    if fixes:
        found.append(f"node security release {max(fixes, key=version)}")
    return "; ".join(found) or None


SOURCES: dict[str, Callable[[str, Api], str | None]] = {
    "dependabot": dependabot, "code-scanning": code_scanning, "osv-scan": osv_scan,
    "images": images}


def findings(repo: str, api: Api = gh) -> list[str]:
    """One `<source>: <what is open>` per source with something open. Other projects' answers must not silence our own
    alerts, so `images` unread is a finding; our own repository unread is no verdict (main)."""
    found = {}
    for name, read in SOURCES.items():
        try:
            found[name] = read(repo, api)
        except UNREAD as error:
            if name != "images":
                raise
            print(f"security-alerts: images unreadable: {type(error).__name__}: {error}", file=sys.stderr)
            found[name] = "unreadable"
    return [f"{name}: {what}" for name, what in found.items() if what]


def escape(message: str) -> str:
    """A workflow command's message (GitHub's toolkit escaping)."""
    return message.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def main(api: Api = gh) -> int:
    repo = os.environ["GITHUB_REPOSITORY"]
    try:
        found = findings(repo, api)
    except UNREAD as error:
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
