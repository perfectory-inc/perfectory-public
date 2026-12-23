#!/usr/bin/env python3
"""The change-scope selector and its contract check."""

from __future__ import annotations

import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import change_scope as cs  # noqa: E402

PLAN_JOB = """\
  plan:
    name: Change scope
    runs-on: ubuntu-24.04
    outputs:
      jobs: ${{ steps.select.outputs.jobs }}
    steps:
      - name: Select
        id: select
        run: python3 scripts/ci/change_scope.py select --workflow example-ci.yml
"""
BUILD_JOB = """\
  build:
    needs: [plan]
    if: ${{ contains(fromJSON(needs.plan.outputs.jobs), 'build') }}
    runs-on: ubuntu-24.04
    steps:
      - run: cargo xtask verify example
      - run: bash scripts/ci/example-setup.sh
"""
ON_BLOCK = "name: example\non:\n  pull_request:\n    branches: [main]\n  schedule:\n    - cron: '0 0 * * *'\n"


class Fixture:
    """A synthetic repository: one area, one job, one contract."""

    def __init__(self, test: unittest.TestCase) -> None:
        self.root = Path(tempfile.mkdtemp())
        test.addCleanup(shutil.rmtree, self.root)
        self.contract = {
            "path_sets": {
                "example": ["platforms/example/**", "tools/xtask/**", ".cargo/config.toml", "rust-toolchain.toml"],
            },
            "jobs": {
                "build": {"workflow": "example-ci.yml", "paths": ["@example"]},
                "guard": {"workflow": "guard.yml", "always": "reads everything", "owns": ["docs/**"]},
            },
            "crates": {"run_all": ["rust-toolchain.toml"], "run_all_in_workspace": [".cargo/config.toml"]},
        }
        self.files = {
            "platforms/example/src/lib.rs": "",
            "tools/xtask/src/main.rs": "",
            ".cargo/config.toml": "",
            "rust-toolchain.toml": "",
            "scripts/ci/example-setup.sh": "",
            "docs/guide.md": "",
            "tools/areas.contract.json": json.dumps({"areas": [{"dir": "platforms/example"}]}),
            "platforms/other/src/lib.rs": "",
            ".github/workflows/guard.yml": ON_BLOCK + "jobs:\n" + PLAN_JOB.replace("example-ci.yml", "guard.yml")
            + "  guard:\n    needs: [plan]\n" + f"    if: {cs.job_if('guard')}\n" + "    runs-on: ubuntu-24.04\n",
        }
        self.workflow(ON_BLOCK + "jobs:\n" + PLAN_JOB + BUILD_JOB)

    def workflow(self, text: str, name: str = "example-ci.yml") -> None:
        self.files[f".github/workflows/{name}"] = text

    def write(self) -> Path:
        for path, text in self.files.items():
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            (self.root / path).write_text(text, encoding="utf-8")
        (self.root / "tools/ci").mkdir(parents=True, exist_ok=True)
        (self.root / cs.CONTRACT).write_text(json.dumps(self.contract), encoding="utf-8")
        return self.root

    def errors(self) -> list[str]:
        root = self.write()
        return cs.check(root, tracked=list(self.files) + [cs.CONTRACT])

    def jobs(self, event: str, changed: set[str] | None) -> set[str]:
        root = self.write()
        return set(cs.select_jobs(cs.load_contract(root), "example-ci.yml", event, changed, root=root))

    def decide(self, event: str, changed: set[str] | None) -> bool:
        return "build" in self.jobs(event, changed)


class ReferenceTest(unittest.TestCase):
    def test_a_reference_stands_for_the_path_set(self) -> None:
        contract = {
            "path_sets": {"$comment": "c", "a": ["x/**", "y/**"], "b": ["@a", "w/**"]},
            "jobs": {"j": {"workflow": "a.yml", "paths": ["@b", "z/**", "x/**"]}},
        }
        cs.expand_references(contract)
        self.assertEqual(contract["jobs"]["j"]["paths"], ["x/**", "y/**", "w/**", "z/**"])

    def test_an_unknown_or_circular_reference_is_refused(self) -> None:
        for sets, paths in (({}, ["@nope"]), ({"a": ["@b"], "b": ["@a"]}, ["@a"])):
            with self.subTest(paths=paths), self.assertRaises(ValueError):
                cs.expand_references({"path_sets": sets, "jobs": {"j": {"workflow": "a.yml", "paths": paths}}})


class GlobTest(unittest.TestCase):
    def test_github_glob_forms(self) -> None:
        cases = {
            ("a/**", "a/b/c.rs"): True,
            ("a/**", "ab/c.rs"): False,
            ("**/Cargo.lock", "Cargo.lock"): True,
            ("**/Cargo.lock", "x/y/Cargo.lock"): True,
            ("p/**/*.md", "p/README.md"): True,
            ("p/**/*.md", "p/a/b.md"): True,
            ("p/**/*.md", "p/a/b.rs"): False,
            ("a/*.json", "a/b/c.json"): False,
            ("rust-toolchain.toml", "rust-toolchain.toml"): True,
            ("rust-toolchain.toml", "x/rust-toolchain.toml"): False,
        }
        for (glob, path), expected in cases.items():
            with self.subTest(glob=glob, path=path):
                self.assertEqual(bool(cs.glob_regex(glob).match(path)), expected)


