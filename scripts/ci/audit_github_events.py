#!/usr/bin/env python3
"""Write GitHub's record of merged pull requests and releases for the audit chain.

The audit chain's importer runs on AWS (audit/import, orchestration/foundation_dagster/audit.py) and holds no GitHub
credential. This runs in GitHub Actions (.github/workflows/audit-events.yml), reads with the workflow's own token and
writes as its own role (perfectory-ci-audit, not the apply role whose runs it records) through GitHub's OIDC (no stored
key), one object per event under the contract's audit.github_prefix of audit.bucket (config/aws-platform.contract.json):

- github/pull_request/<number>.json: a merged pull request, who merged it and its merge commit;
- github/deploy/<run id>-<attempt>.json: a completed run that changed production, a release whatever stack it got to or
  the services put back (service-back.yml): its conclusion and the pull requests a release shipped, the squash subjects
  `(#N)` between the head of the successful release before it and its own head (main is linear).

Partial: it lists what the bucket holds and writes only what is missing, each object create-only (If-None-Match), so
two runs never rewrite one. A normal run reads the newest page of each; --full reads everything (the first run, which
finds no deploy object, reads everything by itself). A deploy whose successful predecessor lies past what it read is
left for a later --full run rather than written without its shipped pull requests.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = ROOT / "platforms/foundation-platform/config/aws-platform.contract.json"
RELEASE, BACK = "release.yml", "service-back.yml"
# The last releases applied by runs of their own, which the next deploy stops reading.
APART = "aws-apply.yml"
# A release's jobs that change production: a stack's (aws-apply.yml's job, inside the release's own), and two beside them.
CHANGES = re.compile(r".+ / Apply|Deploy the Workers|Roll the CI's own permissions back")
SUBJECT_PULL_REQUEST = re.compile(r"\(#([1-9][0-9]*)\)$")


def gh_json(path: str, paginate: bool = False):
    """GET path through the gh CLI (GH_TOKEN): the answer, or with paginate the list of every page's answer."""
    args = ["gh", "api", "-H", "Accept: application/vnd.github+json", path]
    if paginate:
        args += ["--paginate", "--slurp"]
    return json.loads(subprocess.run(args, capture_output=True, text=True, encoding="utf-8", check=True).stdout)


def gh_items(path: str, paginate: bool, key: str | None = None) -> list:
    """The items of a listing, the first page or every page; `key` names the list in an object answer."""
    pages = gh_json(path, paginate) if paginate else [gh_json(path)]
    return [item for page in pages for item in (page[key] if key else page)]


def person(user: dict | None) -> dict | None:
    return None if not user else {"id": user["id"], "login": user["login"]}


def pull_request_object(pull: dict) -> tuple[str, dict]:
    return f"pull_request/{pull['number']}.json", {
        "kind": "pull_request",
        "number": pull["number"],
        "title": pull["title"],
        "author": person(pull.get("user")),
        "merged_at": pull["merged_at"],
        "merged_by": person(pull.get("merged_by")),
        "merge_commit_sha": pull["merge_commit_sha"],
        "base": pull["base"]["ref"],
        "url": pull["html_url"],
    }


def shipped(subjects: list[str]) -> list[int]:
    """The pull requests a range of main's squash commits names, oldest first."""
    return [int(match.group(1)) for subject in subjects if (match := SUBJECT_PULL_REQUEST.search(subject))]


def deploy_key(run: dict) -> str:
    return f"deploy/{run['id']}-{run['run_attempt']}.json"


def workflow_of(run: dict) -> str:
    return run["path"].split("@")[0].rsplit("/", 1)[-1]


def changed_production(repo: str, run: dict) -> bool:
    """Whether the release began to change any of it. One replaced while it waited did not, and neither did a run from
    before releases applied what they built."""
    jobs = gh_json(f"repos/{repo}/actions/runs/{run['id']}/attempts/{run['run_attempt']}/jobs?per_page=100")["jobs"]
    return any(CHANGES.fullmatch(job["name"]) and job["conclusion"] not in (None, "skipped") for job in jobs)


