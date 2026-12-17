#!/usr/bin/env python3
"""Say when main is red: the run fails and names each red job in an annotation (root ADR-0554).

  main_health.py [--dry-run] [--as-of TIME] [--repository OWNER/NAME]   (GH_TOKEN, read only)

A pull request and the merge queue run only what a change reaches (root ADR-0313), and a push to
main repeats nothing the queue passed. So a break that slipped past the selection shows nowhere on
main itself: on 2026-11-11 #1268 and #1302 each left a test failing on main, every push run on main
stayed green, and the only sign was other pull requests failing in the queue. The fixes were opened
57 and 115 minutes after the merge, by whoever happened to read a queue failure.

This reads the runs GitHub already made and decides, per job, from what last happened to it:

- a job of a gating workflow that last FAILED (a step failed; a runner that died is not a verdict,
  root ADR-0421) on main itself (the nightly full run, a manual run, or a push run) in the last 26
  hours is red;
- a job that last failed in the merge queue for two different pull requests in a row in the last 3
  hours, with no success of that job between or after them, is red: one queue failure is that pull
  request's own;
- a later success of the same job anywhere on main's line (queue, push, nightly) clears it. A
  skipped job says nothing.

A workflow of WARN_WORKFLOWS gates nothing but should still be seen: its job that would be red is a warning
annotation (`main-warn`) and leaves the run green.

The verdict is the run itself: green when no job is red; failed, with a `main-red-count` annotation
and one `main-red` annotation per job, when some are. When the verdict changes, the workflow's
`alert` job tells Slack #alerts through the platform's alarm topic (scripts/ci/ci_alert.py, W123; until
2026-12-04 the data host's service checks relayed it). Until 2026-11-21 this kept a GitHub issue open; issues are
off in this repository, so from 11-14 the red nightly jobs reached no one.

Each red job that failed on main itself also carries its `blame` (owner 2026-12-17, option B: main's own
push runs are checked, no required status check): the commits between the job's last success on main and
its first failure there, each with the worker branch (`w/<topic>`) whose history has the same subject, and
whether the change-scope selector would have run that workflow for it (`in_scope`). When exactly one
suspect was in scope it is the `culprit`; when none was, the selection missed it or the cause is outside
the tree. When the red jobs' culprits are one commit, each certain (`revert_target`), the workflow's `revert` job
reverts it on main (scripts/ci/revert_culprit.py, ADR-0661 덧붙임 2026-12-18).
"""

from __future__ import annotations

import argparse
import functools
import json
import os
import re
import subprocess
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path, PurePosixPath
from typing import Callable

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
# The annotations scripts/ci/ci_alert.py reads. GitHub keeps 10 error annotations of a step: the count,
# then at most RED_ANNOTATIONS jobs.
COUNT_TITLE = "main-red-count"
JOB_TITLE = "main-red"
RED_ANNOTATIONS = 9
WARN_TITLE = "main-warn"
# Root ADR-0294 path B (W126e): the compiler cache's one writer gates nothing, so a failure there slows the next pull
# requests but breaks none of them.
WARN_WORKFLOWS = frozenset({"ci-compiler-cache-fill.yml"})
# Runs that speak for main's own tree, and the queue, which speaks for main plus one pull request.
MAIN_EVENTS = frozenset({"push", "schedule", "workflow_dispatch"})
QUEUE_EVENT = "merge_group"
QUEUE_PULL_REQUEST = re.compile(r"^gh-readonly-queue/main/pr-(\d+)-")
# A queue failure counts for 3 hours: a job main still breaks fails again for the next pull request
# that reaches it, and a job nothing reaches blocks nobody. Main's own runs count past one nightly.
QUEUE_HOURS = 3
MAIN_HOURS = 26
# Failed runs are read 100 a page; 2026-11-11 had about 150 in a day.
FAILURE_PAGES = 5
# How many newer successful runs of a workflow are opened to look for the job's success: more than
# one workflow ran in any 3 hours measured (37 on 2026-11-11 21-24Z).
SUCCESS_LOOKBACK = 40
STAMP = "%Y-%m-%dT%H:%M:%SZ"
# A range longer than this is named by its size only: the selector's answer per commit costs one API call each.
MAX_SUSPECTS = 20
# Blame costs API calls; the first few red jobs say who broke main, the rest are usually the same break.
BLAMED_JOBS = 3
WORKER_BRANCHES = "w/"


class GitHubUnreadable(Exception):
    pass


