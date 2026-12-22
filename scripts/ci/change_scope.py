#!/usr/bin/env python3
"""Decide whether a pull-request workflow does its work, from the changed paths.

`tools/ci/change-scope.json` is the one place an area's inputs are written. Every
scoped workflow starts on every pull request; its `scope` job runs `select`, and the
other jobs run only when the answer is `true`. The workflow's verdict is its jobs' own.
`check` refuses a workflow that is in neither list, a scoped workflow that keeps a
`paths:` filter or skips the shared scope job, and an input glob that names nothing.
"""

from __future__ import annotations

import argparse
import ast
import json
import os
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath
from typing import Iterable

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "catalog"))
import declared_definitions  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = "tools/ci/change-scope.json"
# The monorepo's areas: each must be watched by a scoped workflow or owned by an unscoped one.
AREAS = "tools/areas.contract.json"
SELECTOR = "scripts/ci/change_scope.py"
WORKFLOWS = ".github/workflows"
# A change to how scope is decided can change every decision.
RUN_ALL = frozenset({CONTRACT, SELECTOR})
# A manual run and the nightly schedule run everything: the safety net under every narrowed run.
ALWAYS_RUN_EVENTS = frozenset({"workflow_dispatch", "schedule"})
# The events that narrow (a push is read as one through `presubmit`); a scoped workflow that takes a pull request also
# keeps a schedule (checked).
NARROWED_EVENTS = frozenset({"pull_request"})
# A push to a worker branch is the presubmit (owner 2026-12-17, the CI middle option): it narrows like a pull request,
# against the commit where it left main. There is no pull request and no merge queue; main is checked after each push,
# narrowed the same way against the commit the push moved it from (MAIN_REF, owner 2026-12-17 B: no required checks,
# main checked on push), and in full every night.
PRESUBMIT_REF = "refs/heads/w/"
MAIN_REF = "refs/heads/main"
# The job whose `required/<area>` context the launch gate requires (tools/github/main-launch-gate.json).
REQUIRED_JOB = "required"
# The verification tool every area CI runs lives outside every area.
XTASK_RUN = re.compile(r"cargo\s+.*xtask\s+(verify|integration)")
# xtask installs an area's Debian packages through scripts/ci/apt-install.sh (tools/xtask/src/process.rs).
XTASK_INPUTS = ("tools/xtask/**", ".cargo/config.toml", "rust-toolchain.toml", "scripts/ci/apt-install.sh")
# Repository files a workflow names in its steps are its inputs without being listed.
NAMED_FILE = re.compile(r"(?<![\w./-])((?:[\w.-]+/)+[\w.-]+\.(?:sh|py|json|toml|yml|yaml))\b")
# A name written from the checkout root counts like a bare one. 2026-11-19, #1510 changed
# scripts/ci/apt-install.sh; three workflows run it as "$GITHUB_WORKSPACE/scripts/ci/apt-install.sh"
# and none of them took it as an input (the name was read as GITHUB_WORKSPACE/scripts/...).
CHECKOUT_ROOT = re.compile(r"\$GITHUB_WORKSPACE/|\$\{GITHUB_WORKSPACE\}/|\$\{\{ ?github\.workspace ?\}\}/")
# A local action a step uses (`uses: ./.github/actions/rust-setup`) is read through its action.yml.
LOCAL_ACTION = re.compile(r"^\s*(?:-\s+)?uses:\s*\./([\w./-]+?)/?\s*(?:#.*)?$", re.MULTILINE)
SCOPE_IF = "${{ needs.scope.outputs.affected == 'true' }}"
# A scope job that outputs `skipped` (the jobs it found with no work) gates each job on it too.
SKIPPED_OUTPUT = "skipped: ${{ steps.jobs.outputs.skipped }}"
# aws-apply applies only a commit whose release is whole: every file the AWS plan takes (but its own workflow) is a release
# input, or a change to it alone waits for the next release (coordinator 2026-12-18).
PLANNED, RELEASED = "aws-plan.yml", "foundation-release-build.yml"


def job_if(job: str) -> str:
    return f"${{{{ needs.scope.outputs.affected == 'true' && !contains(fromJSON(needs.scope.outputs.skipped), '{job}') }}}}"


def glob_regex(glob: str) -> re.Pattern[str]:
    """GitHub `paths` glob semantics for the forms in use: `**`, `*`, literal."""
    out, i = [], 0
    while i < len(glob):
        if glob.startswith("**/", i):
            out.append("(?:.*/)?")
            i += 3
        elif glob.startswith("**", i):
            out.append(".*")
            i += 2
        elif glob[i] == "*":
            out.append("[^/]*")
            i += 1
        else:
            out.append(re.escape(glob[i]))
            i += 1
    return re.compile("".join(out) + r"\Z")


def load_contract(root: Path = ROOT) -> dict:
    return expand_references(json.loads((root / CONTRACT).read_text(encoding="utf-8")))


def postsubmit_jobs(contract: dict, workflow: str) -> frozenset[str]:
    """The jobs of `workflow` a worker-branch push leaves to the push to main (`{"*"}`: the whole workflow); the
    contract's `postsubmit` list (owner: a worker branch runs the fast checks)."""
    return frozenset(contract.get("postsubmit", {}).get(workflow, []))


def job_paths(contract: dict, workflow: str) -> dict[str, list[str]]:
    """Which changed path calls for which job of `workflow`: the contract's `jobs` globs (SSOT 34)."""
    return {job: globs for job, globs in contract.get("jobs", {}).get(workflow, {}).items() if not job.startswith("$")}


def expand_references(contract: dict) -> dict:
    """A `paths` item `@<name>` stands for every path of the workflow or guard `<name>`, so
    two entries that read the same tree write it once. One level: the named entry lists paths."""
    entries = dict(contract.get("workflows", {}))
    entries.update({g["name"]: g for g in contract.get("guards", {}).get("run", []) if "name" in g})
    own = {name: list(entry.get("paths", [])) for name, entry in entries.items()}
    for name, entry in entries.items():
        paths = []
        for item in own[name]:
            target = [item] if not item.startswith("@") else own.get(item[1:])
            if target is None or (item.startswith("@") and any(t.startswith("@") for t in target)):
                raise ValueError(f"{CONTRACT}: {name} names `{item}`, which is no workflow or guard listing plain paths")
            paths += [t for t in target if t not in paths]
        if "paths" in entry:
            entry["paths"] = paths
    return contract


def named_files(root: Path, text: str, working_directory: str) -> set[str]:
    found = set()
    for literal in NAMED_FILE.findall(CHECKOUT_ROOT.sub("", text)):
        for candidate in (literal, f"{working_directory}/{literal}" if working_directory else literal):
            path = PurePosixPath(candidate).as_posix()
            if ".." not in PurePosixPath(path).parts and (root / path).is_file():
                found.add(path)
    return found


def default_working_directory(text: str) -> str:
    match = re.search(r"^defaults:\n  run:\n    working-directory: (\S+)$", text, re.MULTILINE)
    return match.group(1) if match else ""


