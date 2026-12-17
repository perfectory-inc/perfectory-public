#!/usr/bin/env python3
"""main is red when a job last failed on main itself, or for two pull requests in a row in the queue."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import pathlib
import tempfile
import unittest
import unittest.mock

spec = importlib.util.spec_from_file_location("main_health", pathlib.Path(__file__).with_name("main_health.py"))
mh = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mh)


def seen(at: int, outcome: str, source: str) -> dict:
    return {"at": f"2026-11-11T{at:02d}:00:00Z", "outcome": outcome, "source": source, "url": f"https://example.invalid/{at}"}


class RedTest(unittest.TestCase):
    def test_one_queue_failure_is_that_pull_requests_own(self) -> None:
        self.assertEqual(mh.red([seen(4, "fail", "pr-1")]), [])

    def test_the_same_pull_request_failing_twice_is_still_its_own(self) -> None:
        self.assertEqual(mh.red([seen(4, "fail", "pr-1"), seen(5, "fail", "pr-1")]), [])

    def test_two_pull_requests_failing_the_same_job_in_a_row_is_main(self) -> None:
        # 2026-11-11 04:51Z and 05:11Z: #1281 and #1255 both failed foundation-jobs after #1268.
        self.assertEqual(len(mh.red([seen(4, "fail", "pr-1281"), seen(5, "fail", "pr-1255")])), 2)

    def test_a_success_between_two_failures_clears_the_first(self) -> None:
        self.assertEqual(mh.red([seen(4, "fail", "pr-1"), seen(5, "pass", "pr-2"), seen(6, "fail", "pr-3")]), [])

    def test_a_later_success_clears_it(self) -> None:
        self.assertEqual(mh.red([seen(4, "fail", "pr-1"), seen(5, "fail", "pr-2"), seen(7, "pass", "pr-9")]), [])
        self.assertEqual(mh.red([seen(4, "fail", "main"), seen(7, "pass", "pr-9")]), [])

    def test_one_failure_on_main_itself_is_red(self) -> None:
        self.assertEqual(len(mh.red([seen(17, "fail", "main")])), 1)
        self.assertEqual(len(mh.red([seen(3, "pass", "pr-1"), seen(17, "fail", "main")])), 1)


class SourceTest(unittest.TestCase):
    def test_a_queue_run_speaks_for_its_pull_request(self) -> None:
        run = {"event": "merge_group", "head_branch": "gh-readonly-queue/main/pr-1281-b55864aa0000"}
        self.assertEqual(mh.source(run), "pr-1281")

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
            {"name": "Spark", "conclusion": "failure", "steps": []},  # the runner died (root ADR-0421)
            {"name": "required/foundation", "conclusion": "failure", "steps": [{"conclusion": "failure"}]},
            {"name": "Docs", "conclusion": "success", "steps": [{"conclusion": "success"}]},
        ]
        self.assertEqual(mh.failed_jobs(jobs), ["Rust quality"])


class RenderTest(unittest.TestCase):
    def test_the_summary_names_each_job_and_its_runs(self) -> None:
        body = mh.render({("Foundation Platform CI", "Rust quality"): [seen(4, "fail", "pr-1"), seen(5, "fail", "pr-2")]})
        self.assertIn("| Foundation Platform CI | Rust quality | [pr-1](https://example.invalid/4), [pr-2](https://example.invalid/5) |", body)
        self.assertIn("ADR-0661", body)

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

    def stuck(self, jobs: list[dict], event: str = "merge_group", path: str = ".github/workflows/secret-scan.yml"):
        root = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory()))
        (root / ".github/workflows").mkdir(parents=True)
        (root / ".github/workflows/secret-scan.yml").write_text(
            "jobs:\n  a:\n    timeout-minutes: 5\n  b:\n    timeout-minutes: 10\n", encoding="utf-8")
        branch = "gh-readonly-queue/main/pr-7-abc" if event == "merge_group" else "main"
        run = {"id": 1, "name": "secret-scan", "event": event, "head_branch": branch, "path": path, "html_url": "https://x/1"}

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
        self.assertEqual(found[("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)")][0]["source"], "pr-7")
        self.assertEqual(list(self.stuck([self.job(11)], event="push")), [("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)")])

    def test_a_job_within_it_or_queued_or_outside_the_gating_files_is_not(self) -> None:
        self.assertEqual(self.stuck([self.job(9)]), {})
        self.assertEqual(self.stuck([{"name": "gitleaks", "status": "queued", "started_at": None}]), {})
        self.assertEqual(self.stuck([self.job(11)], path=".github/workflows/report.yml"), {})


class BlameTest(unittest.TestCase):
    """The commits between a job's last success on main and its first failure there, each with its worker branch."""

    def blame(self, commits: list[tuple[str, str, list[str]]], in_scope: dict[str, bool]) -> dict | None:
        def api(path: str):
            if "/runs?branch=main&status=success" in path:
                return {"workflow_runs": [{"id": 5, "event": "push", "head_branch": "main", "head_sha": "g" * 40}]}
            if path.endswith("/runs/5/jobs?per_page=100"):
                return {"jobs": [{"name": "Python suites", "conclusion": "success"}]}
            if "/compare/" in path:
                self.assertIn(f"/compare/{'g' * 40}...{'r' * 40}", path)
                return {"commits": [{"sha": sha * 40, "commit": {"message": f"{subject}\n\nbody"}} for sha, subject, _ in commits]}
            sha = path.rsplit("/", 1)[1][0]
            return {"files": [{"filename": f} for f in next(c[2] for c in commits if c[0] == sha)]}

        streak = [dict(seen(3, "fail", "main"), sha="r" * 40, workflow_id=9, file="foundation-ci.yml")]
        saved = (mh.api, mh.selector_answer)
        mh.api = api
        mh.selector_answer = lambda _file, changed, root=None: next(in_scope[f] for f in changed)
        try:
            return mh.blame("o/r", "Python suites", streak, lambda: {"feat: b": "w/t4-ssot5"})
        finally:
            mh.api, mh.selector_answer = saved

    def test_the_one_suspect_in_scope_is_the_culprit_with_its_branch(self) -> None:
        got = self.blame([("a", "docs: a", ["docs/x.md"]), ("b", "feat: b", ["p/y.py"])], {"docs/x.md": False, "p/y.py": True})
        self.assertEqual(got["culprit"], "b" * 10)
        self.assertEqual(got["suspects"][1]["full_sha"], "b" * 40)
        self.assertEqual(got["commits"], 2)
        self.assertEqual([s["branch"] for s in got["suspects"]], [None, "w/t4-ssot5"])

    def test_no_suspect_in_scope_names_no_culprit(self) -> None:
        got = self.blame([("a", "docs: a", ["docs/x.md"]), ("b", "docs: b", ["docs/y.md"])], {"docs/x.md": False, "docs/y.md": False})
        self.assertIsNone(got["culprit"])

    def test_a_failure_only_in_the_queue_or_without_a_commit_is_not_blamed(self) -> None:
        self.assertIsNone(mh.blame("o/r", "j", [seen(3, "fail", "pr-1")], dict))
        self.assertIsNone(mh.blame("o/r", "j", [seen(3, "stuck", "main")], dict))