def deploy_objects(runs: list[dict], compare, complete: bool) -> dict[str, dict]:
    """Every run whose shipped pull requests can be told. A failed run ships nothing, nor does one that puts the services back. A successful run ships the
    range from the head of the successful run before it (by creation) to its own. The earliest successful run read
    has its predecessor past what was read unless `complete` (every run was read): it is left for a --full run; with
    `complete` it is the first release ever, whose since_sha is null."""
    ordered = sorted(runs, key=lambda run: (run["created_at"], run["id"], run["run_attempt"]))
    objects, previous = {}, None
    for run in ordered:
        body = {
            "kind": "deploy",
            "workflow": workflow_of(run).removesuffix(".yml"),
            "run_id": run["id"],
            "run_attempt": run["run_attempt"],
            "head_sha": run["head_sha"],
            "conclusion": run["conclusion"],
            "started_at": run.get("run_started_at") or run["created_at"],
            "finished_at": run["updated_at"],
            "event": run["event"],
            "actor": person(run.get("triggering_actor") or run.get("actor")),
            "url": run["html_url"],
            "since_sha": None,
            "shipped": [],
        }
        if run["conclusion"] == "success" and workflow_of(run) != BACK:
            if previous is None and not complete:
                previous = run
                continue
            if previous is not None:
                body["since_sha"] = previous["head_sha"]
                body["shipped"] = shipped(compare(previous["head_sha"], run["head_sha"]))
            previous = run
        objects[deploy_key(run)] = body
    return objects


def existing(bucket: str, prefix: str) -> set[str]:
    out = subprocess.run(["aws", "s3api", "list-objects-v2", "--bucket", bucket, "--prefix", prefix,
                          "--query", "Contents[].Key", "--output", "json"],
                         capture_output=True, text=True, encoding="utf-8", check=True).stdout
    return set(json.loads(out) or [])


def put(bucket: str, key: str, body: dict, scratch: Path) -> bool:
    """Write one object create-only; False when another run wrote it first (412)."""
    path = scratch / "event.json"
    path.write_text(json.dumps(body, sort_keys=True, ensure_ascii=False) + "\n", encoding="utf-8")
    result = subprocess.run(["aws", "s3api", "put-object", "--bucket", bucket, "--key", key, "--body", str(path),
                             "--content-type", "application/json", "--if-none-match", "*"],
                            capture_output=True, text=True, encoding="utf-8", check=False)
    if result.returncode == 0:
        return True
    if "PreconditionFailed" in result.stderr:
        return False
    raise SystemExit(f"audit-github-events: writing {key} failed: {redact(result.stderr).strip()[-500:]}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--repository", required=True, help="owner/name")
    parser.add_argument("--full", action="store_true", help="read every merged pull request and every release")
    parser.add_argument("--scratch", type=Path, required=True)
    arguments = parser.parse_args(argv)
    audit = json.loads(CONTRACT.read_text(encoding="utf-8"))["audit"]
    bucket, prefix = audit["bucket"], audit["github_prefix"]
    held = existing(bucket, prefix)
    full = arguments.full or not any(key.startswith(f"{prefix}deploy/") for key in held)
    repo = arguments.repository
    pulls = gh_items(f"repos/{repo}/pulls?state=closed&base=main&sort=updated&direction=desc&per_page=100", full)
    runs = [run for workflow in (RELEASE, BACK, APART)
            for run in gh_items(f"repos/{repo}/actions/workflows/{workflow}/runs?branch=main&status=completed&per_page=100",
                                full, "workflow_runs")
            if run.get("conclusion") and (workflow != RELEASE or f"{prefix}{deploy_key(run)}" in held or changed_production(repo, run))]

    def compare(base: str, head: str) -> list[str]:
        commits = gh_json(f"repos/{repo}/compare/{base}...{head}").get("commits", [])
        return [commit["commit"]["message"].split("\n", 1)[0] for commit in commits]

    objects = dict(pull_request_object(pull) for pull in pulls if pull.get("merged_at"))
    objects.update(deploy_objects(runs, compare, full))
    arguments.scratch.mkdir(parents=True, exist_ok=True)
    written = 0
    for key, body in sorted(objects.items()):
        if f"{prefix}{key}" in held:
            continue
        written += put(bucket, f"{prefix}{key}", body, arguments.scratch)
    print(f"audit-github-events wrote={written} held={len(held)} read_pull_requests={len(pulls)} "
          f"read_runs={len(runs)} full={str(full).lower()}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