def workflow_inputs(root: Path, workflow: str, globs: Iterable[str]) -> tuple[list[re.Pattern[str]], set[str]]:
    path = f"{WORKFLOWS}/{workflow}"
    text = (root / path).read_text(encoding="utf-8")
    exact = {path} | named_files(root, text, default_working_directory(text))
    exact |= {f"{d}/{name}" for d in LOCAL_ACTION.findall(text) for name in ("action.yml", "action.yaml")
              if (root / d / name).is_file()}
    return [glob_regex(g) for g in globs], exact


def matches(path: str, inputs: tuple[list[re.Pattern[str]], set[str]]) -> bool:
    patterns, exact = inputs
    return path in exact or any(p.match(path) for p in patterns)


def claimed(contract: dict, path: str, root: Path = ROOT) -> bool:
    """Whether some workflow is known to answer for this path: a scoped workflow
    takes it as an input, or an unscoped workflow (which always runs) owns it."""
    for workflow, entry in contract["workflows"].items():
        if matches(path, workflow_inputs(root, workflow, entry["paths"])):
            return True
    for workflow, entry in contract["unscoped"].items():
        if path == f"{WORKFLOWS}/{workflow}" or any(glob_regex(g).match(path) for g in entry["owns"]):
            return True
    return False


def decide(
    contract: dict, workflow: str, event: str, changed: set[str] | None, root: Path = ROOT
) -> tuple[bool, str]:
    entry = contract["workflows"].get(workflow)
    if entry is None:
        raise ValueError(f"{workflow} is not a scoped workflow in {CONTRACT}")
    if event in ALWAYS_RUN_EVENTS:
        return True, f"{event} runs everything"
    if changed is None:
        return True, "changed paths unavailable"
    if changed & RUN_ALL:
        return True, "the scope definition changed"
    inputs = workflow_inputs(root, workflow, entry["paths"])
    for path in sorted(changed):
        if matches(path, inputs):
            return True, f"input changed: {path}"
    # A path no workflow answers for may be read by anything: run everything.
    for path in sorted(changed):
        if not claimed(contract, path, root):
            return True, f"no area claims {path}"
    return False, f"none of {len(changed)} changed paths is an input"


def presubmit(event: str, base: str, head: str, ref: str, root: Path = ROOT) -> tuple[str, str]:
    """(event, base) as every selector compares: a push to a worker branch (`PRESUBMIT_REF`) is a pull request
    based on its merge base with main, a push to main (`MAIN_REF`) one based on the commit it moved main from (its
    `before`), and the launch gate's merge-queue run one based on the main it builds on (it is that push, before it
    happens); any other event is as given. No merge base, or no `before`: a push with no base, which runs
    everything."""
    if event == "merge_group":
        return ("pull_request", base) if base and set(base) != {"0"} else ("push", "")
    if event == "push" and ref == MAIN_REF:
        return ("pull_request", base) if base and set(base) != {"0"} else (event, "")
    if event != "push" or not ref.startswith(PRESUBMIT_REF):
        return event, base
    command = ["git", "-C", str(root), "merge-base", "origin/main", head or "HEAD"]
    try:
        fork = subprocess.run(command, check=True, capture_output=True, text=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"change-scope: no merge base with origin/main, running everything: {error}", file=sys.stderr)
        return event, ""
    return ("pull_request", fork) if fork else (event, "")


def scope_env(root: Path = ROOT) -> tuple[str, str, str]:
    """(event, base, head) of this run: CHANGE_SCOPE_EVENT, CHANGE_SCOPE_BASE and CHANGE_SCOPE_HEAD read through
    `presubmit`. Every selector reads its comparison here. A new branch's push names no `before` (all zeros): no base."""
    head = os.environ.get("CHANGE_SCOPE_HEAD", "")
    event, base = presubmit(
        os.environ.get("CHANGE_SCOPE_EVENT", ""), os.environ.get("CHANGE_SCOPE_BASE", ""), head,
        os.environ.get("GITHUB_REF", ""), root,
    )
    return event, "" if set(base) == {"0"} else base, head


def git_changed_paths(root: Path, base: str, head: str) -> set[str] | None:
    if not base or not head or set(base) == {"0"}:
        return None
    # Three dots: what the head adds since it left the base, not what the base
    # gained meanwhile. Equal to two dots when the base is an ancestor (a push).
    command = ["git", "-C", str(root), "diff", "--name-only", "-z", "--no-renames", f"{base}...{head}"]
    try:
        out = subprocess.run(command, check=True, capture_output=True).stdout
    except (OSError, subprocess.CalledProcessError) as error:
        print(f"change-scope: git comparison unavailable, running everything: {error}", file=sys.stderr)
        return None
    # A definition change is a change of every artifact it generates.
    return declared_definitions.with_generated(os.fsdecode(p) for p in out.split(b"\0") if p)


# --- check: the contract and the workflows agree -------------------------------------------------


def _jobs(text: str) -> dict[str, str]:
    """Job id -> its block, for the canonical two-space `jobs:` dialect the policy guard admits."""
    body = text.split("\njobs:\n", 1)[1] if "\njobs:\n" in text else ""
    jobs, current = {}, None
    for line in body.splitlines():
        if line and not line.startswith(" "):
            break
        match = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if match:
            current = match.group(1)
            jobs[current] = ""
        elif current:
            jobs[current] += line + "\n"
    return jobs


def _triggers_pull_request(text: str) -> bool:
    return re.search(r"^  pull_request:\s*$", text, re.MULTILINE) is not None


def _push_branches(text: str) -> list[str] | None:
    """The branches a workflow's `push:` trigger names; None without one, `["**"]` when it names none (every branch)."""
    on_block = text.split("\njobs:\n", 1)[0]
    if not re.search(r"^  push:", on_block, re.MULTILINE):
        return None
    listed = re.search(r"^  push:\s*\n    branches: \[([^\]]*)\]", on_block, re.MULTILINE)
    return [b.strip().strip("'\"") for b in listed.group(1).split(",") if b.strip()] if listed else ["**"]


def check_postsubmit(workflow: str, text: str, jobs: frozenset[str]) -> list[str]:
    """A workflow listed whole in `postsubmit` runs on a push to main only; any other that runs on push runs on a
    worker branch too (its presubmit), and its listed jobs are jobs it has."""
    branches = _push_branches(text)
    if jobs == {"*"}:
        if branches != ["main"]:
            return [f"{workflow}: listed whole in postsubmit, so its `push:` runs on `branches: [main]` only"]
        return []
    errors = []
    if branches is not None and not {"w/**", "**"} & set(branches):
        errors.append(f"{workflow}: runs on push but not on `w/**`; a workflow only main runs is listed `[\"*\"]` in postsubmit")
    have = _jobs(text)
    for job in sorted(jobs):
        if job not in have:
            errors.append(f"{workflow}: postsubmit names `{job}`, which is no job of the workflow" + (" (`*` stands alone)" if job == "*" else ""))
    return errors