class DecideTest(unittest.TestCase):
    def test_an_area_no_job_takes_or_owns_is_refused(self) -> None:
        fixture = Fixture(self)
        self.assertEqual(fixture.errors(), [])
        fixture.files["tools/areas.contract.json"] = json.dumps({"areas": [{"dir": "platforms/example"}, {"dir": "platforms/other"}]})
        self.assertEqual(fixture.errors(), ["no job takes or owns area platforms/other/**"])

    def test_a_declared_crate_read_must_name_a_file_or_directory(self) -> None:
        fixture = Fixture(self)
        fixture.contract["crates"]["reads"] = {"$comment": "why", "kernel": ["platforms/example/src"]}
        self.assertEqual(fixture.errors(), [])
        fixture.contract["crates"]["reads"] = {"kernel": ["platforms/example/gone"], "api": []}
        self.assertEqual(
            fixture.errors(),
            [
                "crates.reads.api must be a non-empty list of paths",
                "crates.reads.kernel: `platforms/example/gone` names no file or directory of the checkout (stale)",
            ],
        )

    def test_untouched_area_does_not_run(self) -> None:
        # A path the job every change runs owns is answered for; it needs no other job.
        self.assertFalse(Fixture(self).decide("pull_request", {"docs/guide.md"}))

    def test_path_no_area_claims_runs_everything(self) -> None:
        self.assertTrue(Fixture(self).decide("pull_request", {"platforms/other/src/lib.rs"}))
        self.assertTrue(Fixture(self).decide("pull_request", {"docs/guide.md", "lychee.toml"}))

    def test_area_change_runs(self) -> None:
        self.assertTrue(Fixture(self).decide("pull_request", {"platforms/example/src/lib.rs"}))

    def test_implicit_inputs_run(self) -> None:
        fixture = Fixture(self)
        for path in (
            ".github/workflows/example-ci.yml",  # the workflow itself
            "scripts/ci/example-setup.sh",  # a file the workflow names
            cs.CONTRACT,
            cs.SELECTOR,
        ):
            with self.subTest(path=path):
                self.assertTrue(fixture.decide("pull_request", {path}))

    def test_a_named_file_runs_only_the_jobs_that_name_it(self) -> None:
        fixture = Fixture(self)
        fixture.files["scripts/ci/other.sh"] = ""
        fixture.contract["jobs"]["other"] = {"workflow": "example-ci.yml", "paths": ["rust-toolchain.toml"]}
        fixture.workflow(fixture.files[".github/workflows/example-ci.yml"] + "  # scripts/ci/example-setup.sh is build's\n"
                         + BUILD_JOB.replace("build", "other").replace("example-setup.sh", "other.sh"))
        self.assertEqual(fixture.jobs("pull_request", {"scripts/ci/example-setup.sh"}), {"build"})
        self.assertEqual(fixture.jobs("pull_request", {"scripts/ci/other.sh"}), {"other"})
        self.assertEqual(fixture.jobs("pull_request", {".github/workflows/example-ci.yml"}), {"build", "other"})

    def test_a_job_that_reaches_a_workspace_runs_only_when_something_of_it_is_selected(self) -> None:
        fixture = Fixture(self)
        fixture.contract["jobs"]["build"]["reaches"] = {"crates": "platforms/example"}
        root = fixture.write()
        contract = cs.load_contract(root)
        for answer in (True, False):
            found = cs.select_jobs(contract, "example-ci.yml", "pull_request", {"platforms/example/src/lib.rs"},
                                   reaches=lambda _kind, _workspace, answer=answer: answer, root=root)
            self.assertEqual("build" in found, answer)

    def test_named_file_relative_to_the_default_working_directory(self) -> None:
        fixture = Fixture(self)
        fixture.files["platforms/example/scripts/e2e.sh"] = ""
        fixture.contract["jobs"]["build"]["paths"] = ["rust-toolchain.toml"]
        fixture.workflow(
            ON_BLOCK + "jobs:\n  build:\n    defaults:\n      run:\n        working-directory: platforms/example\n"
            "    steps:\n      - run: bash scripts/e2e.sh\n"
        )
        self.assertTrue(fixture.decide("pull_request", {"platforms/example/scripts/e2e.sh"}))

    def test_named_file_written_from_the_checkout_root(self) -> None:
        """2026-11-19, #1510: three workflows run `"$GITHUB_WORKSPACE/scripts/ci/<name>.sh"` and a
        change to that script started none of their jobs; the name after the slash was not read."""
        for spelling in ('"$GITHUB_WORKSPACE/scripts/ci/tool.sh"', '"${GITHUB_WORKSPACE}/scripts/ci/tool.sh"',
                         "${{ github.workspace }}/scripts/ci/tool.sh"):
            with self.subTest(spelling=spelling):
                fixture = Fixture(self)
                fixture.files["scripts/ci/tool.sh"] = ""
                fixture.contract["jobs"]["build"]["paths"] = ["rust-toolchain.toml"]
                fixture.workflow(ON_BLOCK + f"jobs:\n  build:\n    steps:\n      - run: bash {spelling}\n")
                self.assertTrue(fixture.decide("pull_request", {"scripts/ci/tool.sh"}))
        # A path under some other directory is still not this repository's file.
        fixture = Fixture(self)
        fixture.files["scripts/ci/tool.sh"] = ""
        fixture.contract["jobs"]["build"]["paths"] = ["rust-toolchain.toml"]
        fixture.contract["jobs"]["guard"]["owns"].append("scripts/**")
        fixture.workflow(ON_BLOCK + "jobs:\n  build:\n    steps:\n      - run: bash /opt/scripts/ci/tool.sh\n")
        self.assertFalse(fixture.decide("pull_request", {"scripts/ci/tool.sh"}))

    def test_unknown_comparison_and_manual_events_run(self) -> None:
        fixture = Fixture(self)
        self.assertTrue(fixture.decide("pull_request", None))
        self.assertTrue(fixture.decide("workflow_dispatch", set()))
        self.assertTrue(fixture.decide("schedule", set()))


class ChangedPathsTest(unittest.TestCase):
    def test_all_zero_base_is_unknown(self) -> None:
        self.assertIsNone(cs.git_changed_paths(cs.ROOT, "0" * 40, "abc"))
        self.assertIsNone(cs.git_changed_paths(cs.ROOT, "", "abc"))


    def test_both_sides_of_a_rename_are_changed(self) -> None:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)

        def git(*args: str) -> str:
            return subprocess.run(["git", "-C", str(root), "-c", "user.email=ci@example.invalid", "-c", "user.name=ci", *args],
                                  check=True, capture_output=True, text=True).stdout.strip()

        git("init", "-q")
        (root / "old.sh").write_text("same\n", encoding="utf-8")
        git("add", "-A")
        git("commit", "-q", "-m", "old")
        base = git("rev-parse", "HEAD")
        git("mv", "old.sh", "new.sh")
        git("commit", "-q", "-m", "rename")
        self.assertEqual(cs.git_changed_paths(root, base, git("rev-parse", "HEAD")), {"old.sh", "new.sh"})


class PresubmitTest(unittest.TestCase):
    """Owner 2026-12-17, the CI middle option: a push to w/** narrows like a pull request, from where it left main."""

    def repository(self) -> tuple[Path, str, str]:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)

        def git(*args: str) -> str:
            return subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True, text=True).stdout.strip()

        git("init", "-q", "-b", "main")
        git("config", "user.email", "ci@example.invalid")
        git("config", "user.name", "ci")
        (root / "a.txt").write_text("a\n", encoding="utf-8")
        git("add", "-A")
        git("commit", "-q", "-m", "fork")
        fork = git("rev-parse", "HEAD")
        git("checkout", "-q", "-b", "w/worker-topic")
        (root / "b.txt").write_text("b\n", encoding="utf-8")
        git("add", "-A")
        git("commit", "-q", "-m", "work")
        head = git("rev-parse", "HEAD")
        git("checkout", "-q", "main")
        (root / "c.txt").write_text("c\n", encoding="utf-8")
        git("add", "-A")
        git("commit", "-q", "-m", "main moved on")
        git("update-ref", "refs/remotes/origin/main", "main")
        return root, fork, head

    def test_a_worker_branch_push_is_a_pull_request_from_its_merge_base(self) -> None:
        root, fork, head = self.repository()
        event, base = cs.presubmit("push", "0" * 40, head, "refs/heads/w/worker-topic", root)
        self.assertEqual((event, base), ("pull_request", fork))
        self.assertEqual(cs.git_changed_paths(root, base, head), {"b.txt"})

    def test_other_events_and_refs_are_as_given(self) -> None:
        root, _, head = self.repository()
        for event, ref in (("schedule", "refs/heads/main"),
                           ("pull_request", "refs/pull/1/merge"), ("workflow_dispatch", "refs/heads/w/x")):
            with self.subTest(event=event, ref=ref):
                self.assertEqual(cs.presubmit(event, "b", head, ref, root), (event, "b"))

    def test_a_main_push_is_a_pull_request_from_the_commit_it_moved_main_from(self) -> None:
        # Owner 2026-12-17 B: no required checks; main is checked on each push, narrowed to that push.
        root, fork, head = self.repository()
        self.assertEqual(cs.presubmit("push", fork, head, "refs/heads/main", root), ("pull_request", fork))
        self.assertEqual(cs.presubmit("push", "0" * 40, head, "refs/heads/main", root), ("push", ""))
        self.assertEqual(cs.presubmit("push", "", head, "refs/heads/main", root), ("push", ""))

    def test_a_merge_queue_run_is_the_main_push_it_becomes(self) -> None:
        # The launch gate (tools/github/main-launch-gate.json): narrowed against the main it builds on, no base runs all.
        root, fork, head = self.repository()
        ref = "refs/heads/gh-readonly-queue/main/pr-1-" + fork
        self.assertEqual(cs.presubmit("merge_group", fork, head, ref, root), ("pull_request", fork))
        self.assertEqual(cs.presubmit("merge_group", "", head, ref, root), ("push", ""))

    def test_no_merge_base_runs_everything(self) -> None:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, ignore_errors=True)
        self.assertEqual(cs.presubmit("push", "b", "abc", "refs/heads/w/x", root), ("push", ""))

    def test_a_new_branch_s_push_off_the_worker_prefix_has_no_base(self) -> None:
        # Its `before` is all zeros, which no git command reads (lint's baseline, the fixture-version guard).
        with mock.patch.dict(os.environ, {"CHANGE_SCOPE_EVENT": "push", "CHANGE_SCOPE_BASE": "0" * 40,
                                          "CHANGE_SCOPE_HEAD": "abc", "GITHUB_REF": "refs/heads/renovate/x"}):
            self.assertEqual(cs.scope_env(), ("push", "", "abc"))


