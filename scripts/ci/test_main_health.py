#!/usr/bin/env python3
"""main is red when a job last failed on main itself."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import pathlib
import re
import tempfile
import unittest
import unittest.mock

spec = importlib.util.spec_from_file_location("main_health", pathlib.Path(__file__).with_name("main_health.py"))
mh = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mh)


def seen(at: int, outcome: str, source: str) -> dict:
    return {"at": f"2026-11-11T{at:02d}:00:00Z", "outcome": outcome, "source": source, "url": f"https://example.invalid/{at}"}


class RedTest(unittest.TestCase):
    def test_a_success_between_two_failures_clears_the_first(self) -> None:
        self.assertEqual(len(mh.red([seen(4, "fail", "main"), seen(5, "pass", "main"), seen(6, "fail", "main")])), 1)

    def test_a_later_success_clears_it(self) -> None:
        self.assertEqual(mh.red([seen(4, "fail", "main"), seen(7, "pass", "main")]), [])

    def test_one_failure_on_main_itself_is_red(self) -> None:
        self.assertEqual(len(mh.red([seen(17, "fail", "main")])), 1)
        self.assertEqual(len(mh.red([seen(3, "pass", "main"), seen(17, "fail", "main")])), 1)


class SourceTest(unittest.TestCase):
    def test_the_nightly_a_manual_and_a_push_run_on_main_speak_for_main(self) -> None:
        for event in ("schedule", "workflow_dispatch", "push"):
            self.assertEqual(mh.source({"event": event, "head_branch": "main"}), "main")

    def test_a_pull_request_run_and_a_manual_run_on_a_branch_say_nothing(self) -> None:
        self.assertIsNone(mh.source({"event": "pull_request", "head_branch": "main"}))
        self.assertIsNone(mh.source({"event": "workflow_dispatch", "head_branch": "feature"}))


class FailedJobsTest(unittest.TestCase):
    def test_only_a_job_with_a_failed_step_is_a_verdict(self) -> None:
        jobs = [
            {"name": "Rust quality", "conclusion": "failure", "steps": [{"conclusion": "success"}, {"conclusion": "failure"}]},
            {"name": "Spark", "conclusion": "failure", "steps": []},  # the runner died
            {"name": "required/docs", "conclusion": "failure", "steps": [{"conclusion": "failure"}]},  # a real job
            {"name": "Docs", "conclusion": "success", "steps": [{"conclusion": "success"}]},
        ]
        self.assertEqual(mh.failed_jobs(jobs), ["Rust quality", "required/docs"])

    def test_a_release_s_apply_that_failed_blames_no_push(self) -> None:
        # It tells the alarm itself, and what it changed is not undone by a revert of a commit that is not at fault.
        step = [{"conclusion": "failure"}]
        jobs = [{"name": name, "conclusion": "failure", "steps": step}
                for name in ("Apply platform / Apply", "Deploy the Workers", "Build console", "Go through the images (lanes)")]
        self.assertEqual(mh.failed_jobs(jobs, "release.yml"), ["Build console", "Go through the images (lanes)"])
        text = (mh.ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        named = re.findall(r"^  ([a-z-]+):\n(?:    .*\n|\n)*?    name: (.+)$", text, re.MULTILINE)
        judges = {job for job, name in named if mh.RELEASE_JUDGES.match(name)}
        self.assertEqual(judges, {"plan", "images", "flow"})
        for job in {job for job, _ in named} - judges - {"ci-check"}:  # ci-rollback tells its failure
            body = text.split(f"\n  {job}:\n", 1)[1].split("\n\n", 1)[0]
            self.assertTrue("aws-stack.py notify" in body or "uses: ./.github/workflows/aws-apply.yml" in body, job)

    def test_a_job_of_a_called_workflow_may_run_as_long_as_that_file_says(self) -> None:
        self.assertEqual(mh.job_limit_minutes(".github/workflows/release.yml"), 240)


class RenderTest(unittest.TestCase):
    def test_the_summary_names_each_job_and_its_runs(self) -> None:
        body = mh.render({("ci", "Rust quality"): [seen(4, "fail", "main"), seen(5, "fail", "main")]})
        self.assertIn("| ci | Rust quality | [main](https://example.invalid/4), [main](https://example.invalid/5) |", body)
        self.assertIn("main 에 push 해요.", body)

    def test_the_verdict_is_a_count_and_one_json_annotation_per_job(self) -> None:
        found = {("CI", f"job {n:02d}%"): [seen(1, "fail", "main")] for n in range(12)}
        lines = mh.verdict_lines(found)
        self.assertEqual(lines[0], "::error title=main-red-count::12")
        self.assertEqual(len(lines), 1 + mh.RED_ANNOTATIONS)  # GitHub keeps 10 error annotations a step
        self.assertEqual(lines[1], '::error title=main-red::{"workflow": "CI", "job": "job 00%25"}')


class StuckTest(unittest.TestCase):
    """2026-12-02: GitHub's Actions outage left a check of main running for hours, and the host's deploy, which waits on
    a running check, waited silently. A job running past its workflow file's longest timeout-minutes is reported."""

    NOW = mh.datetime(2026, 12, 2, 20, 0, tzinfo=mh.timezone.utc)

    def stuck(self, jobs: list[dict], event: str = "push", path: str = ".github/workflows/secret-scan.yml"):
        root = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        (root / ".github/workflows").mkdir(parents=True)
        (root / ".github/workflows/secret-scan.yml").write_text(
            "jobs:\n  a:\n    timeout-minutes: 5\n  b:\n    timeout-minutes: 10\n", encoding="utf-8")
        run = {"id": 1, "name": "secret-scan", "event": event, "head_branch": "main", "path": path, "html_url": "https://x/1"}

        def api(path_: str) -> dict:
            if "/jobs?" in path_:
                return {"jobs": jobs}
            return {"workflow_runs": [run] if f"event={event}" in path_ else []}

        saved, mh.api = mh.api, api
        try:
            return mh.stuck("o/r", self.NOW, frozenset({"secret-scan.yml"}), root)
        finally:
            mh.api = saved

    def job(self, minutes_ago: int, status: str = "in_progress") -> dict:
        started = (self.NOW - mh.timedelta(minutes=minutes_ago)).strftime(mh.STAMP)
        return {"name": "gitleaks", "status": status, "started_at": started, "html_url": "https://x/1/job"}

    def test_a_job_past_its_file_s_longest_timeout_is_stuck(self) -> None:
        found = self.stuck([self.job(11)])
        self.assertEqual(list(found), [("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)")])
        self.assertEqual(found[("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)")][0]["source"], "main")
        self.assertEqual(list(self.stuck([self.job(11)], event="schedule")), [("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)")])

    def test_a_job_within_it_or_queued_or_outside_the_gating_files_is_not(self) -> None:
        self.assertEqual(self.stuck([self.job(9)]), {})
        self.assertEqual(self.stuck([{"name": "gitleaks", "status": "queued", "started_at": None}]), {})
        self.assertEqual(self.stuck([self.job(11)], path=".github/workflows/report.yml"), {})


