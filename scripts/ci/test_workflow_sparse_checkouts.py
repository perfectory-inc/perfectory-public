#!/usr/bin/env python3
"""Every workflow job that checks out part of the repository checks out what its scripts import (W133).

A job with `sparse-checkout` holds only the paths it names. scripts/ci/ci_alert.py began importing the shared
redaction (platforms/foundation-platform/orchestration/redaction/redact.py, W130) and the decide jobs of
dependency-advisories.yml, main-health.yml and security-alerts.yml, which check out ci_alert.py alone, could no longer
run it: a verdict change would not have reached #alerts. This reads every workflow, and for each such job every
`python3 <script>.py` and `bash <script>.sh` its steps run, and requires the script and every module of the repository
it imports, transitively (its own directory and the directories it puts on sys.path), to be among the paths named.
"""

from __future__ import annotations

import ast
import fnmatch
import re
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github/workflows"
RUN = re.compile(r"(?:python3(?:\s+-[A-Za-z]+)*|bash)\s+[\"']?(?:\$GITHUB_WORKSPACE/|\$\{\{ github.workspace \}\}/)?([\w./-]+\.(?:py|sh))")


def search_path(script: Path, tree: ast.Module) -> list[Path]:
    """The script's directory and each `Path(__file__).resolve().parents[N] / "dir"` it puts on sys.path."""

    found = [script.parent]
    for node in ast.walk(tree):
        if not (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr in ("insert", "append")
                and ast.unparse(node.func.value) == "sys.path"):
            continue
        expression = ast.unparse(node.args[-1])
        parents = re.search(r"parents\[(\d+)\]", expression)
        relative = re.findall(r"'([^']+)'|\"([^\"]+)\"", expression)
        base = script.resolve().parents[int(parents.group(1))] if parents else script.parent
        found.append(base.joinpath(*[part for pair in relative for part in pair if part]))
    return found


def closure(script: Path) -> set[Path]:
    """The script and every module of the repository it imports, transitively."""

    seen: set[Path] = set()
    pending = [script]
    while pending:
        current = pending.pop()
        if current in seen:
            continue
        seen.add(current)
        if current.suffix != ".py":
            continue
        tree = ast.parse(current.read_text(encoding="utf-8"))
        names = {alias.name.split(".")[0] for node in ast.walk(tree) if isinstance(node, ast.Import) for alias in node.names}
        names |= {node.module.split(".")[0] for node in ast.walk(tree)
                  if isinstance(node, ast.ImportFrom) and node.module and node.level == 0}
        for directory in search_path(current, tree):
            for name in names:
                for candidate in (directory / f"{name}.py", directory / name / "__init__.py"):
                    if candidate.is_file():
                        pending.append(candidate.resolve())
    return seen


def covered(path: str, patterns: list[str]) -> bool:
    return any(path == pattern.strip("/") or path.startswith(pattern.strip("/") + "/") or fnmatch.fnmatchcase(path, pattern)
               for pattern in patterns)


def sparse_jobs():
    for workflow in sorted(WORKFLOWS.glob("*.yml")):
        for job_id, job in (yaml.safe_load(workflow.read_text(encoding="utf-8")).get("jobs") or {}).items():
            steps = job.get("steps") or []
            checkouts = [step for step in steps if str(step.get("uses", "")).startswith("actions/checkout@")]
            if len(checkouts) != 1 or "sparse-checkout" not in (checkouts[0].get("with") or {}):
                continue
            patterns = [line.strip() for line in str(checkouts[0]["with"]["sparse-checkout"]).splitlines() if line.strip()]
            scripts = sorted({match for step in steps for match in RUN.findall(str(step.get("run", "")))})
            yield workflow.name, job_id, patterns, scripts


class EverySparseCheckoutHoldsWhatItRuns(unittest.TestCase):
    def test_every_script_and_its_imports_are_checked_out(self) -> None:
        jobs = list(sparse_jobs())
        self.assertTrue(jobs, "no job checks out part of the repository: the test reads nothing")
        for workflow, job_id, patterns, scripts in jobs:
            for script in scripts:
                path = ROOT / script
                self.assertTrue(path.is_file(), f"{workflow} {job_id}: runs {script}, which does not exist")
                for needed in sorted(closure(path.resolve())):
                    relative = needed.relative_to(ROOT).as_posix()
                    with self.subTest(workflow=workflow, job=job_id, path=relative):
                        self.assertTrue(covered(relative, patterns),
                                        f"{workflow} {job_id}: {script} needs {relative}, which its sparse checkout leaves out")

    def test_the_closure_follows_a_sys_path_insert(self) -> None:
        needed = {path.relative_to(ROOT).as_posix() for path in closure((ROOT / "scripts/ci/ci_alert.py").resolve())}
        self.assertIn("platforms/foundation-platform/orchestration/redaction/redact.py", needed)


if __name__ == "__main__":
    unittest.main()