class CheckTest(unittest.TestCase):
    def test_valid_fixture_passes(self) -> None:
        self.assertEqual(Fixture(self).errors(), [])

    def assertRejected(self, fixture: Fixture, fragment: str) -> None:
        errors = fixture.errors()
        self.assertTrue(any(fragment in e for e in errors), errors)

    def test_a_pull_request_workflow_the_contract_does_not_name_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.workflow(ON_BLOCK + "jobs:\n  x:\n    runs-on: ubuntu-24.04\n", "new.yml")
        self.assertRejected(fixture, "new.yml: a pull-request workflow's jobs must be named")

    def test_a_pull_request_workflow_without_a_schedule_is_refused(self) -> None:
        fixture = Fixture(self)
        text = fixture.files[".github/workflows/example-ci.yml"]
        fixture.workflow(text.replace("  schedule:\n    - cron: '0 0 * * *'\n", ""))
        self.assertRejected(fixture, "keeps a `schedule:` full run")

    def test_schedule_only_workflow_is_exempt(self) -> None:
        fixture = Fixture(self)
        fixture.workflow("name: weekly\non:\n  schedule:\n    - cron: '0 0 * * 1'\njobs:\n  x:\n", "weekly.yml")
        self.assertEqual(fixture.errors(), [])

    def test_paths_filter_is_refused(self) -> None:
        fixture = Fixture(self)
        text = fixture.files[".github/workflows/example-ci.yml"].replace(
            "  schedule:\n", '  push:\n    branches: ["w/**", main]\n    paths:\n      - "x/**"\n  schedule:\n'
        )
        fixture.workflow(text)
        self.assertRejected(fixture, "no `paths:` filter")

    def test_job_not_gated_by_scope_is_refused(self) -> None:
        fixture = Fixture(self)
        text = fixture.files[".github/workflows/example-ci.yml"]
        fixture.workflow(text.replace(f"    if: {cs.job_if('build')}\n", ""))
        self.assertRejected(fixture, "job `build` must run only")
        # Another job's name in the condition does not gate this one.
        fixture.workflow(text.replace("'build') }}", "'other') }}"))
        self.assertRejected(fixture, "job `build` must run only")

    def test_job_not_needing_scope_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.workflow(fixture.files[".github/workflows/example-ci.yml"].replace("    needs: [plan]\n", ""))
        self.assertRejected(fixture, "job `build` must need `plan`")

    def test_the_required_job_waits_for_every_job_and_always_reports(self) -> None:
        fixture = Fixture(self)
        text = fixture.files[".github/workflows/example-ci.yml"]
        gate = "  required:\n    name: required\n    needs: [plan, build]\n    if: ${{ always() }}\n    runs-on: ubuntu-24.04\n"
        fixture.workflow(text.rstrip("\n") + "\n" + gate)
        self.assertEqual(fixture.errors(), [])
        fixture.workflow(text.rstrip("\n") + "\n" + gate.replace("[plan, build]", "[plan]"))
        self.assertRejected(fixture, "job `required` must need every other job")
        fixture.workflow(text.rstrip("\n") + "\n" + gate.replace("${{ always() }}", cs.job_if("build")))
        self.assertRejected(fixture, "job `required` must run `if: ${{ always() }}`")

    def test_missing_scope_job_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.workflow(ON_BLOCK + "jobs:\n" + BUILD_JOB)
        self.assertRejected(fixture, "job `plan` must run")

    def test_scope_job_for_another_workflow_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.workflow(fixture.files[".github/workflows/example-ci.yml"].replace("--workflow example-ci.yml", "--workflow other.yml"))
        self.assertRejected(fixture, "job `plan` must run")

    def test_a_job_the_contract_or_the_workflow_does_not_have_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.workflow(fixture.files[".github/workflows/example-ci.yml"] + BUILD_JOB.replace("build", "extra"))
        self.assertRejected(fixture, "job `extra` is not named in")
        fixture = Fixture(self)
        fixture.contract["jobs"]["gone"] = {"workflow": "example-ci.yml", "paths": ["rust-toolchain.toml"]}
        self.assertRejected(fixture, "names job `gone`, which the workflow does not have")

    def test_stale_glob_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.contract["path_sets"]["example"].append("platforms/gone/**")
        self.assertRejected(fixture, "`platforms/gone/**` names no tracked file")

    def test_an_xtask_job_must_take_xtask_inputs(self) -> None:
        fixture = Fixture(self)
        fixture.contract["path_sets"]["example"].remove("tools/xtask/**")
        self.assertRejected(fixture, "does not take `tools/xtask/**`")

    def test_listed_but_missing_workflow_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.contract["jobs"]["gone"] = {"workflow": "gone.yml", "always": "r", "owns": []}
        self.assertRejected(fixture, "gone.yml: listed")

    def test_a_job_every_change_runs_says_why_and_names_no_paths(self) -> None:
        for change in ({"always": " "}, {"paths": ["docs/**"]}):
            fixture = Fixture(self)
            fixture.contract["jobs"]["guard"].update(change)
            self.assertRejected(fixture, "states why every change runs the job")

    def test_only_a_job_every_change_runs_owns_paths(self) -> None:
        fixture = Fixture(self)
        fixture.contract["jobs"]["build"]["owns"] = ["docs/**"]
        self.assertRejected(fixture, "only an `always` job has `owns`")

    def test_stale_owned_glob_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.contract["jobs"]["guard"]["owns"].append("gone/**")
        self.assertRejected(fixture, "jobs.guard: `gone/**` names no tracked file")