def source(run: dict) -> str | None:
    """`main`, `pr-<n>` for a queue run, or None for a run that says nothing about main."""
    if run.get("event") == QUEUE_EVENT:
        match = QUEUE_PULL_REQUEST.match(run.get("head_branch") or "")
        return f"pr-{match.group(1)}" if match else None
    if run.get("event") in MAIN_EVENTS and run.get("head_branch") == "main":
        return "main"
    return None


def failed_jobs(jobs: list[dict]) -> list[str]:
    """The jobs a step failed in. `required/*` only repeats the jobs it gathers."""
    return sorted(
        job["name"]
        for job in jobs
        if job.get("conclusion") == "failure"
        and not job["name"].startswith("required/")
        and any(step.get("conclusion") == "failure" for step in job.get("steps") or [])
    )


def red(observations: list[dict]) -> list[dict]:
    """The observations that make one job red: [] when it is not.

    Each observation is {"at": ISO time, "outcome": "fail"|"pass", "source": "main"|"pr-<n>", "url"}.
    """
    streak: list[dict] = []
    for observation in sorted(observations, key=lambda o: o["at"]):
        if observation["outcome"] == "pass":
            streak = []
        else:
            streak.append(observation)
    if any(o["source"] == "main" for o in streak):
        return streak
    if len({o["source"] for o in streak}) >= 2:
        return streak
    return []


def annotate(message: str) -> str:
    """A workflow-command message: GitHub reads `%`, CR and LF as escapes."""
    return message.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def verdict_lines(found: dict[tuple[str, str], list[dict]], blamed: dict[tuple[str, str], dict] | None = None) -> list[str]:
    """The workflow commands that carry a red verdict: the count, then each job (JSON messages). A job's
    `blame` rides in its message; scripts/ci/ci_alert.py does not count it as a change of the verdict."""
    lines = [f"::error title={COUNT_TITLE}::{len(found)}"]
    for workflow, job in sorted(found)[:RED_ANNOTATIONS]:
        item = {"workflow": workflow, "job": job}
        if (blamed or {}).get((workflow, job)):
            item["blame"] = blamed[(workflow, job)]
        message = json.dumps(item, ensure_ascii=False)
        lines.append(f"::error title={JOB_TITLE}::{annotate(message)}")
    return lines


def render(found: dict[tuple[str, str], list[dict]], blamed: dict[tuple[str, str], dict] | None = None) -> str:
    lines = [
        "main 에서 다음 작업이 실패하고 있어요(루트 ADR-0554). 같은 작업이 다시 통과하면 이 실행이 초록으로 돌아와요.",
        "`(멈춤: …)` 은 제 워크플로의 가장 긴 timeout-minutes 를 넘겨 진행 중인 작업이에요. 다시 돌리거나 취소해요.",
        "",
        "| 워크플로 | 작업 | 근거 |",
        "|---|---|---|",
    ]
    for (workflow, job), streak in sorted(found.items()):
        evidence = ", ".join(f"[{o['source']}]({o['url']})" for o in streak[-4:])
        lines.append(f"| {workflow} | {job} | {evidence} |")
    for (workflow, job), blame in sorted((blamed or {}).items()):
        lines += ["", f"**{workflow} / {job}** 범인 후보 {blame['commits']}개 ({blame['range']})"
                  + (f", 범인: `{blame['culprit']}`" if blame.get("culprit") else "")]
        for suspect in blame.get("suspects", []):
            scope = {True: "영향 범위 안", False: "영향 범위 밖", None: "범위 모름"}[suspect["in_scope"]]
            lines.append(f"- `{suspect['sha']}` {suspect['subject']} — {suspect['branch'] or '가지 모름'}, {scope}")
    lines += [
        "",
        "빨강을 낸 커밋의 작업이 그날 고쳐 main 에 push 해요(ADR-0661).",
    ]
    return "\n".join(lines) + "\n"


def gating_workflows(root: Path = ROOT) -> frozenset[str]:
    """The workflow files that gate a pull request (tools/ci/change-scope.json lists every one). A
    schedule-only report (the cache budget, the advisories) speaks about the repository at that hour
    on its own."""
    contract = json.loads((root / "tools/ci/change-scope.json").read_text(encoding="utf-8"))
    return frozenset(contract["workflows"]) | frozenset(contract["unscoped"])


def gh(*args: str) -> str:
    out = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8")
    if out.returncode != 0:
        raise GitHubUnreadable(f"gh {' '.join(args[:3])}: {redact(out.stderr).strip()}")
    return out.stdout