def check_workflow(workflow: str, text: str) -> list[str]:
    errors = []
    on_block = text.split("\njobs:\n", 1)[0]
    # A pull request narrows; the nightly full run is what still sees an input no
    # contract declares.
    if re.search(r"^  pull_request:", on_block, re.MULTILINE) and not re.search(r"^  schedule:", on_block, re.MULTILINE):
        errors.append(f"{workflow}: a scoped workflow a pull request narrows keeps a `schedule:` full run")
    if re.search(r"^\s+paths(-ignore)?:", on_block, re.MULTILINE):
        errors.append(f"{workflow}: a scoped workflow keeps no `paths:` filter; its inputs live in {CONTRACT}")
    jobs = _jobs(text)
    scope = jobs.get("scope", "")
    if f"run: python3 {SELECTOR} select --workflow {workflow}\n" not in scope or "affected: ${{ steps.select.outputs.affected }}" not in scope:
        errors.append(f"{workflow}: job `scope` must run `python3 {SELECTOR} select --workflow {workflow}` and output `affected`")
    lists_skipped = SKIPPED_OUTPUT in scope
    for job, block in jobs.items():
        if job == "scope":
            continue
        needs = re.search(r"^    needs: \[([^\]]*)\]", block, re.MULTILINE)
        if job == REQUIRED_JOB:
            # The launch gate's one context: it waits for every job, skipped ones too, and always reports.
            if not needs or {n.strip() for n in needs.group(1).split(",")} != set(jobs) - {REQUIRED_JOB}:
                errors.append(f"{workflow}: job `{REQUIRED_JOB}` must need every other job")
            if "    if: ${{ always() }}\n" not in block:
                errors.append(f"{workflow}: job `{REQUIRED_JOB}` must run `if: ${{{{ always() }}}}`")
            continue
        if not needs or "scope" not in [n.strip() for n in needs.group(1).split(",")]:
            errors.append(f"{workflow}: job `{job}` must need `scope`")
        expected = job_if(job) if lists_skipped else SCOPE_IF
        if f"    if: {expected}\n" not in block:
            errors.append(f"{workflow}: job `{job}` must run only `if: {expected}`")
    return errors


def check(root: Path = ROOT, tracked: Iterable[str] | None = None) -> list[str]:
    contract = load_contract(root)
    errors: list[str] = []
    scoped, unscoped = contract.get("workflows", {}), contract.get("unscoped", {})
    if tracked is None:
        tracked = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
        ).stdout.decode().split("\0")
        # A generated artifact is a file of every checkout without being tracked.
        tracked += list(declared_definitions.GENERATED)
    tracked = [t for t in tracked if t]
    for workflow in sorted(set(scoped) & set(unscoped)):
        errors.append(f"{workflow}: both scoped and unscoped")
    for workflow, entry in sorted(unscoped.items()):
        if not str(entry.get("reason", "")).strip():
            errors.append(f"{workflow}: an unscoped workflow states why")
        for glob in entry.get("owns", []):
            if not any(glob_regex(glob).match(t) for t in tracked):
                errors.append(f"{workflow}: owned glob `{glob}` names no tracked file (stale)")
    claimed_globs = {glob for entry in scoped.values() for glob in entry.get("paths", [])} | {
        glob for entry in unscoped.values() for glob in entry.get("owns", [])}
    for area in json.loads((root / AREAS).read_text(encoding="utf-8"))["areas"]:
        if f"{area['dir']}/**" not in claimed_globs:
            errors.append(f"no workflow watches or owns area {area['dir']}/**")
    crates = contract.get("crates", {})
    for key, prefix in (("run_all", ""), ("run_all_in_workspace", "**/")):
        globs = crates.get(key)
        if not isinstance(globs, list) or not globs:
            errors.append(f"crates.{key} must be a non-empty list")
            continue
        for glob in globs:
            if not any(glob_regex(prefix + glob).match(t) for t in tracked):
                errors.append(f"crates.{key}: `{glob}` names no tracked file (stale)")
    tracked_dirs = {str(p) for t in tracked for p in PurePosixPath(t).parents if str(p) != "."}
    for member, paths in sorted(crates.get("reads", {}).items()):
        if member.startswith("$"):
            continue
        if not isinstance(paths, list) or not paths:
            errors.append(f"crates.reads.{member} must be a non-empty list of paths")
            continue
        for path in paths:
            if path not in tracked and path not in tracked_dirs:
                errors.append(f"crates.reads.{member}: `{path}` names no file or directory of the checkout (stale)")
    postsubmit = contract.get("postsubmit", {})
    for workflow, jobs in sorted(postsubmit.items()):
        if workflow.startswith("$"):
            continue
        if workflow not in scoped:
            errors.append(f"{workflow}: listed in postsubmit but no scoped workflow")
        if not isinstance(jobs, list) or not jobs or len(jobs) != len(set(jobs)):
            errors.append(f"{workflow}: postsubmit lists a non-empty, duplicate-free list of job ids or [\"*\"]")
    for workflow in sorted(contract.get("jobs", {})):
        if workflow not in scoped:
            errors.append(f"{workflow}: listed in jobs but no scoped workflow")
            continue
        inputs = workflow_inputs(root, workflow, scoped[workflow].get("paths") or [])
        for job, globs in sorted(job_paths(contract, workflow).items()):
            if not isinstance(globs, list) or not globs or len(globs) != len(set(globs)):
                errors.append(f"{workflow}: jobs.{job} lists a non-empty, duplicate-free set of globs")
                continue
            for glob in globs:
                reached = [t for t in tracked if glob_regex(glob).match(t)]
                if not reached:
                    errors.append(f"{workflow}: jobs.{job} glob `{glob}` names no tracked file (stale)")
                # A job input the workflow does not take never starts the workflow: an untested change.
                for path in [t for t in reached if not matches(t, inputs)][:3]:
                    errors.append(f"{workflow}: jobs.{job} reaches `{path}`, which is no input of the workflow")
    if PLANNED in scoped and RELEASED in scoped:
        planned = workflow_inputs(root, PLANNED, scoped[PLANNED]["paths"])
        released = workflow_inputs(root, RELEASED, scoped[RELEASED]["paths"])
        for path in [t for t in tracked if t != f"{WORKFLOWS}/{PLANNED}" and matches(t, planned) and not matches(t, released)]:
            errors.append(f"{RELEASED}: `{path}` is an input of {PLANNED}, so it is applied, but no release input: it would wait for the next release")
    for name in sorted(set(scoped) | set(unscoped)):
        if not (root / WORKFLOWS / name).is_file():
            errors.append(f"{name}: listed in {CONTRACT} but no such workflow")
    for path in sorted((root / WORKFLOWS).glob("*.y*ml")):
        text = path.read_text(encoding="utf-8")
        if _triggers_pull_request(text) and path.name not in scoped and path.name not in unscoped:
            errors.append(
                f"{path.name}: a pull-request workflow must be scoped in {CONTRACT} (or listed as unscoped with a reason)"
            )
    for workflow, entry in sorted(scoped.items()):
        globs = entry.get("paths") or []
        if not globs or len(globs) != len(set(globs)):
            errors.append(f"{workflow}: paths must be non-empty and duplicate-free")
        for glob in globs:
            pattern = glob_regex(glob)
            if not any(pattern.match(t) for t in tracked):
                errors.append(f"{workflow}: input `{glob}` names no tracked file (stale)")
        if not (root / WORKFLOWS / workflow).is_file():
            continue
        text = (root / WORKFLOWS / workflow).read_text(encoding="utf-8")
        errors += check_workflow(workflow, text)
        errors += check_postsubmit(workflow, text, postsubmit_jobs(contract, workflow))
        if XTASK_RUN.search(text):
            for required in XTASK_INPUTS:
                if required not in globs:
                    errors.append(
                        f"{workflow}: runs `cargo xtask verify|integration` but does not take `{required}` as an input"
                    )
        errors += unlisted_reads(root, workflow, globs, tracked)
    return errors


