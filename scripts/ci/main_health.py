#!/usr/bin/env python3
"""Say when main is red: the run fails and names each red job in an annotation.

  main_health.py [--dry-run] [--as-of TIME] [--repository OWNER/NAME]   (GH_TOKEN, read only)

A pull request and a push run only what a change reaches. So a break that slipped
past the selection shows only on a later run on main: on 2026-11-11 #1268 and #1302 each left a test
failing on main, every push run on main stayed green, and the fixes were opened 57 and 115 minutes
after the merge, by whoever happened to read a failure.

This reads the runs GitHub already made and decides, per job, from what last happened to it:

- a job of a gating workflow that last FAILED (a step failed; a runner that died is not a verdict)
  on main itself (the nightly full run, a manual run, or a push run) in the last 26
  hours is red;
- the same for a workflow on a schedule that has no alarm of its own, since its failure otherwise reaches no one;
- a later success of the same job on main (push, nightly, manual) clears it. A skipped job says
  nothing.

The verdict is the run itself: green when no job is red; failed, with a `main-red-count` annotation
and one `main-red` annotation per job, when some are. When the verdict changes, the workflow's
`alert` job tells Slack #alerts through the platform's alarm topic (scripts/ci/ci_alert.py, W123; until
2026-12-04 the data host's service checks relayed it). Until 2026-11-21 this kept a GitHub issue open; issues are
off in this repository, so from 11-14 the red nightly jobs reached no one.

Each red job that failed on main itself also carries its `blame` (owner 2026-12-17, option B: main's own
push runs are checked, no required status check): the commits between the job's last success on main and
its first failure there, each with the worker branch (`w/<topic>`) whose history has the same subject, and
whether the change-scope selector would have run that job for it (`in_scope`). When exactly one
suspect was in scope it is the `culprit`; when none was, the selection missed it or the cause is outside
the tree. Each suspect also carries the `push` that brought it to main (GitHub's repository activity): a worker lands
its branch in one push, and main's push runs judge each push, so a push is the unit that broke main. When the red jobs
name one push, each certainly (`revert_target`), the workflow's `revert` job reverts that push's commits on main
(scripts/ci/revert_culprit.py).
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
# Runs that speak for main's own tree. They count past one nightly.
MAIN_EVENTS = frozenset({"push", "schedule", "workflow_dispatch"})
MAIN_HOURS = 26
SCHEDULE_DAYS = 8
# Failed runs are read 100 a page; 2026-11-11 had about 150 in a day.
FAILURE_PAGES = 5
# A job's success is looked for in every finished run of its workflow on main, whatever the run's own verdict, read
# 100 a page: 2026-12-21 the Compose smoke passed on main from 02:40 on, each time in a run another job failed or
# among a day of branch runs, and a search of the 50 newest wholly green runs of every branch never saw it, so main
# stayed red for 10 hours on a fixed job (and its blame measured from 48 commits back, too many to name a culprit).
MAIN_RUN_PAGES = 3
STAMP = "%Y-%m-%dT%H:%M:%SZ"
# A range longer than this is named by its size only: the selector's answer per commit costs one API call each.
MAX_SUSPECTS = 20
# Blame costs API calls; the first few red jobs say who broke main, the rest are usually the same break.
BLAMED_JOBS = 3
WORKER_BRANCHES = "w/"


class GitHubUnreadable(Exception):
    pass


def source(run: dict) -> str | None:
    """`main`, or None for a run that says nothing about main."""
    if run.get("event") in MAIN_EVENTS and run.get("head_branch") == "main":
        return "main"
    return None


# The jobs of a release that judge main's tree. Its others change production, and tell the alarm of a failure themselves:
# no push is to blame for one, nor reverted.
RELEASE_JUDGES = re.compile(r"What there is to build|Build |Go through the images ")


def failed_jobs(jobs: list[dict], file: str = "") -> list[str]:
    """The jobs a step failed in, of those that judge main's tree."""
    return sorted(
        job["name"]
        for job in jobs
        if job.get("conclusion") == "failure"
        and (file != "release.yml" or RELEASE_JUDGES.match(job["name"]))
        and any(step.get("conclusion") == "failure" for step in job.get("steps") or [])
    )