def api(path: str) -> dict:
    return json.loads(gh("api", path))


def observe(repo: str, now: datetime, bounded: bool, gating: frozenset[str]) -> dict[tuple[str, str], list[dict]]:
    """Per (workflow, job): its failures (the queue's of the last QUEUE_HOURS, main's own of the last
    MAIN_HOURS) and its successes since the oldest of them. `bounded` leaves out what finished after
    `now`: the answer a past moment would have had."""
    until = now.strftime(STAMP)
    as_of = until if bounded else "9"  # "9" sorts after every ISO time: nothing is left out
    jobs_of: dict[int, list[dict]] = {}

    def jobs(run: dict) -> list[dict]:
        if run["id"] not in jobs_of:
            jobs_of[run["id"]] = api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        return jobs_of[run["id"]]

    def counts(run: dict) -> bool:
        return source(run) is not None and PurePosixPath(run["path"]).name in gating and run["updated_at"] <= as_of

    failed: list[dict] = []
    windows = [(QUEUE_EVENT, "", QUEUE_HOURS)] + [(event, "&branch=main", MAIN_HOURS) for event in sorted(MAIN_EVENTS)]
    for event, branch, hours in windows:
        since = (now - timedelta(hours=hours)).strftime(STAMP)
        for page in range(1, FAILURE_PAGES + 1):
            listed = api(
                f"repos/{repo}/actions/runs?event={event}{branch}&status=failure&per_page=100&page={page}&created={since}..{until}"
            )["workflow_runs"]
            failed += listed
            if len(listed) < 100:
                break
    failures: dict[tuple[str, str], list[dict]] = {}
    workflow_ids: dict[str, int] = {}
    for run in failed:
        if not counts(run):
            continue
        for job in failed_jobs(jobs(run)):
            workflow_ids[run["name"]] = run["workflow_id"]
            failures.setdefault((run["name"], job), []).append(
                {"at": run["updated_at"], "outcome": "fail", "source": source(run), "url": run["html_url"],
                 "file": PurePosixPath(run["path"]).name, "sha": run.get("head_sha"), "workflow_id": run["workflow_id"]}
            )
    for (workflow, job), observations in failures.items():
        oldest = min(o["at"] for o in observations)
        latest = max(o["at"] for o in observations)
        newer = api(
            f"repos/{repo}/actions/workflows/{workflow_ids[workflow]}/runs?status=success&per_page=50&created={oldest}..{until}"
        )["workflow_runs"]
        for run in [run for run in newer if counts(run)][:SUCCESS_LOOKBACK]:  # newest first
            if any(j["name"] == job and j.get("conclusion") == "success" for j in jobs(run)):
                observations.append(
                    {"at": run["updated_at"], "outcome": "pass", "source": source(run), "url": run["html_url"]}
                )
                if run["updated_at"] > latest:
                    break  # a success after every failure: nothing older changes the answer
    return failures


def selector_answer(file: str, changed: set[str], root: Path = ROOT) -> bool | None:
    """Whether the change-scope selector runs `file` for a change of `changed`; None when the selector is not in
    this checkout. An unscoped workflow runs for every change."""
    try:
        import change_scope as cs  # noqa: PLC0415 (absent from a sparse checkout)
        contract = cs.load_contract(root)
    except (ImportError, OSError, ValueError):
        return None
    if file in contract.get("unscoped", {}):
        return True
    if file not in contract.get("workflows", {}):
        return None
    return cs.decide(contract, file, "pull_request", changed, root)[0]


def branch_subjects(repo: str) -> dict[str, str]:
    """First line of each commit message -> the worker branch whose last 30 commits carry it. A worker rebases and
    pushes its branch, then the same commits to main, so the subject is what the two share, not the SHA."""
    found: dict[str, str] = {}
    for ref in api(f"repos/{repo}/git/matching-refs/heads/{WORKER_BRANCHES}"):
        branch = ref["ref"].removeprefix("refs/heads/")
        for commit in api(f"repos/{repo}/commits?sha={branch}&per_page=30"):
            found.setdefault(commit["commit"]["message"].splitlines()[0], branch)
    return found