class ObserveTest(unittest.TestCase):
    """2026-12-21: the Compose smoke failed on main at 01:26 and passed from 02:40 on, each time in a run whose other job
    failed or behind a day of branch runs; main-health, which looked only in the 50 newest wholly green runs of every
    branch, kept main red on it for 10 hours."""

    NOW = mh.datetime(2026, 12, 21, 12, 0, tzinfo=mh.timezone.utc)

    def test_a_job_s_later_success_in_a_failed_run_on_main_clears_it(self) -> None:
        def run(id_: int, hour: int, branch: str = "main") -> dict:
            return {"id": id_, "name": "ci", "event": "push", "head_branch": branch, "workflow_id": 9,
                    "path": ".github/workflows/ci.yml", "html_url": f"https://x/{id_}", "head_sha": f"{id_}" * 40,
                    "created_at": f"2026-12-21T{hour:02d}:00:00Z", "run_attempt": 1,
                    # The older run was tried again and ended last: it still speaks for its older commit.
                    "updated_at": f"2026-12-21T{11 - hour:02d}:00:00Z"}
        jobs = {1: [{"name": "smoke", "conclusion": "failure", "steps": [{"conclusion": "failure"}]}],
                2: [{"name": "smoke", "conclusion": "success"}, {"name": "rust", "conclusion": "failure", "steps": [{"conclusion": "failure"}]}]}
        asked = []

        def api(path: str) -> dict:
            asked.append(path)
            if "/jobs?" in path:
                return {"jobs": jobs[int(path.split("/runs/")[1].split("/")[0])]}
            if "status=failure" in path:
                return {"workflow_runs": [run(2, 5), run(1, 1)] if "event=push" in path else []}
            self.assertIn("/workflows/9/runs?branch=main&status=completed", path)
            return {"workflow_runs": [run(2, 5)]}

        saved, mh.api = mh.api, api
        try:
            found = mh.observe("o/r", self.NOW, False, frozenset({"ci.yml"}))
        finally:
            mh.api = saved
        self.assertEqual(mh.red(found[("ci", "smoke")]), [])
        self.assertEqual(len(mh.red(found[("ci", "rust")])), 1)


    def test_a_scheduled_report_is_red_until_it_passes_however_long_ago_it_failed(self) -> None:
        def run(file: str, day: int) -> dict:
            return {"id": day, "name": file, "event": "schedule", "head_branch": "main", "workflow_id": 9,
                    "path": f".github/workflows/{file}", "html_url": f"https://x/{day}", "head_sha": "a" * 40,
                    "created_at": f"2026-12-{day:02d}T00:00:00Z", "updated_at": f"2026-12-{day:02d}T00:00:00Z",
                    "run_attempt": 1}

        def api(path: str) -> dict:
            if "/jobs?" in path:
                return {"jobs": [{"name": "job", "conclusion": "failure", "steps": [{"conclusion": "failure"}]}]}
            if "status=failure" in path:
                return {"workflow_runs": [run("weekly.yml", 16), run("ci.yml", 17)] if "event=schedule" in path else []}
            return {"workflow_runs": []}

        with unittest.mock.patch.object(mh, "api", api):
            found = mh.observe("o/r", self.NOW, False, frozenset({"ci.yml"}), frozenset({"weekly.yml", "ci.yml"}))
        self.assertEqual(list(found), [("weekly.yml", "job")])

    def test_every_schedule_is_watched_here_or_tells_its_own_failure(self) -> None:
        watched = mh.scheduled_workflows()
        self.assertIn("codeql.yml", watched)
        self.assertNotIn("security-alerts.yml", watched)