def red(observations: list[dict]) -> list[dict]:
    """The observations that make one job red: [] when it is not.

    Each observation is {"at": ISO time, "outcome": "fail"|"pass", "source": "main", "url"}.
    """
    streak: list[dict] = []
    for observation in sorted(observations, key=lambda o: o["at"]):
        if observation["outcome"] == "pass":
            streak = []
        else:
            streak.append(observation)
    return streak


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
        "main 에서 다음 작업이 실패하고 있어요. 같은 작업이 다시 통과하면 이 실행이 초록으로 돌아와요.",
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
            push = f", push `{suspect['push'][:10]}`" if suspect.get("push") else ""
            lines.append(f"- `{suspect['sha']}` {suspect['subject']} — {suspect['branch'] or '가지 모름'}, {scope}{push}")
    lines += [
        "",
        "빨강을 낸 커밋의 작업이 그날 고쳐 main 에 push 해요.",
    ]
    return "\n".join(lines) + "\n"


def gating_workflows(root: Path = ROOT) -> frozenset[str]:
    """The workflow files whose jobs a change runs: what tools/ci/change-scope.json names, and the release, which works out
    its own builds from what each image is made of."""
    contract = json.loads((root / "tools/ci/change-scope.json").read_text(encoding="utf-8"))
    return frozenset(job["workflow"] for job in contract["jobs"].values()) | {"release.yml"}


def scheduled_workflows(root: Path = ROOT) -> frozenset[str]:
    """The workflow files with a schedule that tell no one of their failure themselves. The cache budget failed every
    day for two months and nobody saw it; here a failed one is red until it passes, and no change is blamed for it."""
    texts = {file.name: file.read_text(encoding="utf-8") for file in (root / ".github/workflows").glob("*.yml")}
    return frozenset(name for name, text in texts.items()
                     if re.search(r"^  schedule:", text, re.MULTILINE) and "ci_alert.py" not in text)


def gh(*args: str) -> str:
    out = subprocess.run(["gh", *args], capture_output=True, text=True, encoding="utf-8", check=False)
    if out.returncode != 0:
        raise GitHubUnreadable(f"gh {' '.join(args[:3])}: {redact(out.stderr).strip()}")
    return out.stdout


def api(path: str) -> dict:
    return json.loads(gh("api", path))


def observe(repo: str, now: datetime, bounded: bool, gating: frozenset[str],
            scheduled: frozenset[str] = frozenset()) -> dict[tuple[str, str], list[dict]]:
    """Per (workflow, job): its failures on main of the last MAIN_HOURS (a `scheduled` file's scheduled runs: of the
    last SCHEDULE_DAYS, a week between two runs being usual) and its successes since the oldest of them.
    Runs are ordered by when they were made: a run re-run later still speaks for its own, older commit.
    `bounded` leaves out what finished after `now`: the answer a past moment would have had."""
    until = now.strftime(STAMP)
    as_of = until if bounded else "9"  # "9" sorts after every ISO time: nothing is left out
    jobs_of: dict[int, list[dict]] = {}

    def jobs(run: dict) -> list[dict]:
        if run["id"] not in jobs_of:
            jobs_of[run["id"]] = api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        return jobs_of[run["id"]]

    def counts(run: dict) -> bool:
        return source(run) is not None and PurePosixPath(run["path"]).name in gating | scheduled and run["updated_at"] <= as_of

    failed: list[dict] = []
    since = (now - timedelta(hours=MAIN_HOURS)).strftime(STAMP)
    for event in sorted(MAIN_EVENTS):
        start = (now - timedelta(days=SCHEDULE_DAYS)).strftime(STAMP) if event == "schedule" and scheduled else since
        for page in range(1, FAILURE_PAGES + 1):
            listed = api(
                f"repos/{repo}/actions/runs?event={event}&branch=main&status=failure&per_page=100&page={page}&created={start}..{until}"
            )["workflow_runs"]
            failed += [run for run in listed if run["updated_at"] >= since or PurePosixPath(run["path"]).name in scheduled - gating]
            if len(listed) < 100:
                break
    failures: dict[tuple[str, str], list[dict]] = {}
    workflow_ids: dict[str, int] = {}
    for run in failed:
        if not counts(run):
            continue
        for job in failed_jobs(jobs(run), PurePosixPath(run["path"]).name):
            workflow_ids[run["name"]] = run["workflow_id"]
            failures.setdefault((run["name"], job), []).append(
                {"at": run["created_at"], "outcome": "fail", "source": source(run), "url": run["html_url"],
                 "run": run["id"], "attempt": run["run_attempt"],
                 "file": PurePosixPath(run["path"]).name, "sha": run.get("head_sha"), "workflow_id": run["workflow_id"]}
            )
    for (workflow, job), observations in failures.items():
        oldest = min(o["at"] for o in observations)
        latest = max(o["at"] for o in observations)
        for run in main_runs(repo, workflow_ids[workflow], f"{oldest}..{until}"):  # newest first
            if not counts(run):
                continue
            if any(j["name"] == job and j.get("conclusion") == "success" for j in jobs(run)):
                observations.append(
                    {"at": run["created_at"], "outcome": "pass", "source": source(run), "url": run["html_url"]}
                )
                if run["created_at"] > latest:
                    break  # a success after every failure: nothing older changes the answer
    return failures