class MainOnlyTest(unittest.TestCase):
    """One place says which jobs a worker branch leaves to main."""

    def fixture(self, branches: str, main_only: bool) -> Fixture:
        fixture = Fixture(self)
        text = fixture.files[".github/workflows/example-ci.yml"]
        fixture.workflow(text.replace("  schedule:\n", f"  push:\n    branches: {branches}\n  schedule:\n"))
        fixture.contract["jobs"]["build"]["main_only"] = main_only
        return fixture

    def test_a_workflow_runs_where_its_jobs_do(self) -> None:
        self.assertEqual(self.fixture('["w/**", main]', False).errors(), [])
        self.assertEqual(self.fixture("[main]", True).errors(), [])
        self.assertTrue(any("every job is main_only" in e for e in self.fixture('["w/**", main]', True).errors()))
        self.assertTrue(any("runs on push but not on `w/**`" in e for e in self.fixture("[main]", False).errors()))

    def test_one_place_says_where_a_job_runs_instead(self) -> None:
        main_only, branch_only = {"main_only": True}, {"branch_only": True}
        for event, ref, heavy, plan in (
            ("push", "refs/heads/w/topic", False, True), ("pull_request", "refs/pull/1/merge", False, True),
            ("push", "refs/heads/main", True, False), ("schedule", "refs/heads/main", True, True),
            ("workflow_dispatch", "refs/heads/w/topic", True, True),
            ("merge_group", "refs/heads/gh-readonly-queue/main/x", True, True),
        ):
            with self.subTest(event=event, ref=ref):
                self.assertEqual(cs.waits_for(main_only, event, ref) is None, heavy)
                self.assertEqual(cs.waits_for(branch_only, event, ref) is None, plan)
                self.assertIsNone(cs.waits_for({}, event, ref))

    def select(self, ref: str, asked: str = "", event: str = "push") -> tuple[str, str]:
        found = dict.fromkeys(("foundation-rust", "foundation-compose", "infra-plan"), "why")
        with tempfile.TemporaryDirectory() as directory, \
                mock.patch.dict(os.environ, {"CHANGE_SCOPE_EVENT": event, "GITHUB_REF": ref, "CHANGE_SCOPE_JOBS": asked,
                                             "GITHUB_OUTPUT": f"{directory}/out"}), \
                mock.patch.object(cs, "select_jobs", return_value=found), \
                mock.patch.object(cs, "scope_env", return_value=("pull_request", "b", "h")), \
                mock.patch.object(cs, "git_changed_paths", return_value=set()), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            cs.select_main("ci.yml")
            return Path(f"{directory}/out").read_text(encoding="utf-8"), out.getvalue()

    def test_the_run_drops_them_and_says_so(self) -> None:
        written, said = self.select("refs/heads/w/x")
        self.assertEqual(written, 'jobs=["foundation-rust", "infra-plan"]\n')
        self.assertIn("::warning title=foundation-compose does not run here::", said)
        self.assertEqual(self.select("refs/heads/main")[0], 'jobs=["foundation-compose", "foundation-rust"]\n')

    def test_a_run_by_hand_takes_the_jobs_it_names_and_no_other(self) -> None:
        self.assertEqual(self.select("refs/heads/main", "repo foundation-db", "workflow_dispatch")[0],
                         'jobs=["foundation-db", "repo"]\n')
        for unknown in ("gone", "aws-images"):  # not a job, or another workflow's
            with self.assertRaisesRegex(SystemExit, f"has no job {unknown}"):
                self.select("refs/heads/main", unknown, "workflow_dispatch")


@unittest.skipUnless(shutil.which("bash") and shutil.which("jq"), "needs bash and jq, which the CI runner has")
class RequiredTest(unittest.TestCase):
    """ci.yml's `required`, the one result a merge waits for, run as the runner runs it."""

    def verdict(self, results: dict[str, str], named: object = ("build",)) -> int:
        block = cs._jobs((cs.ROOT / cs.WORKFLOWS / "ci.yml").read_text(encoding="utf-8"))["required"]
        script = textwrap.dedent(block.split("        run: |\n", 1)[1])
        needs = {job: {"result": result, "outputs": {}} for job, result in results.items()}
        needs["plan"]["outputs"] = {} if named is None else {"jobs": named if isinstance(named, str) else json.dumps(named)}
        return subprocess.run([shutil.which("bash"), "--noprofile", "--norc", "-eo", "pipefail", "-c", script],
                              env={**os.environ, "NEEDS": json.dumps(needs)}, capture_output=True, check=False).returncode

    def test_it_passes_when_every_named_job_succeeded(self) -> None:
        self.assertEqual(self.verdict({"plan": "success", "build": "success", "other": "skipped"}), 0)
        self.assertEqual(self.verdict({"plan": "success", "build": "skipped"}, []), 0)

    def test_it_is_red_for_anything_else(self) -> None:
        for why, results, named in (
            ("a named job failed", {"plan": "success", "build": "failure"}, ["build"]),
            ("a named job was cancelled or timed out", {"plan": "success", "build": "cancelled"}, ["build"]),
            ("a named job was skipped", {"plan": "success", "build": "skipped"}, ["build"]),
            ("a job nobody named failed", {"plan": "success", "build": "failure"}, []),
            ("a named job is not here", {"plan": "success", "build": "success"}, ["build", "gone"]),
            ("the plan failed", {"plan": "failure", "build": "skipped"}, None),
            ("the plan was cancelled", {"plan": "cancelled", "build": "skipped"}, None),
            ("the plan was skipped", {"plan": "skipped", "build": "skipped"}, None),
            ("the plan named nothing readable", {"plan": "success", "build": "skipped"}, ""),
        ):
            with self.subTest(why):
                self.assertNotEqual(self.verdict(results, named), 0)


class LocalActionTest(unittest.TestCase):
    def test_a_local_action_the_workflow_uses_is_an_input(self) -> None:
        fixture = Fixture(self)
        fixture.files[".github/actions/setup/action.yml"] = "runs:\n  using: composite\n"
        text = fixture.files[".github/workflows/example-ci.yml"]
        fixture.workflow(text + "      - uses: ./.github/actions/setup  # one setup\n")
        root = fixture.write()
        inputs = cs.job_inputs(root, "build", {"workflow": "example-ci.yml", "paths": []})
        self.assertTrue(cs.matches(".github/actions/setup/action.yml", inputs))


class AnchoredStepTest(unittest.TestCase):
    def test_a_step_used_by_its_anchor_s_name_is_the_job_s_own(self) -> None:
        text = ("jobs:\n  a:\n    steps:\n      - &setup\n        name: Set up\n        run: bash scripts/ci/x.sh\n      - run: true\n"
                "  b:\n    steps:\n      - *setup\n      - run: echo b\n")
        self.assertIn("run: bash scripts/ci/x.sh", cs._jobs("on:\n" + text)["b"])
        self.assertNotIn("run: true", cs._jobs("on:\n" + text)["b"])