class BlameTest(unittest.TestCase):
    """The commits between a job's last success on main and its first failure there, each with its worker branch."""

    def blame(self, commits: list[tuple[str, str, list[str]]], in_scope: dict[str, bool],
              ends: frozenset[str] = frozenset()) -> dict | None:
        def api(path: str):
            if "/runs?branch=main&status=completed" in path:
                return {"workflow_runs": [{"id": 5, "event": "push", "head_branch": "main", "head_sha": "g" * 40}]}
            if path.endswith("/runs/5/jobs?per_page=100"):
                return {"jobs": [{"name": "Python suites", "conclusion": "success"}]}
            if "/compare/" in path:
                self.assertIn(f"/compare/{'g' * 40}...{'r' * 40}", path)
                return {"commits": [{"sha": sha * 40, "commit": {"message": f"{subject}\n\nbody"}} for sha, subject, _ in commits]}
            sha = path.rsplit("/", 1)[1][0]
            return {"files": [{"filename": f} for f in next(c[2] for c in commits if c[0] == sha)]}

        streak = [dict(seen(3, "fail", "main"), sha="r" * 40, workflow_id=9, file="ci.yml")]
        saved = (mh.api, mh.selector_answer)
        mh.api = api
        mh.selector_answer = lambda _file, _job, changed, root=None: next(in_scope[f] for f in changed)
        try:
            return mh.blame("o/r", "Python suites", streak, lambda: {"feat: b": "w/t4-ssot5"}, ends=lambda: ends)
        finally:
            mh.api, mh.selector_answer = saved

    def test_the_one_suspect_in_scope_is_the_culprit_with_its_branch(self) -> None:
        got = self.blame([("a", "docs: a", ["docs/x.md"]), ("b", "feat: b", ["p/y.py"])], {"docs/x.md": False, "p/y.py": True})
        self.assertEqual(got["culprit"], "b" * 10)
        self.assertEqual(got["suspects"][1]["full_sha"], "b" * 40)
        self.assertEqual(got["commits"], 2)
        self.assertEqual([s["branch"] for s in got["suspects"]], [None, "w/t4-ssot5"])

    def test_each_suspect_carries_the_push_that_brought_it(self) -> None:
        got = self.blame([("a", "docs: a", ["docs/x.md"]), ("b", "feat: b", ["p/y.py"]), ("c", "feat: c", ["p/z.py"])],
                         {"docs/x.md": False, "p/y.py": True, "p/z.py": True}, frozenset({"g" * 40, "a" * 40, "c" * 40}))
        self.assertEqual([s["push"] for s in got["suspects"]], ["a" * 40, "c" * 40, "c" * 40])

    def test_no_suspect_in_scope_names_no_culprit(self) -> None:
        got = self.blame([("a", "docs: a", ["docs/x.md"]), ("b", "docs: b", ["docs/y.md"])], {"docs/x.md": False, "docs/y.md": False})
        self.assertIsNone(got["culprit"])

    def test_a_failure_without_a_commit_is_not_blamed(self) -> None:
        self.assertIsNone(mh.blame("o/r", "j", [seen(3, "stuck", "main")], dict))