def main_runs(repo: str, workflow_id: int, created: str):
    """The finished runs of a workflow on main created in `created`, newest first, whatever each run's own verdict:
    a job's success counts in a run another job failed."""
    for page in range(1, MAIN_RUN_PAGES + 1):
        listed = api(f"repos/{repo}/actions/workflows/{workflow_id}/runs?branch=main&status=completed"
                     f"&per_page=100&page={page}&created={created}")["workflow_runs"]
        yield from listed
        if len(listed) < 100:
            return


def selector_answer(file: str, name: str, changed: set[str], root: Path = ROOT) -> bool | None:
    """Whether the change-scope selector runs `file`'s job shown as `name` for a change of `changed`; None when the
    selector is not in this checkout, or the job is the plan or the one that reads the others' results."""
    try:
        import change_scope as cs  # noqa: PLC0415 (absent from a sparse checkout)
        contract = cs.load_contract(root)
        blocks = cs._jobs((root / cs.WORKFLOWS / file).read_text(encoding="utf-8"))
    except (ImportError, OSError, ValueError):
        return None
    shown = {named.group(1) if (named := re.search(r"^    name: (.+)$", block, re.MULTILINE)) else job: job
             for job, block in blocks.items()}
    if (job := shown.get(name)) not in contract["jobs"]:
        return None
    return job in cs.select_jobs(contract, file, "pull_request", changed, root=root)


def branch_subjects(repo: str) -> dict[str, str]:
    """First line of each commit message -> the worker branch whose last 30 commits carry it. A worker rebases and
    pushes its branch, then the same commits to main, so the subject is what the two share, not the SHA."""
    found: dict[str, str] = {}
    for ref in api(f"repos/{repo}/git/matching-refs/heads/{WORKER_BRANCHES}"):
        branch = ref["ref"].removeprefix("refs/heads/")
        for commit in api(f"repos/{repo}/commits?sha={branch}&per_page=30"):
            found.setdefault(commit["commit"]["message"].splitlines()[0], branch)
    return found


def push_ends(repo: str) -> frozenset[str]:
    """The SHA each recent push left main at (GitHub's repository activity, newest 100 pushes)."""
    return frozenset(push["after"] for push in api(f"repos/{repo}/activity?ref=refs/heads/main&activity_type=push&per_page=100"))


def pushes_of(green: str, shas: list[str], ends: frozenset[str]) -> list[str | None]:
    """For each commit of green...last (oldest first), the SHA of the push that brought it (its last commit), or all
    None when the pushes are not known end to end: the range must start and end where a push left main."""
    if green not in ends or not shas or shas[-1] not in ends:
        return [None] * len(shas)
    found: list[str | None] = []
    start = 0
    for index, sha in enumerate(shas):
        if sha in ends:
            found += [sha] * (index + 1 - start)
            start = index + 1
    return found