def suspect(sha: str, in_scope: bool | None, subject: str = "feat: b", branch: str | None = "w/t4-ssot5") -> dict:
    return {"sha": sha * 10, "full_sha": sha * 40, "subject": subject, "branch": branch, "in_scope": in_scope}


class RevertTargetTest(unittest.TestCase):
    """Owner 2026-12-18 (ADR-0661 덧붙임): main reverts a culprit only when it is certain; anything else is told only."""

    A = ("Foundation Platform CI", "Python suites")
    B = ("Identity CI", "Rust quality")

    def target(self, blamed: dict, stalled: dict | None = None) -> dict | None:
        return mh.revert_target({k: {"suspects": v} for k, v in blamed.items()}, stalled or {})

    def test_the_one_suspect_in_scope_with_the_rest_out_of_it_is_reverted(self) -> None:
        got = self.target({self.A: [suspect("a", False), suspect("b", True)]})
        self.assertEqual(got["full_sha"], "b" * 40)

    def test_several_or_no_suspects_in_scope_or_an_unknown_scope_are_not_certain(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("a", True), suspect("b", True)]}))
        self.assertIsNone(self.target({self.A: [suspect("a", False)]}))
        self.assertIsNone(self.target({self.A: [suspect("a", None)]}))  # one suspect, scope unknown
        self.assertIsNone(self.target({self.A: [suspect("a", None), suspect("b", True)]}))
        self.assertIsNone(mh.revert_target({self.A: {"range": "x...y", "commits": 25, "culprit": None}}, {}))

    def test_a_revert_is_never_reverted(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("b", True, subject='Revert "feat: b"')]}))

    def test_jobs_naming_different_culprits_revert_none_and_agreeing_ones_revert_it(self) -> None:
        self.assertIsNone(self.target({self.A: [suspect("a", True)], self.B: [suspect("b", True)]}))
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("a", True)]})["full_sha"], "a" * 40)
        # An uncertain job does not veto a certain one.
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("a", True), suspect("b", True)]})["full_sha"], "a" * 40)

    def test_a_stalled_job_says_nothing(self) -> None:
        stalled = {self.B: [seen(1, "stuck", "main")]}
        self.assertIsNone(self.target({self.B: [suspect("b", True)]}, stalled))
        self.assertEqual(self.target({self.A: [suspect("a", True)], self.B: [suspect("b", True)]}, stalled)["full_sha"], "a" * 40)

    def test_the_outputs_carry_the_full_sha_its_branch_and_the_red_workflow_files(self) -> None:
        found = {self.A: [dict(seen(1, "fail", "main"), file="foundation-ci.yml")], self.B: [seen(2, "stuck", "main")]}
        got = mh.revert_outputs(suspect("b", True), found)
        self.assertEqual(got, {"revert": "b" * 40, "revert_subject": "feat: b", "revert_branch": "w/t4-ssot5",
                               "red_workflows": '["foundation-ci.yml"]'})
        self.assertEqual(mh.revert_outputs(None, found)["revert"], "")


