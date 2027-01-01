#!/usr/bin/env python3
"""One command that checks a branch before it is pushed, from what it changed since it left origin/main.

  verify_change.py            everything below, in order (the laptop's presubmit)
  verify_change.py generated  only the generated files (CI's docs job and the pre-push hook call this)

1. generated: every generator writes its files; a tracked file that changes is one the branch forgot to
   regenerate. The files are now rewritten in place: commit them. All of them run every time (about seven
   seconds), so no list maps a changed path to its generators.
2. checks: every repository-wide tool with its rules (lefthook.yml `checks`), the list CI runs.
3. clippy (scale-ledger S74): the crate the branch changes, one `cargo clippy -p`, with xtask's flags. The crate comes from the
   one change scope (scripts/ci/change_scope.py crates, which xtask asks in CI). A laptop lints one crate, with
   4 GB free (owner 2026-12-17); when the branch changes more than one, it lints none and the worker branch's
   CI lints them all, with their dependents.
4. tests: a changed test file, and the test_<name>.py of a changed <name>.py or .sh, beside it or in a tests/
   directory above it. CI's suite job runs every test.

What this prevents: thread 4's SSOT 1 change (2026-12-17) took three CI rounds of about 25 minutes, each
failing on something a local run would have caught: five generators found one at a time, clippy and the
tests only in CI.
"""

from __future__ import annotations

import ctypes
import os
import shutil
import subprocess
import sys
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]
PYTHON = sys.executable or "python3"
# Every generator of a committed file, and the uncommitted declared artifacts they read.
GENERATORS = (
    # The one reader of the dataset folders; every generator after it reads what it writes. Five small crates, built in
    # this worktree: in a target directory that worktrees share, cargo runs the reader another of them built.
    ["cargo", "run", "--quiet", "--locked", "--manifest-path", "platforms/foundation-platform/Cargo.toml", "-p", "dataset-folder",
     "--target-dir", "platforms/foundation-platform/target"],
    # PATH's bash: Windows looks in System32 first, where bash is WSL's and fails while WSL cannot start (2026-12-21).
    [shutil.which("bash") or "bash", "scripts/ci/generate-declared.sh"],
    # Not a writer: what generating cannot refuse by itself (a generated artifact git tracks, a bucket spelled outside
    # the naming registry, a table node writing its own name). Until 2026-12-18 a guard of its own (SSOT 26).
    [PYTHON, "scripts/catalog/declared_definitions.py", "check"],
    [PYTHON, "scripts/catalog/sync-technology-versions.py"],
    [PYTHON, "scripts/catalog/render-public-data-catalog.py"],
    [PYTHON, "scripts/catalog/render-pipeline-map.py"],
    [PYTHON, "scripts/catalog/render-data-contracts.py"],
    [PYTHON, "scripts/catalog/pipeline_graph.py"],
)
# xtask's clippy flags (tools/xtask/src/cargo_verify.rs clippy_command).
CLIPPY = ["clippy", "--locked", "--all-features", "--all-targets", "--", "-D", "warnings"]
CLIPPY_FREE_BYTES = 4 << 30


def run(command: list[str], env: dict[str, str] | None = None, cwd: Path = ROOT) -> bool:
    print(f"verify-change: $ {' '.join(command)}", flush=True)
    return subprocess.run(command, cwd=cwd, env=env, check=False).returncode == 0


def git(*args: str) -> str:
    return subprocess.run(["git", "-C", str(ROOT), *args], check=True, capture_output=True, text=True).stdout


def dirty() -> dict[str, bytes | None]:
    """Changed tracked files and new untracked ones (a generator can add a file: a new table's contract), with
    their bytes, so a file already being edited counts only when a generator changes it again."""
    paths = [line[3:] for line in git("status", "--porcelain", "--untracked-files=all").splitlines()]
    return {path: (ROOT / path).read_bytes() if (ROOT / path).is_file() else None for path in paths}


def generated() -> bool:
    before = dirty()
    failed = [" ".join(command[1:]) for command in GENERATORS if not run(command)]
    after = dirty()
    # A path dirty before and clean now was an uncommitted hand edit a generator overwrote: say so too.
    stale = sorted(path for path in before.keys() | after.keys() if before.get(path) != after.get(path, b"\0head")
                   or (path not in before and path in after))
    for path in stale:
        print(f"verify-change: regenerated, commit it: {path}")
    for name in failed:
        print(f"verify-change: generator failed: {name}")
    return not failed and not stale