def blame(repo: str, job: str, streak: list[dict], branches: Callable[[], dict[str, str]], root: Path = ROOT,
          ends: Callable[[], frozenset[str]] = frozenset) -> dict | None:
    """The commits between `job`'s last success on main and its first failure there, or None when there is no
    failure on main or no earlier success to measure from."""
    first = next((o for o in sorted(streak, key=lambda o: o["at"]) if o["source"] == "main" and o.get("sha")), None)
    if first is None:
        return None
    runs = main_runs(repo, first["workflow_id"], f"*..{first['at']}")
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
    try:
        pushes = pushes_of(green, [commit["sha"] for commit in commits], ends())
    except GitHubUnreadable:
        pushes = [None] * len(commits)
    for commit, push in zip(commits, pushes, strict=True):
        subject = commit["commit"]["message"].splitlines()[0]
        changed = {f["filename"] for f in api(f"repos/{repo}/commits/{commit['sha']}").get("files", [])}
        suspects.append({"sha": commit["sha"][:10], "full_sha": commit["sha"], "subject": subject[:120],
                         "branch": branches().get(subject), "in_scope": selector_answer(first["file"], job, changed, root),
                         "push": push})
    in_scope = [s for s in suspects if s["in_scope"]]
    found["suspects"] = suspects
    found["culprit"] = in_scope[0]["sha"] if len(in_scope) == 1 else (suspects[0]["sha"] if len(suspects) == 1 else None)
    return found


def blame_all(repo: str, found: dict[tuple[str, str], list[dict]]) -> dict[tuple[str, str], dict]:
    """Blame for the first BLAMED_JOBS red jobs; GitHub unreadable leaves a job unblamed, never the verdict unsaid."""
    blamed: dict[tuple[str, str], dict] = {}
    branches = functools.cache(lambda: branch_subjects(repo))
    ends = functools.cache(lambda: push_ends(repo))
    for (workflow, job), streak in sorted(found.items())[:BLAMED_JOBS]:
        try:
            if (answer := blame(repo, job, streak, branches, ends=ends)) is not None:
                blamed[(workflow, job)] = answer
        except (GitHubUnreadable, KeyError) as error:
            print(f"::warning title=main-blame-unreadable::{annotate(f'{workflow} / {job}: {error}')}")
    return blamed


def certain_commits(suspects: list[dict]) -> list[dict] | None:
    """What one red job is certain broke main, oldest first, or None: with every suspect's push known, the commits of
    the one push that had suspects in the selector's scope (no other push did); without, the one suspect in scope.
    An unknown scope is never certain."""
    in_scope = [s for s in suspects if s["in_scope"] is True]
    if not in_scope or any(s["in_scope"] is None for s in suspects):
        return None
    if all(s.get("push") for s in suspects):
        pushes = {s["push"] for s in in_scope}
        return [s for s in suspects if s["push"] in pushes] if len(pushes) == 1 else None
    return in_scope if len(in_scope) == 1 else None


def revert_target(blamed: dict[tuple[str, str], dict], stalled: dict[tuple[str, str], list[dict]]) -> list[dict] | None:
    """The commits to revert, oldest first, or None unless they are certain: each
    red job's blame is certain or says nothing (certain_commits); a stalled or unblamed job says nothing; the certain
    jobs must all name the same commits; a revert is never reverted."""
    culprits: dict[tuple[str, ...], list[dict]] = {}
    for key, answer in blamed.items():
        if key not in stalled and (commits := certain_commits(answer.get("suspects") or [])):
            culprits[tuple(s["full_sha"] for s in commits)] = commits
    if len(culprits) != 1:
        return None
    commits = next(iter(culprits.values()))
    return None if any(s["subject"].startswith('Revert "') for s in commits) else commits


def launch_gate_on(repo: str) -> bool:
    """Whether main's live rules hold the launch gate's merge queue (tools/github/main-launch-gate.json active). Then
    every check this watches but the release build ran in the queue before main took the change, and main refuses the
    workflow token's push: it names the culprit and reverts nothing. Unreadable counts as on, so no revert."""
    try:
        rules = api(f"repos/{repo}/rules/branches/main")
    except GitHubUnreadable:
        return True
    return not isinstance(rules, list) or any(rule.get("type") == "merge_queue" for rule in rules)


def reverted_already(repo: str, shas: list[str]) -> bool:
    """Whether main's recent history holds the revert of any of `shas` (once only); unreadable counts as yes, so no
    revert."""
    try:
        commits = api(f"repos/{repo}/commits?sha=main&per_page=50")
    except GitHubUnreadable:
        return True
    return any(f"This reverts commit {sha}" in c["commit"]["message"] for c in commits for sha in shas)