# --- what an area's sources read must be an input ------------------------------------------------

SOURCE_SUFFIXES = (".rs", ".ts", ".tsx", ".js", ".mjs", ".cjs", ".py", ".sh")
# A quoted relative path: what include_str!/read_to_string/readFileSync/open receive.
QUOTED_PATH = re.compile(r"""["'`]((?:\.\.?/)*[\w@.-]+(?:/[\w@.-]+)+/?)["'`]""")
# A quoted bare file name, joined onto a directory the same source names (`resolve(docs, "a.json")`).
QUOTED_NAME = re.compile(r"""["'`]([\w@.-]+\.[A-Za-z0-9]+)["'`]""")
COMMENT = re.compile(r"^\s*(//|/\*|\*|#)")
# Areas are the scanned trees. tools/xtask names every area because it dispatches
# them; a change to it already reruns every workflow that runs it.
AREA_PREFIXES = ("platforms/", "products/", "consoles/")


def _resolve(base: PurePosixPath, literal: str) -> str | None:
    """The repository-relative path `literal` names from `base`, if it stays inside the repository."""
    parts: list[str] = list(base.parts)
    for part in PurePosixPath(literal).parts:
        if part == "..":
            if not parts:
                return None
            parts.pop()
        elif part != ".":
            parts.append(part)
    return "/".join(parts) if parts else None


def source_reads(
    source: str, text: str, tracked: set[str], tracked_dirs: set[str], package_dir: str | None = None
) -> set[str]:
    """Repository paths (files, or directories nothing narrower explains) a source names in quotes.

    A quoted path is resolved from the repository root, the area root and the source's
    own directory (and, given one, its package directory: `migrate!` and `CARGO_MANIFEST_DIR` paths
    start there); the first resolution that is tracked counts. A directory is
    narrowed by the bare file names and relative paths the same source joins onto it.
    Comment lines are ignored.
    """
    code = "\n".join(line for line in text.splitlines() if not COMMENT.match(line))
    area = PurePosixPath(*PurePosixPath(source).parts[:2])
    bases = (PurePosixPath(), area, PurePosixPath(source).parent)
    if package_dir is not None:
        bases += (PurePosixPath(package_dir),)
    files: set[str] = set()
    dirs: set[str] = set()
    for literal in set(QUOTED_PATH.findall(code)):
        for base in bases:
            path = _resolve(base, literal.rstrip("/"))
            if path in tracked:
                files.add(path)
                break
            if path in tracked_dirs:
                dirs.add(path)
                break
    names = set(QUOTED_NAME.findall(code)) | set(QUOTED_PATH.findall(code))
    reads = set(files)
    for directory in dirs:
        joined = {_resolve(PurePosixPath(directory), name) for name in names} & tracked
        reads |= joined if joined else {directory}
    if source.endswith(".py"):
        reads |= computed_reads(source, text, tracked, tracked_dirs)
    return reads


# --- paths a Python source computes from its own file ------------------------------------------
#
# A test that builds a path from `Path(__file__)` (`.parents[N]`, `.parent`, `/ "segment"`) and reads it,
# globs it or walks it names no quoted path the patterns above resolve. Twice it kept a change from the
# test that reads it: #2361 changed contracts/hub-*-source-objects.json, which
# test_apartment_price_contract.py globs from `SPARK.parent / "contracts"`; #2395 changed
# probes/measure.py, which test_snapshot_readers_are_pinned.py reads through `os.walk(PLATFORM)`. Both
# passed the queue and broke main (W136, 2026-12-15). So the module's own path expressions are evaluated:
# a file it builds is read, a directory it globs reads what the pattern matches, one it walks reads all of
# it, and a scan of a path derived from `__file__` that cannot be evaluated reads the whole area.
PATH_TYPES = {"Path", "PurePath", "PurePosixPath"}
PASS_THROUGH = {"resolve", "absolute", "expanduser"}
WALKS = {"iterdir"}
WALK_FUNCTIONS = {("os", "walk"), ("os", "scandir"), ("os", "listdir")}


def _derived_path(node, env: dict, here: PurePosixPath):
    """The repository-relative path `node` evaluates to, or None."""
    if isinstance(node, ast.Name):
        return here if node.id == "__file__" else env.get(node.id)
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return None
    if isinstance(node, ast.Attribute) and node.attr == "parent":
        base = _derived_path(node.value, env, here)
        return base.parent if base is not None and base.parts else None
    if isinstance(node, ast.Subscript) and isinstance(node.value, ast.Attribute) and node.value.attr == "parents":
        base = _derived_path(node.value.value, env, here)
        index = node.slice
        if base is not None and isinstance(index, ast.Constant) and isinstance(index.value, int):
            return base.parents[index.value] if index.value < len(base.parents) - 1 else None
        return None
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Div):
        base = _derived_path(node.left, env, here)
        right = node.right
        if base is not None and isinstance(right, ast.Constant) and isinstance(right.value, str):
            joined = _resolve(base, right.value)
            return PurePosixPath(joined) if joined else None
        return None
    if isinstance(node, ast.Call):
        func = node.func
        named = func.id if isinstance(func, ast.Name) else func.attr if isinstance(func, ast.Attribute) else None
        if named in PATH_TYPES | {"str", "fspath"} and len(node.args) == 1:
            return _derived_path(node.args[0], env, here)
        if isinstance(func, ast.Attribute) and func.attr in PASS_THROUGH and not node.args:
            return _derived_path(func.value, env, here)
        if isinstance(func, ast.Attribute) and isinstance(func.value, ast.Attribute) and func.value.attr == "path":
            if func.attr in ("abspath", "realpath") and len(node.args) == 1:
                return _derived_path(node.args[0], env, here)
            if func.attr == "dirname" and len(node.args) == 1:
                base = _derived_path(node.args[0], env, here)
                return base.parent if base is not None and base.parts else None
            if func.attr == "join" and node.args:
                base = _derived_path(node.args[0], env, here)
                for part in node.args[1:]:
                    if base is None or not (isinstance(part, ast.Constant) and isinstance(part.value, str)):
                        return None
                    joined = _resolve(base, part.value)
                    base = PurePosixPath(joined) if joined else None
                return base
    return None