class ReadScanTest(unittest.TestCase):
    """A file an area's sources read outside the area must be an input (the #456 review)."""

    def scan(self, source: str, text: str, extra: dict[str, str] | None = None) -> list[str]:
        fixture = Fixture(self)
        fixture.files[source] = text
        fixture.files.update(extra or {})
        return fixture.errors()

    def test_relative_read_outside_the_area_is_refused(self) -> None:
        errors = self.scan(
            "platforms/example/web/edge.test.ts",
            'readFileSync(resolve(__dirname, "../../other/contract.json"), "utf8");\n',
            {"platforms/other/contract.json": "{}"},
        )
        self.assertTrue(any("reads `platforms/other/contract.json`" in e for e in errors), errors)

    def test_root_relative_read_is_refused_and_listing_it_clears_it(self) -> None:
        source = "platforms/example/src/lib.rs"
        text = 'const S: &str = include_str!("../../../docs/guide.md");\n'
        self.assertTrue(any("reads `docs/guide.md`" in e for e in self.scan(source, text)))
        fixture = Fixture(self)
        fixture.files[source] = text
        fixture.contract["path_sets"]["example"].append("docs/guide.md")
        self.assertEqual(fixture.errors(), [])

    def test_directory_is_narrowed_by_the_names_joined_onto_it(self) -> None:
        errors = self.scan(
            "platforms/example/web/check.mjs",
            'const docs = resolve(here, "../../other");\nconst pairs = [["contract.json", "x.d.ts"]];\n',
            {"platforms/other/contract.json": "{}", "platforms/other/unread.json": "{}"},
        )
        self.assertTrue(any("reads `platforms/other/contract.json`" in e for e in errors), errors)
        self.assertFalse(any("unread.json" in e or "reads `platforms/other`" in e for e in errors), errors)

    def test_a_path_from_the_package_directory_joined_at_run_time_is_refused(self) -> None:
        # 2026-11-11: gongzzang's media_mirrors_foundation.rs, the read #1302 broke without running it.
        errors = self.scan(
            "platforms/example/crates/kernel/tests/mirror.rs",
            'fn other(path: &str) -> String {\n'
            '    std::fs::read_to_string(PathBuf::from("../../../other").join(path)).unwrap()\n'
            "}\n"
            'fn t() { other("crates/kernel/src/media.rs"); }\n',
            {
                "platforms/example/crates/kernel/Cargo.toml": "[package]\n",
                "platforms/other/crates/kernel/src/media.rs": "",
                "platforms/other/crates/kernel/src/unread.rs": "",
            },
        )
        self.assertTrue(any("reads `platforms/other/crates/kernel/src/media.rs`" in e for e in errors), errors)
        self.assertFalse(any("unread.rs" in e for e in errors), errors)

    def test_the_package_directory_is_the_nearest_manifest_above_the_source(self) -> None:
        tracked = {"a/Cargo.toml", "a/b/package.json", "a/b/src/x.ts", "a/c/src/y.rs", "z/q.py"}
        self.assertEqual(cs.package_dir("a/b/src/x.ts", tracked), "a/b")
        self.assertEqual(cs.package_dir("a/c/src/y.rs", tracked), "a")
        self.assertIsNone(cs.package_dir("z/q.py", tracked))

    def test_comment_is_not_a_read(self) -> None:
        self.assertEqual(self.scan("platforms/example/src/a.rs", '// see "docs/guide.md"\n'), [])

    def test_read_inside_the_area_needs_nothing(self) -> None:
        self.assertEqual(self.scan("platforms/example/src/b.rs", 'include_str!("lib.rs");\n'), [])


class CratesTest(unittest.TestCase):
    """Which crates of a workspace a pull request verifies."""

    WS = "platforms/ws"
    # kernel <- domain <- api; tool depends on nothing; app dev-depends on domain.
    MEMBERS = {
        "kernel": ("platforms/ws/crates/kernel", set()),
        "domain": ("platforms/ws/crates/domain", {"kernel"}),
        "api": ("platforms/ws/services/api", {"domain"}),
        "app": ("platforms/ws/services/app", {"domain"}),
        "tool": ("platforms/ws/tools/tool", set()),
    }
    CONTRACT = {
        "crates": {"run_all": ["**/Cargo.lock", "tools/xtask/**"], "run_all_in_workspace": ["Cargo.toml", ".config/**"]}
    }

    def decide(self, changed, event="pull_request", reads=None):
        return cs.decide_crates(self.CONTRACT, self.WS, event, changed, self.MEMBERS, reads or {})

    def test_a_change_in_one_crate_selects_it_and_its_dependents_only(self) -> None:
        selected, direct, _, _ = self.decide({"platforms/ws/crates/domain/src/lib.rs"})
        self.assertEqual(direct, {"domain"})
        self.assertEqual(selected, {"domain", "api", "app"})

    def test_a_leaf_crate_selects_itself(self) -> None:
        selected, _, _, _ = self.decide({"platforms/ws/services/api/tests/route.rs"})
        self.assertEqual(selected, {"api"})

    def test_a_full_run_trigger_selects_everything(self) -> None:
        for path in (
            "platforms/ws/Cargo.lock",
            "platforms/ws/Cargo.toml",
            "platforms/ws/.config/nextest.toml",
            "tools/xtask/src/main.rs",
            cs.CONTRACT,
            cs.SELECTOR,
            "platforms/ws/src/stray.rs",
        ):
            with self.subTest(path=path):
                selected, _, _, reason = self.decide({path, "platforms/ws/services/api/src/lib.rs"})
                self.assertIsNone(selected, reason)

    def test_events_other_than_a_pull_request_select_everything(self) -> None:
        for event in ("push", "schedule", "workflow_dispatch", ""):
            with self.subTest(event=event):
                self.assertIsNone(self.decide({"platforms/ws/services/api/src/lib.rs"}, event)[0])
        self.assertIsNone(self.decide(None)[0])

    def test_a_file_outside_every_crate_selects_its_readers(self) -> None:
        reads = {"api": {"platforms/ws/config/routes.json"}, "kernel": {"platforms/ws/migrations"}}
        self.assertEqual(self.decide({"platforms/ws/config/routes.json"}, reads=reads)[0], {"api"})
        selected, direct, _, _ = self.decide({"platforms/ws/migrations/0001_a.sql"}, reads=reads)
        self.assertEqual(direct, {"kernel"})
        self.assertEqual(selected, set(self.MEMBERS) - {"tool"})

    def test_a_file_no_crate_reads_selects_nothing(self) -> None:
        selected, direct, _, _ = self.decide({"platforms/ws/scripts/job.py", "docs/guide.md"})
        self.assertEqual((selected, direct), (set(), set()))

    def test_member_reads_resolve_quoted_paths_and_deleted_files(self) -> None:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        source = "platforms/ws/services/api/src/lib.rs"
        (root / source).parent.mkdir(parents=True)
        (root / source).write_text(
            'const C: &str = include_str!("../../../config/routes.json");\n'
            'static M: Migrator = sqlx::migrate!("../../migrations");\n',
            encoding="utf-8",
        )
        # routes.json is deleted on this branch: it is in the list only because it changed.
        tracked = [source, "platforms/ws/config/routes.json", "platforms/ws/migrations/0001_a.sql"]
        reads = cs.member_reads(root, self.WS, self.MEMBERS, tracked)
        self.assertEqual(reads["api"], {"platforms/ws/config/routes.json", "platforms/ws/migrations"})

    def test_a_declared_directory_selects_its_reader_for_a_file_its_sources_do_not_quote(self) -> None:
        # 2026-11-11 (#1268, run 42959846237): foundation-jobs opens infra/systemd by the job list's
        # names and quotes two test units, so a third unit's edit selected nothing and main failed.
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        source = "platforms/ws/tools/tool/src/lib.rs"
        (root / source).parent.mkdir(parents=True)
        (root / source).write_text(
            'pub const UNIT_DIR: &str = "infra/systemd";\n#[test]\nfn t() { name("a.service"); }\n', encoding="utf-8"
        )
        tracked = [source, "platforms/ws/infra/systemd/a.service", "platforms/ws/infra/systemd/b.service"]
        reads = cs.member_reads(root, self.WS, self.MEMBERS, tracked)
        changed = {"platforms/ws/infra/systemd/b.service"}
        self.assertEqual(self.decide(changed, reads=reads)[0], set())
        contract = {"crates": {**self.CONTRACT["crates"], "reads": {"tool": ["platforms/ws/infra/systemd"], "other-ws": ["x"]}}}
        for name, paths in cs.declared_reads(contract, self.MEMBERS, reads).items():
            reads[name] |= paths
        self.assertEqual(cs.decide_crates(contract, self.WS, "pull_request", changed, self.MEMBERS, reads)[0], {"tool"})

    def test_a_generated_artifact_is_read_like_a_tracked_file(self) -> None:
        # A job list change (a definition) reaches the crates that quote the job list.
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        source = "platforms/ws/tools/tool/src/lib.rs"
        (root / source).parent.mkdir(parents=True)
        (root / source).write_text('pub const JOB_LIST: &str = "orchestration/jobs.v1.json";\n', encoding="utf-8")
        generated = "platforms/ws/orchestration/jobs.v1.json"
        self.assertEqual(cs.member_reads(root, self.WS, self.MEMBERS, [source])["tool"], set())
        self.assertEqual(cs.member_reads(root, self.WS, self.MEMBERS, [source, generated])["tool"], {generated})
        self.assertIn("platforms/foundation-platform/orchestration/jobs.v1.json", cs.checkout_files(cs.ROOT))

    def test_a_test_that_walks_every_crate_reads_every_crate(self) -> None:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        source = "platforms/ws/tools/tool/tests/one_caller.rs"
        (root / source).parent.mkdir(parents=True)
        (root / source).write_text(
            'for top in ["crates", "services", "unrelated"] {}\n// "tools" in a comment is no read\n'
            'let doc = json!({"tools": {}}); let image = &doc["tools"]["x"];\n',
            encoding="utf-8",
        )
        reads = cs.member_reads(root, self.WS, self.MEMBERS, [source])
        self.assertEqual(reads["tool"], {"platforms/ws/crates", "platforms/ws/services"})
        selected, _, _, _ = self.decide({"platforms/ws/services/api/src/lib.rs"}, reads=reads)
        self.assertEqual(selected, {"api", "tool"})

    def test_a_walk_over_every_crate_reruns_the_walker_and_not_its_dependents(self) -> None:
        # domain's test walks every crate under services/; a data file inside api changes: api runs
        # (as the crate holding it), domain runs (it reads it), domain's other dependents do not.
        reads = {"domain": {"platforms/ws/services"}}
        selected, direct, readers, _ = self.decide({"platforms/ws/services/api/fixtures/example.json"}, reads=reads)
        self.assertEqual((direct, readers), ({"api"}, {"domain"}))
        self.assertEqual(selected, {"api", "domain"})
        # A file a crate names itself may be compiled in: that crate's dependents still run.
        reads = {"domain": {"platforms/ws/services/api/fixtures/example.json"}}
        selected, direct, _, _ = self.decide({"platforms/ws/services/api/fixtures/example.json"}, reads=reads)
        self.assertEqual(direct, {"api", "domain"})
        self.assertEqual(selected, {"api", "domain", "app"})

    def test_a_crate_whose_tests_read_another_crates_source_is_selected_with_it(self) -> None:
        # tool's test reads kernel's source as text: tool runs, but tool's dependents do not.
        reads = {"tool": {"platforms/ws/crates/kernel/src/lib.rs"}, "api": {"platforms/ws/crates/domain"}}
        selected, direct, readers, _ = self.decide({"platforms/ws/crates/kernel/src/lib.rs"}, reads=reads)
        self.assertEqual((direct, readers), ({"kernel"}, {"tool"}))
        self.assertEqual(selected, set(self.MEMBERS))
        _, direct, readers, _ = self.decide({"platforms/ws/crates/domain/src/lib.rs"}, reads=reads)
        self.assertEqual((direct, readers), ({"domain"}, set()), "api is selected as domain's dependent")

    def test_a_data_file_inside_a_crate_selects_its_readers_with_their_dependents(self) -> None:
        reads = {"domain": {"platforms/ws/tools/tool/fixtures/rows.json"}}
        selected, direct, readers, _ = self.decide({"platforms/ws/tools/tool/fixtures/rows.json"}, reads=reads)
        self.assertEqual((direct, readers), ({"tool", "domain"}, set()))
        self.assertEqual(selected, {"tool", "domain", "api", "app"})

    def test_closure_follows_dependents_transitively(self) -> None:
        self.assertEqual(cs.closure(self.MEMBERS, {"kernel"}), {"kernel", "domain", "api", "app"})
        self.assertEqual(cs.closure(self.MEMBERS, set()), set())

    def test_a_stale_run_all_glob_is_refused(self) -> None:
        fixture = Fixture(self)
        fixture.contract["crates"]["run_all"].append("gone/**")
        self.assertTrue(any("crates.run_all: `gone/**` names no tracked file" in e for e in fixture.errors()))