def revert_outputs(target: list[dict] | None, found: dict[tuple[str, str], list[dict]]) -> dict[str, str]:
    """What the `revert` job reads: the full SHAs, oldest first, space separated (empty: no revert), the red
    jobs it runs again on main, by workflow file, and the red runs whose failed jobs it runs once more before it
    reverts anything (empty: one of them has failed twice already)."""
    files: dict[str, list[str]] = {}
    for (_, job), streak in sorted(found.items()):
        for file in {o["file"] for o in streak if o.get("file")}:
            files.setdefault(file, []).append(job)
    newest = [max(streak, key=lambda o: o["at"]) for streak in found.values()] if target else []
    retry = [] if any(o.get("attempt", 1) > 1 for o in newest) else sorted({str(o["run"]) for o in newest if o.get("run")})
    target = target or []
    subject = target[-1]["subject"] + (f" 외 {len(target) - 1}개" if len(target) > 1 else "") if target else ""
    return {"revert": " ".join(s["full_sha"] for s in target), "revert_subject": subject,
            "revert_branch": next((s["branch"] for s in target if s.get("branch")), ""), "red_jobs": json.dumps(files), "retry": " ".join(retry)}


def job_limit_minutes(path: str, root: Path = ROOT) -> int:
    """The longest a job of this workflow file, or of one it calls, may run: its largest `timeout-minutes` (every job
    declares one, tools/conftest/workflow). GitHub ends a job past its own, so one running longer is stuck."""
    text = (root / path).read_text(encoding="utf-8")
    own = [int(minutes) for minutes in re.findall(r"^\s*timeout-minutes:\s*(\d+)\s*$", text, re.MULTILINE)]
    called = set(re.findall(r"^    uses: \./(\.github/workflows/\S+)$", text, re.MULTILINE))
    return max([*own, *(job_limit_minutes(each, root) for each in called)])


def stuck(repo: str, now: datetime, gating: frozenset[str], root: Path = ROOT) -> dict[tuple[str, str], list[dict]]:
    """Per (workflow, job): a job of main's run still in progress past its file's longest timeout.

    2026-12-02 GitHub's Actions outage left a check running for hours, and the deploy that waited on it said nothing.
    A job GitHub should have ended says so here, and the alert job carries it to Slack like a red one."""
    until = now.strftime(STAMP)
    since = (now - timedelta(hours=MAIN_HOURS)).strftime(STAMP)
    found: dict[tuple[str, str], list[dict]] = {}
    for event in sorted(MAIN_EVENTS):
        runs = api(f"repos/{repo}/actions/runs?event={event}&branch=main&status=in_progress&per_page=100&created={since}..{until}")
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
        observed = observe(repo, now, bool(args.as_of), gating, scheduled_workflows())
        stalled = {} if args.as_of else stuck(repo, now, gating)
    except GitHubUnreadable as error:
        # A 502 or a spent rate limit is not a verdict on main. The run fails with no main-red-count,
        # so ci_alert.py keeps the verdict before it; the next run asks again.
        print(f"::warning title=main-health-unreadable::{annotate(str(error))}")
        return 0 if args.dry_run or args.as_of else 1
    found = {key: streak for key, observations in observed.items() if (streak := red(observations))}
    # What a change can have broken: a daily report's failure names no commit, reverts none and is not run again here.
    broken = {key: streak for key, streak in found.items() if all(o.get("file") in gating for o in streak)}
    found |= stalled
    for (workflow, job), streak in sorted(found.items()):
        print(f"main-health: RED {workflow} / {job}: {', '.join(o['source'] for o in streak)}")
    print(f"main-health: {len(found)} red job(s) as of {now.strftime(STAMP)}")
    if args.as_of or not found:
        return 0
    blamed = blame_all(repo, broken)
    for (workflow, job), answer in sorted(blamed.items()):
        print(f"main-health: BLAME {workflow} / {job}: {json.dumps(answer, ensure_ascii=False)}")
    target = revert_target(blamed, stalled)
    if target and launch_gate_on(repo):
        print("main-health: the launch gate is on: no revert, the alert names the culprit")
        target = None
    if target and reverted_already(repo, [s["full_sha"] for s in target]):
        # Reverted by an earlier run, whose workflows have not turned main green yet: no second revert job.
        target = None
    outputs = revert_outputs(target, broken)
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