class SelectorAnswerTest(unittest.TestCase):
    """A red job is blamed on what that job reads, not on what its workflow reads."""

    def test_a_job_answers_for_itself(self) -> None:
        changed = {"consoles/dawneer/web/src/proxy.ts"}
        self.assertIs(mh.selector_answer("ci.yml", "dawneer", changed), True)
        self.assertIs(mh.selector_answer("ci.yml", "identity", changed), False)
        self.assertIs(mh.selector_answer("ci.yml", "repo", changed), True)  # every change runs it
        self.assertIsNone(mh.selector_answer("release.yml", "Build console", changed))

    def test_a_job_that_only_reads_the_others_says_nothing(self) -> None:
        for job in ("plan", "required", "gone"):
            self.assertIsNone(mh.selector_answer("ci.yml", job, {"docs/x.md"}))


class PushesOfTest(unittest.TestCase):
    """A commit's push is the next push end at or after it; pushes not known end to end are none."""

    def test_each_commit_takes_the_push_ending_at_or_after_it(self) -> None:
        self.assertEqual(mh.pushes_of("g", ["a", "b", "c"], frozenset({"g", "a", "c"})), ["a", "c", "c"])

    def test_a_range_not_starting_and_ending_at_a_push_end_knows_no_push(self) -> None:
        self.assertEqual(mh.pushes_of("g", ["a", "b"], frozenset({"a", "b"})), [None, None])  # green older than the list
        self.assertEqual(mh.pushes_of("g", ["a", "b"], frozenset({"g", "a"})), [None, None])
        self.assertEqual(mh.pushes_of("g", [], frozenset({"g"})), [])


def suspect(sha: str, in_scope: bool | None, subject: str = "feat: b", branch: str | None = "w/t4-ssot5",
            push: str | None = None) -> dict:
    return {"sha": sha * 10, "full_sha": sha * 40, "subject": subject, "branch": branch, "in_scope": in_scope,
            "push": push}