def workspaces(changed: list[str], root: Path = ROOT) -> list[str]:
    """The Cargo workspaces (a Cargo.toml with [workspace]) holding a changed path, nearest first. A document (an
    area's AGENTS.md, a README) compiles into nothing, so it selects no Rust check."""
    found: set[str] = set()
    for path in changed:
        if path.endswith(".md"):
            continue
        for parent in PurePosixPath(path).parents:
            manifest = root / parent / "Cargo.toml"
            if manifest.is_file() and "[workspace]" in manifest.read_text(encoding="utf-8"):
                found.add(str(parent))
                break
    return sorted(found)


# The folders the tests import from: outside them a changed test stops at "No module named".
TEST_PATHS = (
    "platforms/foundation-platform/orchestration",
    "platforms/foundation-platform/orchestration/tests",
    "platforms/intelligence-platform/jobs/document_text",
)


def named_tests(changed: list[str], root: Path = ROOT) -> list[str]:
    """A changed test file, and test_<name>.py of a changed <name>.py or .sh beside it or in a tests/ directory
    above it. shortcut: a test named otherwise is CI's, which selects by what the test reads."""
    tests = set()
    for path in changed:
        pure = PurePosixPath(path)
        if pure.suffix not in {".py", ".sh"}:
            continue
        name = pure.name if pure.name.startswith("test_") else f"test_{pure.stem.replace('-', '_')}.py"
        homes = [pure.parent, *(parent / "tests" for parent in pure.parents)]
        tests |= {str(home / name) for home in homes if (root / home / name).is_file()}
    return sorted(tests)


def free_bytes() -> int | None:
    if os.name == "nt":
        class Status(ctypes.Structure):
            _fields_ = [("length", ctypes.c_ulong), ("load", ctypes.c_ulong)] + [
                (name, ctypes.c_ulonglong) for name in ("total", "avail", "page_total", "page_avail",
                                                        "virtual_total", "virtual_avail", "extended")
            ]

        status = Status(length=ctypes.sizeof(Status))
        return status.avail if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)) else None
    try:
        lines = Path("/proc/meminfo").read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    available = [line.split()[1] for line in lines if line.startswith("MemAvailable:")]
    return int(available[0]) * 1024 if available else None


def changed_crates(workspace: str, env: dict[str, str]) -> list[str]:
    out = subprocess.run([PYTHON, "scripts/ci/change_scope.py", "crates", "--workspace", workspace],
                         cwd=ROOT, env=env, check=True, capture_output=True, text=True).stdout
    return [line.split("\t", 1)[1] for line in out.splitlines() if line.startswith("changed\t")]


def clippy(crates: list[tuple[str, str]]) -> bool:
    """Lint the one changed crate; more than one is the worker branch CI's (owner 2026-12-17: one crate a laptop)."""
    if len(crates) > 1:
        print(f"verify-change: {len(crates)} crates changed; a laptop lints one, so the w/ push CI lints them")
        return True
    for workspace, crate in crates:
        free = free_bytes()
        if free is not None and free < CLIPPY_FREE_BYTES:
            print(f"verify-change: {free >> 20} MiB free, under 4 GiB: clippy of {crate} left to CI")
            return True
        return run(["cargo", CLIPPY[0], "-p", crate, *CLIPPY[1:]], cwd=ROOT / workspace)
    return True


def main(argv: list[str]) -> int:
    if argv == ["generated"]:
        return 0 if generated() else 1
    if argv:
        print(__doc__)
        return 2
    base = git("merge-base", "origin/main", "HEAD").strip()
    changed = git("diff", "--name-only", "--no-renames", f"{base}...HEAD").split()
    print(f"verify-change: {len(changed)} files changed since {base[:10]}")
    env = {**os.environ, "CHANGE_SCOPE_EVENT": "pull_request", "CHANGE_SCOPE_BASE": base, "CHANGE_SCOPE_HEAD": "HEAD"}
    results = {"generated": generated(), "checks": run([PYTHON, "scripts/ci/aqua.py", "exec", "--", "lefthook", "run", "checks"])}
    results["clippy"] = clippy([(w, c) for w in workspaces(changed) for c in changed_crates(w, env)])
    tests = named_tests(changed)
    if tests:
        # The caller's own path stays behind ours: the laptop's python may hold another DuckDB than production.
        env = {**os.environ, "PYTHONPATH": os.pathsep.join(
            [*(str(ROOT / path) for path in TEST_PATHS), *filter(None, [os.environ.get("PYTHONPATH")])])}
        results["tests"] = run([PYTHON, "-m", "pytest", "-q", "-p", "no:cacheprovider", *tests], env=env)
    for name, ok in results.items():
        print(f"verify-change: {'ok  ' if ok else 'FAIL'} {name}")
    return 0 if all(results.values()) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
