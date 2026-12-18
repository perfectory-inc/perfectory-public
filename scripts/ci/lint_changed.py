#!/usr/bin/env python3
"""ShellCheck, ruff and squawk over the shell files, Python files and foundation migrations a change
touches, judged by reviewdog file by file.

  lint_changed.py check       the files this change touches (a pull request, or a push read as one:
                              CHANGE_SCOPE_BASE...CHANGE_SCOPE_HEAD; elsewhere, HEAD since it left origin/main)
  lint_changed.py fix FILE... ruff's safe fixes in place (the pre-commit hook; never fails the commit)

Every finding goes to reviewdog (`-reporter=local -filter-mode=file -fail-level=any`, the diff of the
change): a file the change touches must be clean as a whole. The tree's findings were fixed on 2026-12-18
(32 ruff, 233 ShellCheck); what is left sits only in files due for deletion (the Spark tests, the retired
host's scripts) and in products/gongzzang/infra, so no list of old findings is kept. No pull-request
reporter: the verdict is this command's exit code (dev-tools table ③, coordinator 2026-12-18).

The incident this prevents: AGENTS.md polices "an exit code a pipe or a command substitution hides"
in prose, and review missed it more than once (2026-10-29: a photo check reported 200 from piped
output). ShellCheck's SC2312 (optional check `check-extra-masked-returns`, enabled in .shellcheckrc)
and ruff's PLW1510 (`subprocess.run` without `check`) are that rule as a tool.

squawk holds a new foundation migration to expand/contract (root ADR-0616 §2-5, .squawk.toml): the rollout
migrates while the previous release still runs and a rollback moves only the code back, so a migration that
drops, renames, retypes or newly requires something breaks the release that is running. The incident:
2026-10-14 #465 merged a drop migration; the deploy's migrate step failed after the API container was
recreated and the API stayed down about 30 minutes. A contract step that may drop says so on the statement:
`-- squawk-ignore <rule>` with the release whose code no longer reads it. Migrations are never edited after
they merge, so the rule holds the migrations after the last one applied before it (SQUAWK_AFTER): the
earlier ones keep their findings.

The tools are the releases aqua.yaml pins, installed and checked by aqua (scripts/ci/aqua.py). squawk
publishes no Windows arm64 asset and aqua.yaml pins it for Linux and macOS only, so on Windows migrations
are skipped with a notice unless --squawk names an executable; CI (Linux) judges.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

sys.path.insert(0, str(Path(__file__).resolve().parent))
import aqua  # noqa: E402
from change_scope import scope_env  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
SHELL_SUFFIXES = (".sh",)
# Semgrep rule fixtures: scripts that break a rule on purpose (ruff.toml excludes the same folder).
SHELL_FIXTURES = "tools/semgrep/rules/"
PYTHON_SUFFIXES = (".py",)
# The migrations the expand/contract rule covers: the foundation database's (the data host and AWS).
MIGRATIONS = "platforms/foundation-platform/migrations/"
# The version of the last migration from before the expand/contract rule (ADR-0616): squawk reads the later ones.
SQUAWK_AFTER = "20261119054701"
TOOLS = ("shellcheck", "ruff", "squawk")
# ShellCheck takes its files as arguments; a batch stays far under any command-line limit.
BATCH = 50

Diagnostic = dict  # one reviewdog rdjsonl line (reviewdog proto/rdf, Diagnostic)


def git(*arguments: str) -> str:
    return subprocess.run(["git", "-C", str(ROOT), *arguments], check=True, capture_output=True,
                          text=True, encoding="utf-8").stdout


def comparison() -> tuple[str, str] | None:
    """(base, head) of this change: the run's comparison, or HEAD since it left origin/main; None when neither.
    A run that names no base (the guard step on a push to main, the nightly) is HEAD against origin/main, which is
    itself: nothing to judge, the worker branch's push judged those lines."""
    event, base, head = scope_env()
    if event == "pull_request" and base and head:
        return base, head
    try:
        return git("merge-base", "origin/main", "HEAD").strip(), "HEAD"
    except subprocess.CalledProcessError:
        return None


def changed_paths(base: str, head: str) -> list[str]:
    """What the head adds since it left the base, existing at the head (three dots, as change_scope.py)."""
    names = git("diff", "--name-only", "-z", "--no-renames", "--diff-filter=d", f"{base}...{head}").split("\0")
    return sorted(filter(None, names))


def held_to_expand_contract(path: str) -> bool:
    """A foundation migration newer than the rule (its file name starts with its 14-digit version)."""
    return path.startswith(MIGRATIONS) and Path(path).name[:14] > SQUAWK_AFTER


def selected(paths: list[str]) -> dict[str, list[str]]:
    return {"shellcheck": [path for path in paths if path.endswith(SHELL_SUFFIXES) and not path.startswith(SHELL_FIXTURES)],
            "ruff": [path for path in paths if path.endswith(PYTHON_SUFFIXES)],
            "squawk": [path for path in paths if path.endswith(".sql") and held_to_expand_contract(path)]}


def diagnostic(tool: str, path: str, line: int, column: int, code: str, message: str) -> Diagnostic:
    return {"message": message, "location": {"path": path, "range": {"start": {"line": line, "column": column}}},
            "severity": "ERROR", "source": {"name": tool}, "code": {"value": code}}