def blame(repo: str, job: str, streak: list[dict], branches: Callable[[], dict[str, str]], root: Path = ROOT) -> dict | None:
    """The commits between `job`'s last success on main and its first failure there, or None when there is no
    failure on main or no earlier success to measure from."""
    first = next((o for o in sorted(streak, key=lambda o: o["at"]) if o["source"] == "main" and o.get("sha")), None)
    if first is None:
        return None
    runs = api(f"repos/{repo}/actions/workflows/{first['workflow_id']}/runs?branch=main&status=success"
               f"&per_page=30&created=*..{first['at']}")["workflow_runs"]
    green = next((run["head_sha"] for run in runs if source(run) == "main" and any(
        j["name"] == job and j.get("conclusion") == "success"
        for j in api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"])), None)
    if green is None:
        return None
    commits = api(f"repos/{repo}/compare/{green}...{first['sha']}")["commits"]
    found = {"range": f"{green[:10]}...{first['sha'][:10]}", "commits": len(commits), "culprit": None}
    if len(commits) > MAX_SUSPECTS:
        return found
    suspects = []
    for commit in commits:
        subject = commit["commit"]["message"].splitlines()[0]
        changed = {f["filename"] for f in api(f"repos/{repo}/commits/{commit['sha']}").get("files", [])}
        suspects.append({"sha": commit["sha"][:10], "full_sha": commit["sha"], "subject": subject[:120],
                         "branch": branches().get(subject), "in_scope": selector_answer(first["file"], changed, root)})
    in_scope = [s for s in suspects if s["in_scope"]]
    found["suspects"] = suspects
    found["culprit"] = in_scope[0]["sha"] if len(in_scope) == 1 else (suspects[0]["sha"] if len(suspects) == 1 else None)
    return found


def blame_all(repo: str, found: dict[tuple[str, str], list[dict]]) -> dict[tuple[str, str], dict]:
    """Blame for the first BLAMED_JOBS red jobs; GitHub unreadable leaves a job unblamed, never the verdict unsaid."""
    blamed: dict[tuple[str, str], dict] = {}
    branches = functools.cache(lambda: branch_subjects(repo))
    for (workflow, job), streak in sorted(found.items())[:BLAMED_JOBS]:
        try:
            if (answer := blame(repo, job, streak, branches)) is not None:
                blamed[(workflow, job)] = answer
        except (GitHubUnreadable, KeyError) as error:
            print(f"::warning title=main-blame-unreadable::{annotate(f'{workflow} / {job}: {error}')}")
    return blamed


def revert_target(blamed: dict[tuple[str, str], dict], stalled: dict[tuple[str, str], list[dict]]) -> dict | None:
    """The suspect to revert, or None unless it is certain (owner 2026-12-18, ADR-0661 덧붙임): a red job's blame is
    certain when exactly one suspect was in the selector's scope and every other was out of it (unknown scope is not
    certain); a stalled or unblamed job says nothing; the certain jobs must all name the same commit; a revert is never
    reverted."""
    culprits: dict[str, dict] = {}
    for key, answer in blamed.items():
        suspects = answer.get("suspects") or []
        in_scope = [s for s in suspects if s["in_scope"] is True]
        if key in stalled or len(in_scope) != 1 or any(s["in_scope"] is None for s in suspects):
            continue
        culprits[in_scope[0]["full_sha"]] = in_scope[0]
    if len(culprits) != 1:
        return None
    suspect = next(iter(culprits.values()))
    return None if suspect["subject"].startswith('Revert "') else suspect


def reverted_already(repo: str, sha: str) -> bool:
    """Whether main's recent history holds the revert of `sha` (once only); unreadable counts as yes, so no revert."""
    try:
        commits = api(f"repos/{repo}/commits?sha=main&per_page=50")
    except GitHubUnreadable:
        return True
    return any(f"This reverts commit {sha}" in c["commit"]["message"] for c in commits)


def revert_outputs(target: dict | None, found: dict[tuple[str, str], list[dict]]) -> dict[str, str]:
    """What the `revert` job reads: the full SHA (empty: no revert) and the red workflow files it runs again on main."""
    files = sorted({o["file"] for streak in found.values() for o in streak if o.get("file")})
    return {"revert": (target or {}).get("full_sha", ""), "revert_subject": (target or {}).get("subject", ""),
            "revert_branch": (target or {}).get("branch") or "", "red_workflows": json.dumps(files)}


def job_limit_minutes(path: str, root: Path = ROOT) -> int:
    """The longest a job of this workflow file may run: its largest `timeout-minutes` (every job declares one,
    scripts/guard/public-repository-safety.sh). GitHub ends a job past its own, so one running longer is stuck."""
    text = (root / path).read_text(encoding="utf-8")
    return max(int(minutes) for minutes in re.findall(r"^\s*timeout-minutes:\s*(\d+)\s*$", text, re.MULTILINE))


def stuck(repo: str, now: datetime, gating: frozenset[str], root: Path = ROOT) -> dict[tuple[str, str], list[dict]]:
    """Per (workflow, job): a job of main's or the queue's run still in progress past its file's longest timeout.

    The host's deploy waits on a running check (scripts/deploy/release_checks.py); 2026-12-02 GitHub's Actions
    outage left a check running for hours and the deploy waited silently. A job GitHub should have ended says so here,
    and the alert job carries it to Slack like a red one."""
    until = now.strftime(STAMP)
    since = (now - timedelta(hours=MAIN_HOURS)).strftime(STAMP)
    found: dict[tuple[str, str], list[dict]] = {}
    for event, branch in [(QUEUE_EVENT, "")] + [(event, "&branch=main") for event in sorted(MAIN_EVENTS)]:
        runs = api(f"repos/{repo}/actions/runs?event={event}{branch}&status=in_progress&per_page=100&created={since}..{until}")
        for run in runs["workflow_runs"]:
            if source(run) is None or PurePosixPath(run["path"]).name not in gating:
                continue
            limit = job_limit_minutes(run["path"], root)
            for job in api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]:
                started = job.get("started_at")
                if job.get("status") != "in_progress" or not started:
                    continue
                if now - datetime.fromisoformat(started.replace("Z", "+00:00")) > timedelta(minutes=limit):
                    found[(run["name"], f"{job['name']} (멈춤: {limit}분 넘게 진행 중)")] = [
                        {"at": started, "outcome": "stuck", "source": source(run), "url": job.get("html_url") or run["html_url"]}
                    ]
    return found


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--dry-run", action="store_true")
    parser.add_argument("--repository", default=None, help="owner/name; default GITHUB_REPOSITORY")
    parser.add_argument("--as-of", default=None, help="ISO time: what a past moment would have answered (reports nothing)")
    args = parser.parse_args(argv)
    repo = args.repository or os.environ["GITHUB_REPOSITORY"]
    now = datetime.fromisoformat(args.as_of.replace("Z", "+00:00")) if args.as_of else datetime.now(timezone.utc)
    try:
        gating = gating_workflows()
        observed = observe(repo, now, bool(args.as_of), gating | WARN_WORKFLOWS)
        stalled = {} if args.as_of else stuck(repo, now, gating)
    except GitHubUnreadable as error:
        # A 502 or a spent rate limit is not a verdict on main. The run fails with no main-red-count,
        # so ci_alert.py keeps the verdict before it; the next run asks again.
        print(f"::warning title=main-health-unreadable::{annotate(str(error))}")
        return 0 if args.dry_run or args.as_of else 1
    found = {key: streak for key, observations in observed.items() if (streak := red(observations))}
    warned = {key: streak for key, streak in found.items() if streak[-1].get("file") in WARN_WORKFLOWS}
    for (workflow, job), streak in sorted(warned.items()):
        print(f"main-health: WARN {workflow} / {job}: {', '.join(o['source'] for o in streak)}")
        print(f"::warning title={WARN_TITLE}::{annotate(json.dumps({'workflow': workflow, 'job': job}, ensure_ascii=False))}")
    found = {key: streak for key, streak in found.items() if key not in warned} | stalled
    for (workflow, job), streak in sorted(found.items()):
        print(f"main-health: RED {workflow} / {job}: {', '.join(o['source'] for o in streak)}")
    print(f"main-health: {len(found)} red job(s) as of {now.strftime(STAMP)}")
    if args.as_of or not found:
        return 0
    blamed = blame_all(repo, found)
    for (workflow, job), answer in sorted(blamed.items()):
        print(f"main-health: BLAME {workflow} / {job}: {json.dumps(answer, ensure_ascii=False)}")
    target = revert_target(blamed, stalled)
    if target and reverted_already(repo, target["full_sha"]):
        # Reverted by an earlier run, whose workflows have not turned main green yet: no second revert job.
        target = None
    outputs = revert_outputs(target, found)
    print(f"main-health: REVERT {outputs['revert'] or 'none'} {outputs['revert_subject']}")
    if args.dry_run:
        return 0
    for line in verdict_lines(found, blamed):
        print(line)
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.writelines(f"{name}={value}\n" for name, value in outputs.items())
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(render(found, blamed))
    return 1

if __name__ == "__main__":
    sys.exit(main())