class SuitesTest(unittest.TestCase):
    """Whether a pull request runs a workspace's Python and Node suites."""

    WS = CratesTest.WS
    MEMBERS = CratesTest.MEMBERS
    CONTRACT = CratesTest.CONTRACT

    def decide(self, changed, event="pull_request", reads=frozenset()):
        return cs.decide_suites(self.CONTRACT, self.WS, event, changed, self.MEMBERS, set(reads))[0]

    def test_a_rust_only_change_skips_the_suites(self) -> None:
        self.assertFalse(self.decide({"platforms/ws/services/api/src/lib.rs", "platforms/ws/crates/kernel/Cargo.toml"}))
        self.assertFalse(self.decide({"platforms/other/src/lib.rs", "docs/guide.md"}))

    def test_a_change_outside_every_crate_runs_them(self) -> None:
        self.assertTrue(self.decide({"platforms/ws/services/api/src/lib.rs", "platforms/ws/scripts/job.py"}))

    def test_a_crate_file_a_suite_reads_runs_them(self) -> None:
        reads = {"platforms/ws/crates/kernel/fixtures"}
        self.assertTrue(self.decide({"platforms/ws/crates/kernel/fixtures/rows.json"}, reads=reads))
        self.assertTrue(self.decide({"docs/contract.json"}, reads={"docs/contract.json"}))

    def test_run_all_and_other_events_run_them(self) -> None:
        self.assertTrue(self.decide({"platforms/ws/Cargo.lock"}))
        self.assertTrue(self.decide({"platforms/ws/services/api/src/lib.rs"}, event="push"))
        self.assertTrue(self.decide(None))

    def test_suite_reads_scan_non_rust_sources_only(self) -> None:
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        files = {
            "platforms/ws/scripts/test_job.py": 'open("platforms/ws/crates/kernel/fixtures/rows.json")\n',
            "platforms/ws/crates/kernel/src/lib.rs": 'include_str!("../../../config/routes.json");\n',
            "platforms/ws/crates/kernel/fixtures/rows.json": "[]",
            "platforms/ws/config/routes.json": "{}",
        }
        for path, text in files.items():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text, encoding="utf-8")
        self.assertEqual(cs.suite_reads(root, self.WS, list(files)), {"platforms/ws/crates/kernel/fixtures/rows.json"})