class MainTest(unittest.TestCase):
    """The run's conclusion is the verdict: red fails it, green passes, unreadable fails without one."""

    def run_main(self, observed=None, unreadable: bool = False, stalled=None) -> tuple[int, str]:
        def observe(*_args):
            if unreadable:
                raise mh.GitHubUnreadable("gh api repos: HTTP 502")
            return observed or {}

        saved = (mh.observe, mh.gating_workflows, mh.stuck)
        mh.observe, mh.gating_workflows, mh.stuck = observe, lambda: frozenset(), lambda *_args: stalled or {}
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out):
                code = mh.main(["--repository", "o/r"])
            return code, out.getvalue()
        finally:
            mh.observe, mh.gating_workflows, mh.stuck = saved

    def test_a_stuck_job_fails_the_run_like_a_red_one(self) -> None:
        stalled = {("secret-scan", "gitleaks (멈춤: 10분 넘게 진행 중)"): [seen(1, "stuck", "pr-7")]}
        code, out = self.run_main(stalled=stalled)
        self.assertEqual(code, 1)
        self.assertIn("::error title=main-red-count::1", out)
        self.assertIn('"job": "gitleaks (멈춤: 10분 넘게 진행 중)"', out)

    def test_red_fails_the_run_and_names_the_jobs(self) -> None:
        # 2026-11-14..18: issues disabled, the nightly red five nights, every run green.
        observed = {("Foundation Platform CI", "Postgres integration tests"): [seen(1, "fail", "main")]}
        code, out = self.run_main(observed)
        self.assertEqual(code, 1)
        self.assertIn("::error title=main-red-count::1", out)
        self.assertIn('"job": "Postgres integration tests"', out)

    def test_red_writes_the_revert_outputs_for_the_revert_job(self) -> None:
        output = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())) / "output"
        observed = {("Foundation Platform CI", "Python suites"): [dict(seen(1, "fail", "main"), file="foundation-ci.yml")]}
        with unittest.mock.patch.dict(mh.os.environ, {"GITHUB_OUTPUT": str(output)}):
            self.run_main(observed)
        self.assertEqual(output.read_text(encoding="utf-8"),
                         'revert=\nrevert_subject=\nrevert_branch=\nred_workflows=["foundation-ci.yml"]\n')

    def test_a_culprit_already_reverted_on_main_or_unreadable_history_is_not_reverted_again(self) -> None:
        sha = "c" * 40
        history = [{"commit": {"message": f'Revert "x"\n\nThis reverts commit {sha}.'}}]
        with unittest.mock.patch.object(mh, "api", return_value=history):
            self.assertTrue(mh.reverted_already("o/r", sha))
            self.assertFalse(mh.reverted_already("o/r", "d" * 40))
        with unittest.mock.patch.object(mh, "api", side_effect=mh.GitHubUnreadable("403")):
            self.assertTrue(mh.reverted_already("o/r", sha))

    def test_the_compiler_cache_fill_failing_on_main_is_a_warning_not_red(self) -> None:
        """Root ADR-0294 path B (W126e): the fill gates nothing; its failure is seen, and main stays green."""
        fill = dict(seen(1, "fail", "main"), file="ci-compiler-cache-fill.yml")
        code, out = self.run_main({("ci-compiler-cache-fill", "Fill the Rust job's objects"): [fill]})
        self.assertEqual(code, 0)
        self.assertIn("::warning title=main-warn::", out)
        self.assertIn("Fill the Rust job's objects", out)
        self.assertNotIn("main-red", out)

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