def _names_file(node, tainted: set[str]) -> bool:
    return any(isinstance(n, ast.Name) and (n.id == "__file__" or n.id in tainted) for n in ast.walk(node))


def computed_reads(source: str, text: str, tracked: set[str], tracked_dirs: set[str]) -> set[str]:
    """What a Python source reads through paths it computes from its own file (above): tracked files, and
    directories it walks."""
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError):
        return set()
    here = PurePosixPath(source)
    assigned = [(node.targets[0].id, node.value) for node in ast.walk(tree)
                if isinstance(node, ast.Assign) and len(node.targets) == 1 and isinstance(node.targets[0], ast.Name)]
    assigned += [(node.target.id, node.value) for node in ast.walk(tree)
                 if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name) and node.value is not None]
    # A parameter's default is what a helper reads when its caller passes nothing (W136, 2026-12-16): the AWS tests read
    # the stack through aws_stack.stack(directory=STACK), which globs its *.tf; #2491 changed infra/aws/nat.tf and
    # test_aws_egress, which reads nat.tf that way, was not selected, so main went red.
    for node in ast.walk(tree):
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            positional = node.args.posonlyargs + node.args.args
            defaulted = list(zip(positional[len(positional) - len(node.args.defaults):], node.args.defaults, strict=True))
            defaulted += [(arg, default) for arg, default in zip(node.args.kwonlyargs, node.args.kw_defaults, strict=True) if default is not None]
            assigned += [(arg.arg, default) for arg, default in defaulted]
    env: dict[str, PurePosixPath] = {}
    tainted: set[str] = set()
    for _ in range(3):  # a name may be assigned from one assigned later in the file
        for name, value in assigned:
            path = _derived_path(value, env, here)
            if path is not None:
                env[name] = path
            if _names_file(value, tainted):
                tainted.add(name)
    area = "/".join(here.parts[:2]) if source.startswith(AREA_PREFIXES) else None
    reads: set[str] = set()

    def scanned(receiver, pattern: str | None, deep: bool) -> None:
        directory = _derived_path(receiver, env, here)
        if directory is None:
            # A part it cannot evaluate (an f-string, a variable): what it scans is under the deepest base it can.
            base = receiver
            while directory is None and isinstance(base, ast.BinOp) and isinstance(base.op, ast.Div):
                base = base.left
                directory = _derived_path(base, env, here)
            pattern, deep = None, True
        if directory is None or str(directory) not in tracked_dirs:
            if _names_file(receiver, tainted) and area:
                reads.add(area)
            return
        prefix = f"{directory}/"
        if pattern is None:
            reads.add(str(directory))
            return
        match = glob_regex(("**/" if deep else "") + pattern)
        reads.update(path for path in tracked if path.startswith(prefix) and match.match(path[len(prefix):]))

    for node in ast.walk(tree):
        if isinstance(node, ast.Call):
            func = node.func
            first = node.args[0] if node.args else None
            literal = first.value if isinstance(first, ast.Constant) and isinstance(first.value, str) else None
            if isinstance(func, ast.Attribute) and func.attr in ("glob", "rglob"):
                if literal is not None:
                    scanned(func.value, literal, func.attr == "rglob")
                elif _names_file(func.value, tainted):
                    scanned(func.value, None, True)
                continue
            if isinstance(func, ast.Attribute) and func.attr in WALKS and not node.args:
                scanned(func.value, None, True)
                continue
            if (isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name)
                    and (func.value.id, func.attr) in WALK_FUNCTIONS and first is not None):
                scanned(first, None, True)
                continue
        if isinstance(node, (ast.BinOp, ast.Call, ast.Attribute, ast.Subscript)):
            path = _derived_path(node, env, here)
            if path is not None and str(path) in tracked:
                reads.add(str(path))
    return reads


# The directory a test or script runs from is its package's: `cargo test` starts each test there, and
# an npm script starts in the directory of its package.json.
PACKAGE_MANIFESTS = ("Cargo.toml", "package.json", "pyproject.toml")


def package_dir(source: str, tracked: set[str]) -> str | None:
    """The nearest directory above `source` that holds a package manifest."""
    for parent in PurePosixPath(source).parents:
        if str(parent) != "." and any(f"{parent}/{manifest}" in tracked for manifest in PACKAGE_MANIFESTS):
            return str(parent)
    return None


def unlisted_reads(root: Path, workflow: str, globs: list[str], tracked: list[str]) -> list[str]:
    """Every repository path an area's sources read must be one of the workflow's inputs.

    A quoted path is also resolved from the source's package directory. 2026-11-11: a gongzzang test
    opened `../../../../platforms/foundation-platform` (from its crate) joined with
    `crates/foundation-shared-kernel/src/media.rs`; resolved from the source's own directory that
    named nothing, the file was no input of gongzzang-ci.yml, #1302 changed it without running that
    test, and every later queue entry that ran it failed (8 != 6) until #1342.
    """
    inputs = workflow_inputs(root, workflow, globs)
    tracked_set = set(tracked)
    tracked_dirs = {p for t in tracked for p in map(str, PurePosixPath(t).parents) if p != "."}
    roots = [
        g[: -len("/**")]
        for g in globs
        if g.endswith("/**") and "*" not in g[: -len("/**")] and g.startswith(AREA_PREFIXES)
    ]
    errors: set[str] = set()
    for source in tracked:
        if not source.endswith(SOURCE_SUFFIXES) or not any(source.startswith(r + "/") for r in roots):
            continue
        try:
            text = (root / source).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        for path in source_reads(source, text, tracked_set, tracked_dirs, package_dir(source, tracked_set)):
            probe = path if path in tracked_set else f"{path}/x"
            if not matches(probe, inputs):
                errors.add(f"{workflow}: {source} reads `{path}`, which is not an input; add it to `paths`")
    return sorted(errors)


# --- crates: which workspace crates a pull request affects ------------------------

# A pull request (and a push, read as one through `presubmit`) narrows to crates. The nightly run and
# a manual run verify every crate.
CRATE_SELECT_EVENTS = NARROWED_EVENTS