def pinned(tool: str) -> Path | None:
    """The pinned executable for this platform (aqua.yaml), or None when the tool is not pinned here."""
    try:
        return aqua.tool_path(tool)
    except aqua.fetch_pinned.FetchError as error:
        raise SystemExit(f"FAIL lint: installing {tool}: {redact(str(error)).strip()}") from error


def batched(executable: Path, arguments: list[str], files: list[str], tool: str) -> list[str]:
    """Each batch's stdout. Exit 1 means "findings"; anything else is the tool itself failing."""
    outputs = []
    for start in range(0, len(files), BATCH):
        result = subprocess.run([str(executable), *arguments, *files[start:start + BATCH]], cwd=ROOT,
                                capture_output=True, text=True, encoding="utf-8", check=False)
        if result.returncode not in (0, 1):
            raise SystemExit(f"FAIL lint: {tool} exited {result.returncode}: {redact(result.stderr).strip()}")
        outputs.append(result.stdout)
    return outputs


def run_shellcheck(executable: Path, files: list[str]) -> list[Diagnostic]:
    return [diagnostic("shellcheck", comment["file"].replace("\\", "/"), comment["line"], comment["column"],
                       f"SC{comment['code']}", comment["message"])
            for out in batched(executable, ["--format=json1"], files, "shellcheck")
            for comment in json.loads(out)["comments"]]


def run_ruff(executable: Path, files: list[str]) -> list[Diagnostic]:
    # A file ruff cannot parse reports with no code.
    return [diagnostic("ruff", Path(item["filename"]).resolve().relative_to(ROOT).as_posix(), item["location"]["row"],
                       item["location"]["column"], item.get("code") or "syntax-error", item["message"])
            for out in batched(executable, ["check", "--no-cache", "--force-exclude", "--output-format=json"], files, "ruff")
            for item in json.loads(out)]


def run_squawk(executable: Path, files: list[str]) -> list[Diagnostic]:
    # squawk's json reporter counts lines from 0 (its reporter.rs snapshot); reviewdog's from 1.
    return [diagnostic("squawk", item["file"].replace("\\", "/"), item["line"] + 1, item["column"] + 1,
                       item["rule_name"], item["message"])
            for out in batched(executable, ["--config", ".squawk.toml", "--reporter", "json"], files, "squawk")
            for item in json.loads(out or "[]")]


def judge(diagnostics: list[Diagnostic], base: str, head: str, reviewdog: Path) -> int:
    """reviewdog's verdict on the files the change touches: its exit code, its report on stdout."""
    lines = "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in diagnostics)
    result = subprocess.run([str(reviewdog), "-f=rdjsonl", "-reporter=local", "-filter-mode=file", "-fail-level=any",
                             f"-diff=git diff --no-renames {base}...{head}"], cwd=ROOT, input=lines, text=True,
                            encoding="utf-8", check=False)
    return result.returncode


def fix(files: list[str]) -> int:
    """ruff's safe fixes on the given Python files, in place. A hook is advisory (root ADR-0005): what ruff
    cannot fix, or a tool it cannot fetch, is left for `check` and CI, so this always exits 0."""
    files = [path for path in files if path.endswith(PYTHON_SUFFIXES)]
    if not files:
        return 0
    try:
        executable = pinned("ruff")
    except SystemExit as error:
        print(f"lint fix: {error}", file=sys.stderr)
        return 0
    if executable is None:
        return 0
    subprocess.run([str(executable), "check", "--fix", "--no-cache", "--force-exclude", "--quiet", *files],
                   cwd=ROOT, check=False)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("command", choices=("check", "fix"))
    parser.add_argument("files", nargs="*", help="fix: the files to fix")
    for tool in (*TOOLS, "reviewdog"):
        parser.add_argument(f"--{tool}", type=Path, help="use this executable instead of the pinned one")
    arguments = parser.parse_args(argv)
    if arguments.command == "fix":
        return fix(arguments.files)
    compared = comparison()
    if compared is None:
        print("OK lint: no comparison (no origin/main), nothing to judge")
        return 0
    base, head = compared
    files = selected(changed_paths(base, head))
    runners = {"shellcheck": run_shellcheck, "ruff": run_ruff, "squawk": run_squawk}
    diagnostics: list[Diagnostic] = []
    for tool in TOOLS:
        if not files[tool]:
            continue
        executable = getattr(arguments, tool) or pinned(tool)
        if executable is None:
            # CI is the authority: there a missing tool is a failure, not a notice.
            if os.environ.get("GITHUB_ACTIONS") == "true":
                raise SystemExit(f"FAIL lint: {tool} is not pinned for this platform; pass --{tool}")
            print(f"lint: {tool} is not pinned for this platform; {len(files[tool])} file(s) not checked here, CI checks them")
            files[tool] = []
            continue
        diagnostics += runners[tool](executable, files[tool])
    checked = f"{len(files['shellcheck'])} shell, {len(files['ruff'])} Python and {len(files['squawk'])} migration file(s)"
    if diagnostics:
        reviewdog = arguments.reviewdog or pinned("reviewdog")
        if judge(diagnostics, base, head, reviewdog) != 0:
            print("FAIL lint: a file this change touches has the finding above. Fix it, or silence that line with its reason "
                  "(`# shellcheck disable=SCnnnn` / `# noqa: CODE` / `-- squawk-ignore <rule>` on a migration's "
                  "contract step, root ADR-0616 §2-5).", file=sys.stderr)
            return 1
    print(f"OK lint: {checked}, each file whole")
    return 0


if __name__ == "__main__":
    sys.exit(main())