class ComputedPathsTest(unittest.TestCase):
    """A test reads what it builds from its own file's path (W136, 2026-12-15: #2361 and #2395 broke main
    because the tests that glob or walk those files were not selected)."""

    WS = "platforms/ws"
    FILES = {
        "platforms/ws/contracts/hub-a-source-objects.json": "{}\n",
        "platforms/ws/contracts/hub-b-source-objects.json": "{}\n",
        "platforms/ws/spark/tests/test_globs_contracts.py": (
            "from pathlib import Path\nSPARK = Path(__file__).resolve().parents[1]\n"
            'LAYOUTS = (SPARK.parent / "contracts").glob("hub-*-source-objects.json")\n'
        ),
        "platforms/ws/spark/tests/test_reads_one.py": (
            "import pathlib\nSPARK = pathlib.Path(__file__).resolve().parents[1]\n"
            'TEXT = (SPARK.parent / "contracts/hub-b-source-objects.json").read_text()\n'
        ),
        "platforms/ws/spark/tests/test_walks_the_area.py": (
            "import os\nfrom pathlib import Path\nPLATFORM = Path(__file__).resolve().parents[2]\n"
            "FOUND = [f for _, _, f in os.walk(PLATFORM)]\n"
        ),
        "platforms/ws/probes/measure.py": "X = 1\n",
        "platforms/ws/units/a.d/x.conf": "[Service]\n",
        "platforms/ws/tests/test_fstring_join.py": (
            "import pathlib\nUNITS = pathlib.Path(__file__).resolve().parents[1] / \"units\"\n"
            'DROPS = (UNITS / f"{NAME}.d").glob("*.conf")\n'
        ),
        "platforms/ws/tests/test_temporary.py": "import tempfile, pathlib\nWORK = pathlib.Path(tempfile.mkdtemp())\nFILES = WORK.glob('*')\n",
        "platforms/ws/stack/nat.tf": "module \"nat\" {}\n",
        "platforms/ws/tests/stack_helper.py": (
            "import pathlib\nSTACK = pathlib.Path(__file__).resolve().parents[1] / \"stack\"\n\n\n"
            "def stack(directory: pathlib.Path = STACK, *, pattern=None):\n    return sorted(directory.glob(\"*.tf\"))\n"
        ),
        "platforms/ws/tests/test_reads_the_stack.py": "import stack_helper\nNAT = stack_helper.stack()[\"module\"]\n",
    }

    def select(self, changed: set[str]):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        for path, text in self.FILES.items():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text, encoding="utf-8")
        tracked = sorted(self.FILES)
        return cs.select_suite_modules(self.WS, changed, tracked, cs.dependency_graph(root, tracked))[0]

    def test_a_contract_selects_the_test_that_globs_its_directory_from_its_own_path(self) -> None:
        # #2361: test_apartment_price_contract.py globs (SPARK.parent / "contracts").
        tests = self.select({"platforms/ws/contracts/hub-a-source-objects.json"})
        self.assertIn("platforms/ws/spark/tests/test_globs_contracts.py", tests)
        self.assertNotIn("platforms/ws/spark/tests/test_reads_one.py", tests, "it reads hub-b alone")
        self.assertIn("platforms/ws/spark/tests/test_reads_one.py", self.select({"platforms/ws/contracts/hub-b-source-objects.json"}))

    def test_any_file_selects_the_test_that_walks_the_area(self) -> None:
        # #2395: test_snapshot_readers_are_pinned.py walks the platform (os.walk(PLATFORM)).
        tests = self.select({"platforms/ws/probes/measure.py"})
        self.assertEqual(tests, {"platforms/ws/spark/tests/test_walks_the_area.py"})

    def test_a_join_it_cannot_evaluate_reads_the_deepest_directory_it_can(self) -> None:
        tests = self.select({"platforms/ws/units/a.d/x.conf"})
        self.assertIn("platforms/ws/tests/test_fstring_join.py", tests)
        self.assertNotIn("platforms/ws/spark/tests/test_globs_contracts.py", tests)

    def test_a_helper_reads_its_parameter_s_default_and_its_importer_is_selected(self) -> None:
        # #2491: aws_stack.stack(directory=STACK) globs infra/aws/*.tf; test_aws_egress reads nat.tf through it.
        tests = self.select({"platforms/ws/stack/nat.tf"})
        self.assertIn("platforms/ws/tests/test_reads_the_stack.py", tests)
        self.assertNotIn("platforms/ws/tests/test_fstring_join.py", tests)

    def test_a_scan_of_a_path_not_built_from_its_own_file_reads_nothing(self) -> None:
        tests = self.select({"platforms/ws/units/a.d/x.conf"})
        self.assertNotIn("platforms/ws/tests/test_temporary.py", tests)