def workspace_members(root: Path, workspace: str) -> dict[str, tuple[str, set[str]]]:
    """Member name -> (its directory from the repository root, the members it depends on).

    `--no-deps` reads the manifests only: no lockfile resolution, no network. Every kind of
    dependency counts (normal, build, dev): a dev-dependency's change can fail the dependent's tests.
    """
    manifest = root / workspace / "Cargo.toml"
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps", "--manifest-path", str(manifest)],
        check=True,
        capture_output=True,
    ).stdout
    packages = json.loads(out.decode("utf-8"))["packages"]
    names = {package["name"] for package in packages}
    members: dict[str, tuple[str, set[str]]] = {}
    for package in packages:
        directory = Path(package["manifest_path"]).resolve().parent.relative_to(root.resolve()).as_posix()
        deps = {dep["name"] for dep in package["dependencies"] if dep.get("path") and dep["name"] in names}
        members[package["name"]] = (directory, deps)
    return members


def closure(members: dict[str, tuple[str, set[str]]], changed: set[str]) -> set[str]:
    """`changed` and every member that depends on one of them, directly or not: nextest's `rdeps()`."""
    dependents: dict[str, set[str]] = {name: set() for name in members}
    for name, (_, deps) in members.items():
        for dep in deps:
            dependents[dep].add(name)
    selected, stack = set(changed), list(changed)
    while stack:
        for dependent in dependents[stack.pop()]:
            if dependent not in selected:
                selected.add(dependent)
                stack.append(dependent)
    return selected


def owning_member(members: dict[str, tuple[str, set[str]]], path: str) -> str | None:
    """The member whose directory holds `path` (the deepest, when members nest)."""
    owners = [(len(directory), name) for name, (directory, _) in members.items() if path.startswith(directory + "/")]
    return max(owners)[1] if owners else None


# A quoted bare word passed on as a value: `for root in ["crates", "services"]`, `join("crates")`
# walk every member below those folders. A JSON key (`"services": …`) or an index
# (`value["services"]`) names no folder.
QUOTED_WORD = re.compile(r"""(?<![\w)\]]\[)["']([\w-]+)["'](?=\s*[,\])])""")


def member_reads(
    root: Path, workspace: str, members: dict[str, tuple[str, set[str]]], tracked: list[str]
) -> dict[str, set[str]]:
    """Member name -> the repository paths its Rust sources name in quotes.

    A bare quoted word that is a top folder of the workspace holding members (`"crates"`) reads that
    whole folder: a test that walks every crate's sources is a reader of every crate.
    """
    member_roots = {
        f"{workspace}/{PurePosixPath(directory).relative_to(workspace).parts[0]}"
        for directory, _ in members.values()
        if directory.startswith(workspace + "/")
    }
    tracked_set = set(tracked)
    tracked_dirs = {p for t in tracked for p in map(str, PurePosixPath(t).parents) if p != "."}
    reads: dict[str, set[str]] = {name: set() for name in members}
    for source in tracked:
        if not source.endswith(".rs"):
            continue
        owner = owning_member(members, source)
        if owner is None:
            continue
        try:
            text = (root / source).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        reads[owner] |= source_reads(source, text, tracked_set, tracked_dirs, members[owner][0])
        code = "\n".join(line for line in text.splitlines() if not COMMENT.match(line))
        reads[owner] |= {f"{workspace}/{word}" for word in QUOTED_WORD.findall(code)} & member_roots
    return reads


def checkout_files(root: Path) -> list[str]:
    """Every file of a checkout: git's tracked files and the generated artifacts.

    A source naming a generated artifact (`orchestration/jobs.v1.json`) reads it like any file, and a
    change to a definition changes it (`declared_definitions.with_generated`). Until 2026-11-11 the
    readers resolved tracked files only, so no reader of the job list ran for a job's change.
    """
    listed = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True).stdout
    return sorted({t for t in listed.decode().split("\0") if t} | set(declared_definitions.GENERATED))


def declared_reads(
    contract: dict, members: dict[str, tuple[str, set[str]]], reads: dict[str, set[str]]
) -> dict[str, set[str]]:
    """Member -> the repository paths `crates.reads` declares it reads (Bazel's `data`, Nx's `inputs`):
    what its quoted paths cannot show, such as a directory it opens by names read at run time. A
    member this workspace does not hold is another workspace's declaration and is left out."""
    declared = contract["crates"].get("reads", {})
    return {name: set(paths) for name, paths in declared.items() if name in members and name in reads}


def decide_crates(
    contract: dict,
    workspace: str,
    event: str,
    changed: set[str] | None,
    members: dict[str, tuple[str, set[str]]],
    reads: dict[str, set[str]],
) -> tuple[set[str] | None, set[str], set[str], str]:
    """(the members to verify, or None for all of them; the members whose dependents run too; the
    members that only read a changed crate's sources; why).

    A changed path selects the member whose directory holds it and every member whose sources
    name it (or a directory above it) in quotes, then every dependent of those. A path that no
    member holds or reads is not a Rust input. A run-all path, or Rust outside every member, runs
    every member.
    """
    if event not in CRATE_SELECT_EVENTS:
        return None, set(), set(), f"{event or 'an unnamed event'} verifies every crate"
    if changed is None:
        return None, set(), set(), "changed paths unavailable"
    if changed & RUN_ALL:
        return None, set(), set(), "the scope definition changed"
    rules = contract["crates"]
    run_all = [glob_regex(g) for g in rules["run_all"]]
    run_all += [glob_regex(f"{workspace}/{g}") for g in rules["run_all_in_workspace"]]
    direct: set[str] = set()
    readers: set[str] = set()
    # The top folders that hold members: a quoted bare word naming one is a test that walks every
    # crate's sources (member_reads), which reads them as text and compiles none of them in.
    walked_roots = {
        f"{workspace}/{PurePosixPath(directory).relative_to(workspace).parts[0]}"
        for directory, _ in members.values()
        if directory.startswith(workspace + "/")
    }
    for path in sorted(changed):
        if any(pattern.match(path) for pattern in run_all):
            return None, set(), set(), f"run-all input changed: {path}"
        owner = owning_member(members, path)
        if owner is not None:
            direct.add(owner)
        elif path.startswith(workspace + "/") and path.endswith(".rs"):
            return None, set(), set(), f"Rust source outside every crate: {path}"
        ancestors = {path} | {str(p) for p in PurePosixPath(path).parents}
        named_by = {name for name, paths in reads.items() if (paths & ancestors) - walked_roots}
        walkers = {name for name, paths in reads.items() if paths & ancestors & walked_roots}
        # Another crate's source or manifest is text to the test that reads it: the reader's
        # build does not change, so its dependents do not run. Any other file it names may be
        # compiled in (`include_str!`), and its dependents run as for a change in it. A walk over
        # every crate is text whatever the file (2026-10-19: a JSON fixture inside foundation-api
        # ran two walkers' 14 dependents, the Postgres job's 8 minutes).
        if owner is not None and (path.endswith(".rs") or path.endswith("/Cargo.toml")):
            readers |= named_by | walkers
        else:
            direct |= named_by
            readers |= walkers
    selected = closure(members, direct)
    readers -= selected
    return (
        selected | readers,
        direct,
        readers,
        f"{len(direct)} crate(s) changed, {len(selected)} with their dependents, {len(readers)} reading their sources",
    )