class RevertTargetTest(unittest.TestCase):
    """Owner 2026-12-18: main reverts a culprit only when it is certain; anything else is told only."""

    A = ("ci", "Python suites")
    B = ("Identity CI", "Rust quality")

    def target(self, blamed: dict, stalled: dict | None = None) -> dict | None:
        return mh.revert_target({k: {"suspects": v} for k, v in blamed.items()}, stalled or {})

    def test_the_one_suspect_in_scope_with_the_rest_out_of_it_is_reverted(self) -> None:
        got = self.target({self.A: [suspect("a", False), suspect("b", True)]})
        self.assertEqual([s["full_sha"] for s in got], ["b" * 40])

    def test_the_one_push_with_suspects_in_scope_is_reverted_whole(self) -> None:
        """2026-12-18: one landing of five commits broke main, all five in scope; main's push run judged that push."""
        got = self.target({self.A: [suspect("a", False, push="a"), suspect("b", True, push="c"), suspect("c", False, push="c")]})
        self.assertEqual([s["full_sha"] for s in got], ["b" * 40, "c" * 40])
        self.assertIsNone(self.target({self.A: [suspect("a", True, push="a"), suspect("b", True, push="b")]}))
        self.assertIsNone(self.target({self.A: [suspect("a", None, push="b"), suspect("b", True, push="b")]}))

    def test_several_or_no_suspects_in_scope_or_an_unknown_scope_are_not_certain(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("a", True), suspect("b", True)]}))
        self.assertIsNone(self.target({self.A: [suspect("a", False)]}))
        self.assertIsNone(self.target({self.A: [suspect("a", None)]}))  # one suspect, scope unknown
        self.assertIsNone(self.target({self.A: [suspect("a", None), suspect("b", True)]}))
        self.assertIsNone(mh.revert_target({self.A: {"range": "x...y", "commits": 25, "culprit": None}}, {}))

    def test_a_revert_is_never_reverted(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("b", True, subject='Revert "feat: b"')]}))
        self.assertIsNone(self.target({self.A: [suspect("a", False, subject='Revert "x"', push="b"), suspect("b", True, push="b")]}))

    def test_jobs_naming_different_culprits_revert_none_and_agreeing_ones_revert_it(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("a", True)], self.B: [suspect("b", True)]}))
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("a", True)]})[0]["full_sha"], "a" * 40)
        # An uncertain job does not veto a certain one.
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("a", True), suspect("b", True)]})[0]["full_sha"], "a" * 40)

    def test_a_stalled_job_says_nothing(self) -> None:
        stalled = {self.B: [seen(1, "stuck", "main")]}
        self.assertIsNone(self.target({self.B: [suspect("b", True)]}, stalled))
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("b", True)]}, stalled)[0]["full_sha"], "a" * 40)

    def test_the_outputs_carry_the_full_sha_its_branch_and_the_red_jobs(self) -> None:
        found = {self.A: [dict(seen(1, "fail", "main"), file="ci.yml")], self.B: [seen(2, "stuck", "main")]}
        got = mh.revert_outputs([suspect("b", True)], found)
        self.assertEqual(got, {"revert": "b" * 40, "revert_subject": "feat: b", "revert_branch": "w/t4-ssot5",
                               "red_jobs": '{"ci.yml": ["Python suites"]}', "retry": ""})
        got = mh.revert_outputs([suspect("a", False, branch=None), suspect("b", True, subject="feat: c")], found)
        self.assertEqual((got["revert"], got["revert_subject"], got["revert_branch"]),
                         (f"{'a' * 40} {'b' * 40}", "feat: c 외 1개", "w/t4-ssot5"))
        self.assertEqual(mh.revert_outputs(None, found)["revert"], "")

    def test_the_red_runs_are_tried_once_more_unless_one_failed_twice(self) -> None:
        def retry(attempt: int, target: list[dict] | None) -> str:
            older = dict(seen(1, "fail", "main"), file="ci.yml", run=5, attempt=2)
            return mh.revert_outputs(target, {
                self.A: [older, dict(seen(2, "fail", "main"), file="ci.yml", run=7, attempt=attempt)],
                self.B: [dict(seen(2, "fail", "main"), file="ci.yml", run=6, attempt=1)]})["retry"]
        self.assertEqual(retry(1, [suspect("b", True)]), "6 7")
        self.assertEqual(retry(2, [suspect("b", True)]), "")
        self.assertEqual(retry(1, None), "")


class TriggerTest(unittest.TestCase):
    """main-health.yml runs after a failed push run of every gating workflow that runs on main's push:
    the list is tools/ci/change-scope.json's, by each file's `name:`."""

    def test_the_workflow_run_list_is_every_gating_workflow_with_a_push_run(self) -> None:
        import re  # noqa: PLC0415

        workflows = mh.ROOT / ".github/workflows"
        expected = set()
        for file in sorted(mh.gating_workflows()):
            text = (workflows / file).read_text(encoding="utf-8")
            on = re.search(r"^on:\n(.*?)^\S", text, re.S | re.M).group(1)
            if re.search(r"^  push:", on, re.M):
                expected.add(re.search(r"^name:\s*(.+?)\s*$", text, re.M).group(1))
        text = (workflows / "main-health.yml").read_text(encoding="utf-8")
        listed = re.search(r"^    workflows: \[(.*?)\]", text, re.S | re.M).group(1)
        self.assertEqual({name.strip() for name in listed.split(",")}, expected)