class SuiteModulesTest(unittest.TestCase):
    """Which Python test modules and Node packages a pull request runs."""

    WS = "platforms/ws"
    FILES = {
        "platforms/ws/jobs/kernel.py": "VALUE = 1\n",
        "platforms/ws/jobs/gold.py": "import kernel\n",
        "platforms/ws/jobs/other.py": "X = 2\n",
        "platforms/ws/scripts/bake.sh": 'python3 "platforms/ws/jobs/gold.py"\n',
        "platforms/ws/config/routes.json": "{}\n",
        "platforms/ws/tests/test_gold.py": "from jobs import gold\n",
        "platforms/ws/tests/test_bake.py": 'subprocess.run(["bash", "platforms/ws/scripts/bake.sh"])\n',
        "platforms/ws/tests/test_routes.py": 'open("platforms/ws/config/routes.json")\n',
        "platforms/ws/tests/test_other.py": "import other\n",
        "platforms/ws/jobs/mentions.py": 'NOTE = "test_other.py"\n',
        "platforms/ws/tests/test_mentions.py": "import mentions\n",
        "platforms/ws/services/gw/package.json": "{}\n",
        "platforms/ws/services/gw/src/index.ts": 'readFileSync("platforms/ws/config/routes.json")\n',
        "platforms/ws/edge/pnpm-workspace.yaml": "packages: []\n",
        "platforms/ws/edge/pnpm-lock.yaml": "\n",
        "platforms/ws/edge/package.json": "{}\n",
        "platforms/ws/edge/shared/package.json": '{"name": "@x/shared"}\n',
        "platforms/ws/edge/shared/cors.ts": "export {}\n",
        "platforms/ws/edge/one/package.json": '{"name": "one", "dependencies": {"@x/shared": "workspace:*"}}\n',
        "platforms/ws/edge/two/package.json": '{"name": "two"}\n',
        "platforms/ws/edge/api/orphan.csv": "a,b\n",
        "platforms/ws/data/orphan.csv": "a,b\n",
        "platforms/ws/jobs/listed.py": "Y = 3\n",
        "platforms/ws/tests/test_listed_by_name.py": 'MODULES = ("listed",)\nimportlib.import_module(MODULES[0])\n',
        "platforms/ws/tests/test_quotes_a_word.py": 'LABEL = "listed"\n',
    }

    def select(self, changed: set[str]):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root)
        for path, text in self.FILES.items():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text, encoding="utf-8")
        tracked = sorted(self.FILES)
        return cs.select_suite_modules(self.WS, changed, tracked, cs.dependency_graph(root, tracked))

    def test_a_module_selects_the_tests_that_import_it_at_any_depth(self) -> None:
        tests, nodes, _ = self.select({"platforms/ws/jobs/kernel.py"})
        self.assertIn("platforms/ws/tests/test_gold.py", tests, "test_gold imports gold, which imports kernel")
        self.assertIn("platforms/ws/tests/test_bake.py", tests, "test_bake starts bake.sh, which runs gold")
        self.assertNotIn("platforms/ws/tests/test_other.py", tests)
        self.assertEqual(nodes, set())

    def test_a_module_loaded_by_its_quoted_name_selects_the_test_that_loads_it(self) -> None:
        # 2026-11-11: #1330 and test_deferred_pyspark_names_resolve.py.
        tests, _, _ = self.select({"platforms/ws/jobs/listed.py"})
        self.assertIn("platforms/ws/tests/test_listed_by_name.py", tests)
        self.assertNotIn("platforms/ws/tests/test_quotes_a_word.py", tests, "a quoted word alone imports nothing")

    def test_a_file_selects_the_tests_and_packages_that_name_it(self) -> None:
        tests, nodes, _ = self.select({"platforms/ws/config/routes.json"})
        self.assertEqual(tests, {"platforms/ws/tests/test_routes.py"})
        self.assertEqual(nodes, {"platforms/ws/services/gw"})

    def test_a_pnpm_workspace_runs_the_members_its_shared_files_reach(self) -> None:
        edge = "platforms/ws/edge"
        _, nodes, _ = self.select({f"{edge}/shared/cors.ts"})
        self.assertEqual(nodes, {f"{edge}/shared", f"{edge}/one"}, "one links to shared, two does not")
        _, nodes, _ = self.select({f"{edge}/pnpm-lock.yaml"})
        self.assertEqual(nodes, {f"{edge}/shared", f"{edge}/one", f"{edge}/two"})
        tests, _, reason = self.select({f"{edge}/api/orphan.csv"})
        self.assertIsNone(tests, f"the root owns no other file under it: {reason}")

    def test_a_changed_test_runs_itself_and_pulls_in_nothing(self) -> None:
        tests, _, _ = self.select({"platforms/ws/tests/test_other.py"})
        self.assertEqual(tests, {"platforms/ws/tests/test_other.py"}, "mentions.py names it; code never depends on a test")

    def test_a_file_nothing_names_runs_every_suite(self) -> None:
        tests, _, reason = self.select({"platforms/ws/data/orphan.csv"})
        self.assertIsNone(tests, reason)

    def test_a_run_all_input_or_another_event_runs_every_suite(self) -> None:
        """#710 changed a workflow and this selector; the suites must all run, not 7 modules."""
        contract = CratesTest.CONTRACT
        members = CratesTest.MEMBERS
        unreachable = lambda: self.fail("a run-all answer must not need the graph")  # noqa: E731
        for event, changed in (
            ("pull_request", {"tools/xtask/src/main.rs", "platforms/ws/scripts/job.py"}),
            ("pull_request", {cs.SELECTOR}),
            ("push", {"platforms/ws/scripts/job.py"}),
            ("pull_request", None),
        ):
            with self.subTest(event=event, changed=changed):
                kind, tests, nodes, reason = cs.suite_answer(
                    contract, "platforms/ws", event, changed, members, set(), [], unreachable
                )
                self.assertEqual(kind, "all", reason)

    def test_a_pull_request_skips_a_workspace_the_change_does_not_reach(self) -> None:
        kind, tests, nodes, reason = cs.suite_answer(CratesTest.CONTRACT, "platforms/ws", "pull_request", {"docs/readme.md"},
                                                     CratesTest.MEMBERS, set(), [], lambda: self.fail("no graph"))
        self.assertEqual((kind, tests, nodes), ("some", set(), set()), reason)

    def test_documentation_and_rust_reach_no_suite(self) -> None:
        tests, nodes, _ = self.select({"platforms/ws/README.md", "platforms/ws/crates/a/src/lib.rs"})
        self.assertEqual((tests, nodes), (set(), set()))


class RepositoryTest(unittest.TestCase):
    def test_the_repository_contract_holds(self) -> None:
        self.assertEqual(cs.check(), [])

    def test_a_stack_input_that_is_no_release_input_is_refused(self) -> None:
        # aws-apply applies only a commit with a release: such a change alone waited for the next one (2026-12-18).
        contract = cs.load_contract()
        path = "platforms/identity-platform/config/staff-login-policy.v1.json"
        contract["jobs"][cs.RELEASED_JOB]["paths"].remove(path)
        with mock.patch.object(cs, "load_contract", return_value=contract):
            errors = cs.check()
        self.assertEqual([e for e in errors if path in e],
                         [f"`{path}` is an input of {cs.PLANNED_JOB}, so it is applied, but no input of {cs.RELEASED_JOB}: "
                          "it would wait for the next release"])

    def test_the_heavy_jobs_take_what_they_are_built_from(self) -> None:
        area = "platforms/foundation-platform"
        witnesses = {
            "foundation-compose": (f"{area}/.dockerignore", f"{area}/docker-compose.yml", f"{area}/infra/compose/bootstrap-foundation.sql",
                                   f"{area}/migrations/20260719000001_foundation_platform_schema.sql", f"{area}/services/foundation-api/Dockerfile"),
            "foundation-dagster": ("scripts/verify/foundation-dagster-aws.sh", f"{area}/orchestration/deploy/Dockerfile.aws",
                                   f"{area}/orchestration/deploy/requirements-aws.txt", f"{area}/orchestration/jobs.v1.json",
                                   f"{area}/orchestration/tests/test_dagster_aws_pipes.py"),
            "aws-images-check": (f"{area}/orchestration/deploy/Dockerfile.maintenance", "scripts/deploy/aws-images-build.py"),
            "foundation-supply-chain": ("deny.toml", f"{area}/Cargo.lock", f"{area}/crates/foundation-contracts/Cargo.toml", "aqua.yaml"),
        }
        contract = cs.load_contract()
        self.assertTrue({"foundation-compose", "foundation-dagster", "aws-images-check"}
                        <= {job for job, entry in contract["jobs"].items() if entry.get("main_only")})
        for job, paths in witnesses.items():
            for path in paths:
                with self.subTest(job=job, path=path):
                    self.assertIn(job, cs.select_jobs(contract, "ci.yml", "pull_request", {path}))
            with self.subTest(job=job, path="a document"):
                self.assertNotIn(job, cs.select_jobs(contract, "ci.yml", "pull_request", {f"{area}/README.md"}))

    def test_the_aws_images_check_run_holds_no_write_and_publishes_nothing(self) -> None:
        text = (cs.ROOT / cs.WORKFLOWS / "ci.yml").read_text(encoding="utf-8")
        block = cs._jobs(text)["aws-images-check"]
        self.assertIn("scripts/deploy/aws-images-build.py --check-only", block)
        work = "\n".join(line for line in block.splitlines() if "name:" not in line)
        for forbidden in ("permissions:", "attest", "--publish-record", "docker login", "upload-artifact", "ci-cache-write", "CI_SCCACHE_WRITES"):
            with self.subTest(forbidden=forbidden):
                self.assertNotIn(forbidden, work)

    def test_only_a_job_that_runs_pnpm_caches_pnpm(self) -> None:
        # A job that created no store fails main's save step with "Path(s) specified ... do(es) not exist".
        runs = re.compile(r"(?m)(^\s+(run: )?pnpm |--part suites\b|cargo xtask verify (foundation|dawneer)\b(?!.*--part))|run: pnpm install")
        for path in sorted((cs.ROOT / cs.WORKFLOWS).glob("*.yml")):
            for job, block in cs._jobs(path.read_text(encoding="utf-8")).items():
                if re.search(r"(?m)^\s+(cache: pnpm|- name: (Restore|Save) pnpm store)\s*$", block):
                    with self.subTest(workflow=path.name, job=job):
                        self.assertRegex(block, runs)


if __name__ == "__main__":
    unittest.main()