def suite_reads(root: Path, workspace: str, tracked: list[str]) -> set[str]:
    """Repository paths the workspace's non-Rust sources (the Python and Node suites and what they
    run) name in quotes, read the same way."""
    tracked_set = set(tracked)
    tracked_dirs = {p for t in tracked for p in map(str, PurePosixPath(t).parents) if p != "."}
    reads: set[str] = set()
    for source in tracked:
        if not source.startswith(workspace + "/") or source.endswith(".rs") or not source.endswith(SOURCE_SUFFIXES):
            continue
        try:
            text = (root / source).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        reads |= source_reads(source, text, tracked_set, tracked_dirs)
    return reads


def decide_suites(
    contract: dict,
    workspace: str,
    event: str,
    changed: set[str] | None,
    members: dict[str, tuple[str, set[str]]],
    reads: set[str],
) -> tuple[bool, str]:
    """(whether the workspace's Python and Node suites run, why).

    They are skipped only on a pull request whose every changed path sits inside a Rust crate, or
    outside the workspace, and is named by none of the workspace's non-Rust sources. Anything else
    in the workspace, a run-all input, or an unknown comparison runs them.
    """
    selected, _, _, reason = decide_crates(contract, workspace, event, changed, members, {})
    if selected is None or changed is None:
        return True, reason
    for path in sorted(changed):
        ancestors = {path} | {str(p) for p in PurePosixPath(path).parents}
        if reads & ancestors:
            return True, f"a suite reads {path}"
        if path.startswith(workspace + "/") and owning_member(members, path) is None:
            return True, f"changed outside every crate: {path}"
    return False, f"none of {len(changed)} changed paths reaches a suite: only Rust crates or other areas changed"


# A Python module a source imports: `import a.b`, `from a.b import c, d`.
PY_IMPORT = re.compile(r"^\s*(?:from\s+([\w.]+)\s+import\s+([\w, ()]+)|import\s+([\w., ]+))", re.M)
TEST_FILE = re.compile(r"(^|/)test_[^/]*\.py$")
# A Python source that imports modules by name at run time (`importlib.import_module(name)` over a
# quoted list) imports every tracked module one of its quoted bare words names. 2026-11-11: #1330
# changed jobs/courtauction_go_kr.py; test_deferred_pyspark_names_resolve.py lists that module as
# "courtauction_go_kr" and loads it with importlib, so the selection never reached the test, the
# queue passed without it, and main failed on it for every later run that ran everything.
PY_DYNAMIC_IMPORT = re.compile(r"\bimport_module\(|\b__import__\(")
QUOTED_MODULE = re.compile(r"""["']([A-Za-z_][\w]*)["']""")
# Sources whose quoted names are dependencies; only Python also has imports.
GRAPH_SUFFIXES = (".py", ".sh", ".ts", ".tsx", ".js", ".mjs", ".cjs")


def dependency_graph(
    root: Path, tracked: list[str], scope: tuple[str, ...] = ("",)
) -> tuple[dict[str, set[str]], dict[str, set[str]]]:
    """(imports, quotes): file -> the tracked Python modules it imports (matched by module or package
    name), and file -> every tracked file it names in quotes (a path, or a bare file name). Only
    sources under `scope` are read; names resolve against the whole tree."""
    tracked_set = set(tracked)
    tracked_dirs = {p for t in tracked for p in map(str, PurePosixPath(t).parents) if p != "."}
    by_name: dict[str, set[str]] = {}
    by_basename: dict[str, set[str]] = {}
    for path in tracked:
        pure = PurePosixPath(path)
        by_basename.setdefault(pure.name, set()).add(path)
        if pure.suffix == ".py":
            by_name.setdefault(pure.parent.name if pure.name == "__init__.py" else pure.stem, set()).add(path)
    imports: dict[str, set[str]] = {}
    quotes: dict[str, set[str]] = {}
    for source in tracked:
        if not source.endswith(GRAPH_SUFFIXES) or not source.startswith(scope):
            continue
        try:
            text = (root / source).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        code = "\n".join(line for line in text.splitlines() if not COMMENT.match(line))
        imported: set[str] = set()
        if source.endswith(".py"):
            for module, names, plain in PY_IMPORT.findall(code):
                for word in filter(None, re.split(r"[\s,().]+", f"{module} {names} {plain}".strip())):
                    imported |= by_name.get(word, set())
            if PY_DYNAMIC_IMPORT.search(code):
                for word in QUOTED_MODULE.findall(code):
                    imported |= by_name.get(word, set())
        quoted: set[str] = set()
        for path in source_reads(source, text, tracked_set, tracked_dirs, package_dir(source, tracked_set)):
            quoted |= {t for t in tracked_set if t == path or t.startswith(path + "/")}
        for name in QUOTED_NAME.findall(code):
            quoted |= by_basename.get(name, set())
        imports[source] = imported - {source}
        quotes[source] = quoted - {source}
    for root_dir, members in pnpm_workspaces(tracked).items():
        # A member's manifest reads the root's (one lockfile, one catalog) and every member it links to.
        texts = {m: (root / m / "package.json").read_text(encoding="utf-8") for m in members}
        linked = {json.loads(text).get("name"): m for m, text in texts.items()}
        for member, text in texts.items():
            links = [m for name, m in linked.items() if name and m != member and f'"{name}": "workspace:' in text]
            quotes[f"{member}/package.json"] = {f"{root_dir}/{name}" for name in PNPM_ROOT_FILES} & tracked_set | {
                t for t in tracked if t.startswith(tuple(f"{m}/" for m in links))
            }
    return imports, quotes


PNPM_ROOT_FILES = ("package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml")


def pnpm_workspaces(tracked: list[str]) -> dict[str, set[str]]:
    """pnpm workspace root -> the package directories under it. A package that is its own root has none."""
    packages = {str(PurePosixPath(p).parent) for p in tracked if p.endswith("/package.json") and "node_modules" not in p}
    roots = {str(PurePosixPath(p).parent) for p in tracked if p.endswith("/pnpm-workspace.yaml")}
    found = {root: {p for p in packages if p.startswith(root + "/")} for root in roots}
    return {root: members for root, members in found.items() if members}