class MainTest(unittest.TestCase):
    """The run's conclusion is the verdict: red fails it, green passes, unreadable fails without one."""

    def run_main(self, observed=None, unreadable: bool = False, stalled=None) -> tuple[int, str]:
        def observe(*_args):
            if unreadable:
                raise mh.GitHubUnreadable("gh api repos: HTTP 502")
            return observed or {}

        saved = (mh.observe, mh.gating_workflows, mh.stuck)
        mh.observe, mh.gating_workflows, mh.stuck = observe, lambda: frozenset({"ci.yml"}), lambda *_args: stalled or {}
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out):
                code = mh.main(["--repository", "o/r"])
            return code, out.getvalue()
        finally:
            mh.observe, mh.gating_workflows, mh.stuck = saved

    def test_a_stuck_job_fails_the_run_like_a_red_one(self) -> None:
        stalled = {("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)"): [seen(1, "stuck", "main")]}
        code, out = self.run_main(stalled=stalled)
        self.assertEqual(code, 1)
        self.assertIn("::error title=main-red-count::1", out)
        self.assertIn('"job": "gitleaks (멈춤: 10분 넘게 진행 중)"', out)

    def test_red_fails_the_run_and_names_the_jobs(self) -> None:
        # 2026-11-14..18: issues disabled, the nightly red five nights, every run green.
        observed = {("ci", "Postgres integration tests"): [seen(1, "fail", "main")]}
        code, out = self.run_main(observed)
        self.assertEqual(code, 1)
        self.assertIn("::error title=main-red-count::1", out)
        self.assertIn('"job": "Postgres integration tests"', out)

    def test_a_scheduled_report_is_told_but_never_blamed_or_run_again(self) -> None:
        output = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())) / "output"
        observed = {("aws-apply", "Plan"): [dict(seen(1, "fail", "main"), file="aws-apply.yml", sha="r" * 40, workflow_id=9)]}
        asked = unittest.mock.Mock(side_effect=AssertionError("blamed"))
        with unittest.mock.patch.dict(mh.os.environ, {"GITHUB_OUTPUT": str(output)}), unittest.mock.patch.object(mh, "blame", asked):
            code, out = self.run_main(observed)
        self.assertEqual(code, 1)
        self.assertIn('"workflow": "aws-apply"', out)
        self.assertIn("red_jobs={}\n", output.read_text(encoding="utf-8"))

    def test_red_writes_the_revert_outputs_for_the_revert_job(self) -> None:
        output = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())) / "output"
        observed = {("ci", "Python suites"): [dict(seen(1, "fail", "main"), file="ci.yml")]}
        with unittest.mock.patch.dict(mh.os.environ, {"GITHUB_OUTPUT": str(output)}):
            self.run_main(observed)
        self.assertEqual(output.read_text(encoding="utf-8"),
                         'revert=\nrevert_subject=\nrevert_branch=\nred_jobs={"ci.yml": ["Python suites"]}\nretry=\n')

    def test_a_culprit_already_reverted_on_main_or_unreadable_history_is_not_reverted_again(self) -> None:
        sha = "c" * 40
        history = [{"commit": {"message": f'Revert "x"\n\nThis reverts commit {sha}.'}}]
        with unittest.mock.patch.object(mh, "api", return_value=history):
            self.assertTrue(mh.reverted_already("o/r", ["d" * 40, sha]))
            self.assertFalse(mh.reverted_already("o/r", ["d" * 40]))
        with unittest.mock.patch.object(mh, "api", side_effect=mh.GitHubUnreadable("403")):
            self.assertTrue(mh.reverted_already("o/r", [sha]))

    def test_with_the_launch_gate_on_or_unreadable_rules_nothing_is_reverted(self) -> None:
        with unittest.mock.patch.object(mh, "api", return_value=[{"type": "pull_request"}, {"type": "merge_queue"}]):
            self.assertTrue(mh.launch_gate_on("o/r"))
        with unittest.mock.patch.object(mh, "api", return_value=[{"type": "deletion"}]):
            self.assertFalse(mh.launch_gate_on("o/r"))
        with unittest.mock.patch.object(mh, "api", side_effect=mh.GitHubUnreadable("502")):
            self.assertTrue(mh.launch_gate_on("o/r"))

    def test_green_passes(self) -> None:
        code, out = self.run_main({})
        self.assertEqual(code, 0)
        self.assertNotIn("main-red", out)

    def test_github_unreadable_is_no_verdict(self) -> None:
        code, out = self.run_main(unreadable=True)
        self.assertEqual(code, 1)
        self.assertIn("::warning title=main-health-unreadable::", out)
        self.assertNotIn("main-red-count", out)

if __name__ == "__main__":
    unittest.main()