def select_suite_modules(
    workspace: str, changed: set[str], tracked: list[str], graph: tuple[dict[str, set[str]], dict[str, set[str]]]
) -> tuple[set[str] | None, set[str], str]:
    """(the test files to run, or None for every suite; the Node package directories to run; why).

    A test file runs when it changed, or depends on a changed file at any depth: it imports a module
    that does, or names in quotes a file (a script it starts, a contract it reads) that does. Code
    never depends on a test, so the walk stops at tests: a module that merely mentions a test's file
    name pulls in nothing else. A Node package runs when a file inside it is reached. A changed file
    of the workspace that nothing imports or names, and that is neither documentation, Rust nor a
    Python or shell source, cannot be placed: every suite runs.
    """
    dependents: dict[str, set[str]] = {}
    for edges in graph:
        for source, deps in edges.items():
            for dep in deps:
                dependents.setdefault(dep, set()).add(source)
    reached, stack = set(changed), [path for path in changed if not TEST_FILE.search(path)]
    while stack:
        for source in dependents.get(stack.pop(), ()):
            if source not in reached:
                reached.add(source)
                if not TEST_FILE.search(source):
                    stack.append(source)
    tests = {path for path in reached if path.startswith(workspace + "/") and TEST_FILE.search(path)}
    packages = {
        str(PurePosixPath(path).parent)
        for path in tracked
        if path.startswith(workspace + "/") and path.endswith("/package.json") and "node_modules" not in path
    } - set(pnpm_workspaces(tracked))  # a workspace root is no package: its members run
    nodes = {package for package in packages if any(path.startswith(package + "/") for path in reached)}
    for path in sorted(changed):
        if not path.startswith(workspace + "/") or path.endswith((".md", ".rs")) or path.endswith("/Cargo.toml"):
            continue
        if path.endswith(GRAPH_SUFFIXES) or dependents.get(path):
            continue
        if any(path.startswith(package + "/") for package in packages):
            continue
        return None, set(), f"no test, package or source names {path}"
    return tests, nodes, f"{len(tests)} test module(s) and {len(nodes)} Node package(s) reach the change"


def suite_answer(
    contract: dict,
    workspace: str,
    event: str,
    changed: set[str] | None,
    members: dict[str, tuple[str, set[str]]],
    reads: set[str],
    tracked: list[str],
    graph,
) -> tuple[str, set[str], set[str], str]:
    """("all" or "some", test files, Node package directories, why). "some" with nothing selected
    runs nothing. Every event but a pull request, an unknown comparison, and a run-all input (the
    toolchain, a workflow, xtask, this selector) answer "all"."""
    if decide_crates(contract, workspace, event, changed, members, {})[0] is None:
        return "all", set(), set(), decide_crates(contract, workspace, event, changed, members, {})[3]
    run, reason = decide_suites(contract, workspace, event, changed, members, reads)
    if not run:
        return "some", set(), set(), reason
    selected, nodes, why = select_suite_modules(workspace, changed or set(), tracked, graph())
    if selected is None:
        return "all", set(), set(), why
    return "some", selected, nodes, why


def suites_main(args: argparse.Namespace) -> int:
    """Print the suite selection for `cargo xtask verify --part suites --affected`, tab-separated:
    `all <why>` or `some <why>`, then `test <path>` and `node <directory>` lines (none: nothing runs)."""
    event, base, head = scope_env()
    changed = git_changed_paths(ROOT, base, head)
    workspace = args.workspace.strip("/")
    members = workspace_members(ROOT, workspace)
    reads: set[str] = set()
    tracked: list[str] = []
    if event in CRATE_SELECT_EVENTS and changed is not None:
        tracked = sorted(set(checkout_files(ROOT)) | changed)
        reads = suite_reads(ROOT, workspace, tracked)
    kind, selected, nodes, why = suite_answer(
        load_contract(),
        workspace,
        event,
        changed,
        members,
        reads,
        tracked,
        # The workspace, and the repository scripts and tools its tests start, are the only
        # sources on a path to its tests; reading every other area's sources only costs time.
        lambda: dependency_graph(ROOT, tracked, (workspace + "/", "scripts/", "tools/")),
    )
    print(f"{kind}\t{why}")
    if kind == "all":
        return 0
    for path in sorted(selected):
        print(f"test\t{path}")
    for path in sorted(nodes):
        print(f"node\t{path}")
    return 0


def crates_main(args: argparse.Namespace) -> int:
    """Print the selection for xtask, tab-separated: `all <why>` or `some <why>`, then one line per
    member: `changed` (its tests and its dependents' run: nextest `rdeps()`), `reader` (only its own
    tests run: `package()`), `affected` (every member built, linted and tested). With `--includes
    NAME` print nothing and exit 0 when that member is verified, 3 when it is not."""
    event, base, head = scope_env()
    changed = git_changed_paths(ROOT, base, head)
    workspace = args.workspace.strip("/")
    members = workspace_members(ROOT, workspace)
    if args.includes is not None and args.includes not in members:
        print(f"change-scope: {args.includes} is not a member of {workspace}", file=sys.stderr)
        return 2
    reads: dict[str, set[str]] = {}
    if event in CRATE_SELECT_EVENTS and changed is not None:
        # A deleted file is still found by the sources that name it: those are what it breaks.
        reads = member_reads(ROOT, workspace, members, sorted(set(checkout_files(ROOT)) | changed))
    contract = load_contract()
    for name, paths in declared_reads(contract, members, reads).items():
        reads[name] |= paths
    selected, direct, readers, reason = decide_crates(contract, workspace, event, changed, members, reads)
    if args.includes is not None:
        verified = selected is None or args.includes in selected
        print(f"change-scope: {args.includes} {'is' if verified else 'is not'} verified ({reason})", file=sys.stderr)
        return 0 if verified else 3
    print(f"{'all' if selected is None else 'some'}\t{reason}")
    for name in sorted(direct):
        print(f"changed\t{name}")
    for name in sorted(readers):
        print(f"reader\t{name}")
    for name in sorted(selected or ()):
        print(f"affected\t{name}")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    crates = sub.add_parser("crates", help="the workspace crates a pull request affects, for xtask --affected")
    crates.add_argument("--workspace", required=True, help="the Cargo workspace directory, from the repository root")
    crates.add_argument("--includes", help="exit 0 when this member is verified, 3 when it is not")
    suites = sub.add_parser("suites", help="whether a pull request runs a workspace's Python and Node suites")
    suites.add_argument("--workspace", required=True, help="the Cargo workspace directory, from the repository root")
    select = sub.add_parser("select", help="write affected=true|false for one workflow to $GITHUB_OUTPUT")
    select.add_argument("--workflow", required=True)
    paths = sub.add_parser("paths", help="print one scoped workflow's input globs")
    paths.add_argument("--workflow", required=True)
    paths.add_argument("--root", type=Path, default=ROOT)
    sub.add_parser("check", help="the contract and the workflows agree")
    args = parser.parse_args(argv)

    if args.command == "crates":
        return crates_main(args)
    if args.command == "suites":
        return suites_main(args)
    if args.command == "paths":
        entry = load_contract(args.root)["workflows"].get(args.workflow)
        if entry is not None:
            print("\n".join(entry["paths"]))
        return 0
    if args.command == "check":
        errors = check()
        for error in errors:
            print(f"FAIL change-scope: {error}", file=sys.stderr)
        if not errors:
            print("OK change-scope")
        return 1 if errors else 0

    event, base, head = scope_env()
    run, reason = decide(load_contract(), args.workflow, event, git_changed_paths(ROOT, base, head))
    print(json.dumps({"workflow": args.workflow, "event": event, "run": run, "reason": reason}, ensure_ascii=False))
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(f"affected={str(run).lower()}\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
