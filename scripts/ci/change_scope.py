#!/usr/bin/env python3
"""Name the CI jobs a change gives work, from its changed paths.

`tools/ci/change-scope.json` is the one place a job's inputs are written. Every workflow it
names starts on every change; its `plan` job runs `select`, and each other job runs only when
the answer names it. `check` refuses a workflow or a job the contract does not name, a `paths:`
filter, a job that runs without being named, and an input glob that names nothing.
"""

from __future__ import annotations

import argparse
import functools
import json
import os
import re
import subprocess
import sys
from pathlib import Path, PurePosixPath
from typing import Callable, Iterable

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "catalog"))
import declared_definitions  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
CONTRACT = "tools/ci/change-scope.json"
# The monorepo's areas: a job must take or own each.
AREAS = "tools/areas.contract.json"
SELECTOR = "scripts/ci/change_scope.py"
WORKFLOWS = ".github/workflows"
# A change to how scope is decided can change every decision.
RUN_ALL = frozenset({CONTRACT, SELECTOR})
# A manual run and the nightly schedule run everything: the safety net under every narrowed run.
ALWAYS_RUN_EVENTS = frozenset({"workflow_dispatch", "schedule"})
# The events that narrow (a push is read as one through `presubmit`); a workflow that takes a pull request also
# keeps a schedule (checked).
NARROWED_EVENTS = frozenset({"pull_request"})
# A push to a worker branch narrows against the commit where it left main and leaves the `main_only` jobs to main; a
# push to main narrows against the commit it moved main from (MAIN_REF) and runs them; every night runs everything.
PRESUBMIT_REF = "refs/heads/w/"
MAIN_REF = "refs/heads/main"
# The job the launch gate requires (tools/github/main-launch-gate.json).
REQUIRED_JOB = "required"
PLAN_JOB = "plan"
PLAN_OUTPUT = "jobs: ${{ steps.select.outputs.jobs }}"
# The verification tool every area CI runs lives outside every area.
XTASK_RUN = re.compile(r"cargo\s+.*xtask\s+(verify|integration)")
XTASK_INPUTS = ("tools/xtask/**", ".cargo/config.toml", "rust-toolchain.toml")
# Repository files a workflow names in its steps are its inputs without being listed.
NAMED_FILE = re.compile(r"(?<![\w./-])((?:[\w.-]+/)+[\w.-]+\.(?:sh|py|json|toml|yml|yaml))\b")
# A name written from the checkout root counts like a bare one (#1510).
CHECKOUT_ROOT = re.compile(r"\$GITHUB_WORKSPACE/|\$\{GITHUB_WORKSPACE\}/|\$\{\{ ?github\.workspace ?\}\}/")
# A step written once and used again by its anchor's name.
ANCHORED_STEP = re.compile(r"^      - &([\w-]+)\n((?:        .*\n)+)", re.MULTILINE)
STEP_ALIAS = re.compile(r"^      - \*([\w-]+)$", re.MULTILINE)
# A local action a step uses (`uses: ./.github/actions/rust-setup`) is read through its action.yml.
LOCAL_ACTION = re.compile(r"^\s*(?:-\s+)?uses:\s*\./([\w./-]+?)/?\s*(?:#.*)?$", re.MULTILINE)
# aws-apply applies only a commit whose release is whole: every file the AWS plan takes (but its own workflow) is a
# release input, or a change to it alone waits for the next release.
PLANNED_JOB, RELEASED_JOB = "infra-plan", "aws-record"


def job_if(job: str) -> str:
    return f"${{{{ contains(fromJSON(needs.plan.outputs.jobs), '{job}') }}}}"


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


def expand_references(contract: dict) -> dict:
    """A `paths` item `@<name>` stands for every path of the `path_sets` list `<name>`, so jobs that read the same
    tree write it once."""
    sets = contract.setdefault("path_sets", {})
    sets.pop("$comment", None)

    def expand(paths: Iterable[str], inside: tuple[str, ...]) -> list[str]:
        found: list[str] = []
        for item in paths:
            name = item[1:] if item.startswith("@") else None
            if name is not None and (name not in sets or name in inside):
                raise ValueError(f"{CONTRACT}: `{item}` names no path set, or itself")
            found += [item] if name is None else expand(sets[name], (*inside, name))
        return list(dict.fromkeys(found))

    resolved = {name: expand(paths, (name,)) for name, paths in sets.items()}
    for entry in contract["jobs"].values():
        entry.setdefault("paths", [])
        entry["sets"] = [item[1:] for item in entry["paths"] if item.startswith("@")]
        entry["paths"] = expand(entry["paths"], ())
    contract["path_sets"] = resolved
    return contract


def scoped_workflows(contract: dict) -> list[str]:
    return sorted({entry["workflow"] for entry in contract["jobs"].values()})


def named_files(root: Path, text: str, working_directory: str) -> set[str]:
    found = set()
    for literal in NAMED_FILE.findall(CHECKOUT_ROOT.sub("", text)):
        for candidate in (literal, f"{working_directory}/{literal}" if working_directory else literal):
            path = PurePosixPath(candidate).as_posix()
            if ".." not in PurePosixPath(path).parts and (root / path).is_file():
                found.add(path)
    return found


def default_working_directory(block: str) -> str:
    match = re.search(r"^    defaults:\n      run:\n        working-directory: (\S+)$", block, re.MULTILINE)
    return match.group(1) if match else ""


def job_inputs(root: Path, job: str, entry: dict) -> tuple[list[re.Pattern[str]], set[str]]:
    """What the job reads: its globs, its workflow file, and every repository file its own steps, the workflow's
    header or the plan job name (comments aside)."""
    path = f"{WORKFLOWS}/{entry['workflow']}"
    text = re.sub(r"(?m)^\s*#.*\n", "", (root / path).read_text(encoding="utf-8"))
    jobs = _jobs(text)
    used = "\n".join([text.split("\njobs:\n", 1)[0], jobs.get(PLAN_JOB, ""), jobs.get(job, "")])
    exact = {path} | named_files(root, used, default_working_directory(jobs.get(job, "")))
    exact |= {f"{d}/{name}" for d in LOCAL_ACTION.findall(used) for name in ("action.yml", "action.yaml")
              if (root / d / name).is_file()}
    return [glob_regex(g) for g in entry["paths"]], exact


def matches(path: str, inputs: tuple[list[re.Pattern[str]], set[str]]) -> bool:
    patterns, exact = inputs
    return path in exact or any(p.match(path) for p in patterns)


def owned(contract: dict, path: str) -> bool:
    """Whether a job every change runs answers for this path."""
    return any(glob_regex(g).match(path) for entry in contract["jobs"].values() for g in entry.get("owns", []))


def select_jobs(
    contract: dict, workflow: str, event: str, changed: set[str] | None, *,
    reaches: Callable[[str], bool] = lambda _workspace: True, root: Path = ROOT,
) -> dict[str, str]:
    """Each job of `workflow` the change gives work -> why. `reaches(workspace)` answers whether the change
    selects a crate there."""
    if workflow not in scoped_workflows(contract):
        raise ValueError(f"{workflow} names no job in {CONTRACT}")
    mine = {job: entry for job, entry in contract["jobs"].items()
            if entry["workflow"] == workflow and (event == "workflow_dispatch" or not entry.get("by_hand"))}
    everything = None
    if event in ALWAYS_RUN_EVENTS:
        everything = f"{event} runs everything"
    elif changed is None:
        everything = "changed paths unavailable"
    elif changed & RUN_ALL:
        everything = "the scope definition changed"
    if everything is not None:
        return dict.fromkeys(mine, everything)
    inputs = {job: job_inputs(root, job, entry) for job, entry in contract["jobs"].items() if "always" not in entry}
    # A path no job answers for may be read by anything: run everything.
    unclaimed = next((path for path in sorted(changed)
                      if not owned(contract, path) and not any(matches(path, i) for i in inputs.values())), None)
    found = {job: "every change runs it" for job, entry in mine.items() if "always" in entry}
    for job, entry in mine.items():
        if job in found:
            continue
        touched = next((path for path in sorted(changed) if matches(path, inputs[job])), None)
        if touched is None and unclaimed is None:
            continue
        if "reaches" not in entry or reaches(entry["reaches"]):
            found[job] = f"input changed: {touched}" if touched else f"no job claims {unclaimed}"
    return found


# Where a crate says it holds a database test; `cargo xtask integration` finds its targets by the same words.
DATABASE_TEST = '#[ignore = "live:postgres'


def reaches_database_tests(workspace: str, paths: Iterable[str] | None, root: Path = ROOT) -> bool:
    """Whether the change edits Rust or SQL that a crate with a database test is built from; unknown paths: yes.
    A lock, a definition or a config file alone selects crates too, but leaves such a job to the push to main."""
    if paths is None:
        return True
    edited = {path for path in paths if path.endswith((".rs", ".sql", "/Cargo.toml"))}
    if not edited:
        return False
    members = workspace_members(root, workspace)
    reads = member_reads(root, workspace, members, sorted(set(checkout_files(root)) | edited))
    selected, changed, _, _ = decide_crates(load_contract(), workspace, "pull_request", edited, members, reads)
    return selected is None or any(
        DATABASE_TEST in source.read_text(encoding="utf-8")
        for name in closure(members, changed)
        for source in (root / members[name][0]).rglob("*.rs")
    )


def waits_for(entry: dict, event: str, ref: str) -> str | None:
    """Where the job runs instead of here, or None: a worker branch and a pull request leave a `main_only` job to
    main, and a push to main leaves a `branch_only` job to the branch. The one place that decides it."""
    if entry.get("main_only") and (event == "pull_request" or (event == "push" and ref.startswith(PRESUBMIT_REF))):
        return "main, after the push"
    if entry.get("branch_only") and event == "push" and ref == MAIN_REF:
        return "the worker branch, before the push"
    return None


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
    anchored = dict(ANCHORED_STEP.findall(body))
    return {job: STEP_ALIAS.sub(lambda alias: anchored.get(alias.group(1), alias.group(0)), block)
            for job, block in jobs.items()}


def _push_branches(text: str) -> list[str] | None:
    """The branches a workflow's `push:` trigger names; None without one, `["**"]` when it names none (every branch)."""
    on_block = text.split("\njobs:\n", 1)[0]
    if not re.search(r"^  push:", on_block, re.MULTILINE):
        return None
    listed = re.search(r"^  push:\s*\n    branches: \[([^\]]*)\]", on_block, re.MULTILINE)
    return [b.strip().strip("'\"") for b in listed.group(1).split(",") if b.strip()] if listed else ["**"]


def check_workflow(contract: dict, workflow: str, text: str) -> list[str]:
    errors = []
    entries = {job: entry for job, entry in contract["jobs"].items() if entry["workflow"] == workflow}
    on_block = text.split("\njobs:\n", 1)[0]
    branches = _push_branches(text)
    if all(entry.get("main_only") for entry in entries.values()):
        if branches != ["main"]:
            errors.append(f"{workflow}: every job is main_only, so its `push:` runs on `branches: [main]` only")
    elif branches is not None and not {"w/**", "**"} & set(branches):
        errors.append(f"{workflow}: runs on push but not on `w/**`, and not every job of it is main_only")
    # A pull request narrows; the nightly full run is what still sees an input no contract declares.
    if re.search(r"^  pull_request:", on_block, re.MULTILINE) and not re.search(r"^  schedule:", on_block, re.MULTILINE):
        errors.append(f"{workflow}: a workflow a pull request narrows keeps a `schedule:` full run")
    if re.search(r"^\s+paths(-ignore)?:", on_block, re.MULTILINE):
        errors.append(f"{workflow}: no `paths:` filter; a job's inputs live in {CONTRACT}")
    jobs = _jobs(text)
    scope = jobs.get(PLAN_JOB, "")
    if f"run: python3 {SELECTOR} select --workflow {workflow}\n" not in scope or PLAN_OUTPUT not in scope:
        errors.append(f"{workflow}: job `{PLAN_JOB}` must run `python3 {SELECTOR} select --workflow {workflow}` and output `jobs`")
    for job in sorted(set(entries) - set(jobs)):
        errors.append(f"{workflow}: {CONTRACT} names job `{job}`, which the workflow does not have")
    for job, block in jobs.items():
        if job == PLAN_JOB:
            continue
        needs = re.search(r"^    needs: \[([^\]]*)\]", block, re.MULTILINE)
        needed = {n.strip() for n in needs.group(1).split(",")} if needs else set()
        if job == REQUIRED_JOB:
            # The launch gate's one context: it waits for every job, skipped ones too, and always reports.
            if needed != set(jobs) - {REQUIRED_JOB}:
                errors.append(f"{workflow}: job `{REQUIRED_JOB}` must need every other job")
            if "    if: ${{ always() }}\n" not in block:
                errors.append(f"{workflow}: job `{REQUIRED_JOB}` must run `if: ${{{{ always() }}}}`")
            continue
        if job not in entries:
            errors.append(f"{workflow}: job `{job}` is not named in {CONTRACT}")
        if PLAN_JOB not in needed:
            errors.append(f"{workflow}: job `{job}` must need `{PLAN_JOB}`")
        if f"    if: {job_if(job)}\n" not in block:
            errors.append(f"{workflow}: job `{job}` must run only `if: {job_if(job)}`")
        if XTASK_RUN.search(block) and job in entries:
            for required in XTASK_INPUTS:
                if "always" not in entries[job] and required not in entries[job]["paths"]:
                    errors.append(f"{workflow}: job `{job}` runs `cargo xtask verify|integration` but does not take `{required}` as an input")
    return errors


def check(root: Path = ROOT, tracked: Iterable[str] | None = None) -> list[str]:
    contract = load_contract(root)
    errors: list[str] = []
    jobs = contract["jobs"]
    scoped = scoped_workflows(contract)
    if tracked is None:
        tracked = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
        ).stdout.decode().split("\0")
        # A generated artifact is a file of every checkout without being tracked.
        tracked += list(declared_definitions.GENERATED)
    tracked = [t for t in tracked if t]

    def stale(where: str, globs: Iterable[str]) -> None:
        for glob in globs:
            pattern = glob_regex(glob)
            if not any(pattern.match(t) for t in tracked):
                errors.append(f"{where}: `{glob}` names no tracked file (stale)")

    for name, paths in sorted(contract["path_sets"].items()):
        if not any(name in entry["sets"] or set(paths) <= set(entry["paths"]) for entry in jobs.values()):
            errors.append(f"path_sets.{name}: no job reads it")
        stale(f"path_sets.{name}", paths)
    in_sets = {glob for paths in contract["path_sets"].values() for glob in paths}
    for job, entry in sorted(jobs.items()):
        if "always" in entry:
            if entry["paths"] or not str(entry["always"]).strip():
                errors.append(f"jobs.{job}: `always` states why every change runs the job, which then has no `paths`")
            stale(f"jobs.{job}", entry.get("owns", []))
        elif bool(entry["paths"]) == bool(entry.get("by_hand")) or "owns" in entry:
            errors.append(f"jobs.{job}: a job has `paths` or is `by_hand`, and only an `always` job has `owns`")
        stale(f"jobs.{job}", [glob for glob in entry["paths"] if glob not in in_sets])
    claimed_globs = {glob for entry in jobs.values() for glob in entry["paths"]} | {
        glob for entry in jobs.values() for glob in entry.get("owns", [])}
    for area in json.loads((root / AREAS).read_text(encoding="utf-8"))["areas"]:
        # The root area has no one glob: a path of it that no job takes runs every job.
        if area["dir"] != "." and f"{area['dir']}/**" not in claimed_globs:
            errors.append(f"no job takes or owns area {area['dir']}/**")
    crates = contract.get("crates", {})
    for key, prefix in (("run_all", ""), ("run_all_in_workspace", "**/")):
        globs = crates.get(key)
        if not isinstance(globs, list) or not globs:
            errors.append(f"crates.{key} must be a non-empty list")
            continue
        stale(f"crates.{key}", [prefix + glob for glob in globs])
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
    missing = [name for name in scoped if not (root / WORKFLOWS / name).is_file()]
    if missing:
        return errors + [f"{name}: listed in {CONTRACT} but no such workflow" for name in missing]
    if PLANNED_JOB in jobs and RELEASED_JOB in jobs:
        planned, released = (job_inputs(root, job, jobs[job]) for job in (PLANNED_JOB, RELEASED_JOB))
        own = f"{WORKFLOWS}/{jobs[PLANNED_JOB]['workflow']}"
        for path in [t for t in tracked if t != own and matches(t, planned) and not matches(t, released)]:
            errors.append(f"`{path}` is an input of {PLANNED_JOB}, so it is applied, but no input of {RELEASED_JOB}: it would wait for the next release")
    for path in sorted((root / WORKFLOWS).glob("*.y*ml")):
        text = path.read_text(encoding="utf-8")
        if path.name in scoped:
            errors += check_workflow(contract, path.name, text)
        elif re.search(r"^  pull_request:\s*$", text, re.MULTILINE):
            errors.append(f"{path.name}: a pull-request workflow's jobs must be named in {CONTRACT}")
    for name, paths in sorted(contract["path_sets"].items()):
        readers = [job_inputs(root, job, entry) for job, entry in jobs.items() if name in entry["sets"]]
        errors += unlisted_reads(root, name, paths, set().union(*(exact for _, exact in readers)), tracked)
    return errors


# --- what an area's sources read must be an input ------------------------------------------------

SOURCE_SUFFIXES = (".rs", ".ts", ".tsx", ".js", ".mjs", ".cjs", ".py", ".sh", ".tf")
# A quoted relative path: what include_str!/read_to_string/readFileSync/open receive.
QUOTED_PATH = re.compile(r"""["'`]((?:\.\.?/)*[\w@.-]+(?:/[\w@.-]+)+/?)["'`]""")
# A quoted bare file name, joined onto a directory the same source names (`resolve(docs, "a.json")`).
QUOTED_NAME = re.compile(r"""["'`]([\w@.-]+\.[A-Za-z0-9]+)["'`]""")
VARIABLE_ROOT = re.compile(r"\$\{[^{}]*\}/")
COMMENT = re.compile(r"^\s*(//|/\*|\*|#)")
# The scanned trees: what the areas are made of. tools/xtask names every area because it dispatches
# them; a change to it already reruns every workflow that runs it.
AREA_PREFIXES = ("apps/", "config/", "contracts/", "crates/", "datasets/", "generated/", "infra/", "jobs/",
                 "migrations/", "orchestration/")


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
    start there), one that starts with a dot from the nearest first; the first resolution that is tracked
    counts. A directory is
    narrowed by the bare file names and relative paths the same source joins onto it.
    Comment lines are ignored.
    """
    # `"${path.module}/../x.json"` names `../x.json`, from the source's directory or one it names.
    code = VARIABLE_ROOT.sub("", "\n".join(line for line in text.splitlines() if not COMMENT.match(line)))
    area = PurePosixPath(*PurePosixPath(source).parts[:2])
    bases = (PurePosixPath(), area, PurePosixPath(source).parent)
    if package_dir is not None:
        bases += (PurePosixPath(package_dir),)
    files: set[str] = set()
    dirs: set[str] = set()
    for literal in set(QUOTED_PATH.findall(code)):
        for base in reversed(bases) if literal.startswith(".") else bases:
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
    return reads


PACKAGE_MANIFESTS = ("Cargo.toml", "package.json", "pyproject.toml")


def package_dir(source: str, tracked: set[str]) -> str | None:
    """The nearest directory above `source` that holds a package manifest."""
    for parent in PurePosixPath(source).parents:
        if str(parent) != "." and any(f"{parent}/{manifest}" in tracked for manifest in PACKAGE_MANIFESTS):
            return str(parent)
    return None


def unlisted_reads(root: Path, name: str, globs: list[str], named: set[str], tracked: list[str]) -> list[str]:
    """Every repository path an area's sources read must be in the path set that holds the area, or be named by a job
    that reads the set.

    A quoted path is also resolved from the source's package directory. 2026-11-11: a gongzzang test
    opened the platform's folder (from its crate) joined with
    `crates/foundation-shared-kernel/src/media.rs`; resolved from the source's own directory that
    named nothing, the file was no input of the gongzzang jobs, #1302 changed it without running that
    test, and every later queue entry that ran it failed (8 != 6) until #1342.
    """
    inputs = ([glob_regex(g) for g in globs], named)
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
                errors.add(f"path_sets.{name}: {source} reads `{path}`, which is not in it; add it")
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


def in_workspace(workspace: str, path: str) -> str:
    """`path` of a workspace, from the repository root (`.` is the workspace there)."""
    return path if workspace == "." else f"{workspace}/{path}"


def member_roots(workspace: str, members: dict[str, tuple[str, set[str]]]) -> set[str]:
    """The workspace's top folders that hold members (`crates`), from the repository root."""
    return {
        in_workspace(workspace, PurePosixPath(directory).relative_to(workspace).parts[0])
        for directory, _ in members.values()
        if directory.startswith(in_workspace(workspace, ""))
    }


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
    walked_roots = member_roots(workspace, members)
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
        reads[owner] |= {in_workspace(workspace, word) for word in QUOTED_WORD.findall(code)} & walked_roots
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
    run_all += [glob_regex(in_workspace(workspace, g)) for g in rules["run_all_in_workspace"]]
    direct: set[str] = set()
    readers: set[str] = set()
    # The top folders that hold members: a quoted bare word naming one is a test that walks every
    # crate's sources (member_reads), which reads them as text and compiles none of them in.
    walked_roots = member_roots(workspace, members)
    # The other workspaces inside this one (the repository root's holds every app with its own).
    apart = tuple(f"{area}/" for area in rules.get("other_workspaces", []) if area.startswith(in_workspace(workspace, "")))
    for path in sorted(changed):
        if any(pattern.match(path) for pattern in run_all):
            return None, set(), set(), f"run-all input changed: {path}"
        owner = owning_member(members, path)
        if owner is not None:
            direct.add(owner)
        elif path.startswith(in_workspace(workspace, "")) and path.endswith(".rs") and not path.startswith(apart):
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


def crates_selection(
    workspace: str, members: dict[str, tuple[str, set[str]]],
) -> tuple[set[str] | None, set[str], set[str], str]:
    """`decide_crates` for this run's change."""
    event, base, head = scope_env()
    changed = git_changed_paths(ROOT, base, head)
    contract = load_contract()
    reads: dict[str, set[str]] = {}
    if event in CRATE_SELECT_EVENTS and changed is not None:
        # A deleted file is still found by the sources that name it: those are what it breaks.
        reads = member_reads(ROOT, workspace, members, sorted(set(checkout_files(ROOT)) | changed))
    for name, paths in declared_reads(contract, members, reads).items():
        reads[name] |= paths
    return decide_crates(contract, workspace, event, changed, members, reads)


def crates_main(args: argparse.Namespace) -> int:
    """Print the selection for xtask, tab-separated: `all <why>` or `some <why>`, then one line per
    member: `changed` (its tests and its dependents' run: nextest `rdeps()`), `reader` (only its own
    tests run: `package()`), `affected` (every member built, linted and tested). With `--includes
    NAME` print nothing and exit 0 when that member is verified, 3 when it is not."""
    workspace = args.workspace.strip("/")
    members = workspace_members(ROOT, workspace)
    if args.includes is not None and args.includes not in members:
        print(f"change-scope: {args.includes} is not a member of {workspace}", file=sys.stderr)
        return 2
    selected, direct, readers, reason = crates_selection(workspace, members)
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


@functools.cache
def reaches(workspace: str) -> bool:
    """Whether this run's change selects a crate of the workspace."""
    return crates_selection(workspace, workspace_members(ROOT, workspace))[0] != set()


def select_main(workflow: str) -> int:
    contract = load_contract()
    event, base, head = scope_env()
    changed = git_changed_paths(ROOT, base, head)
    asked = os.environ.get("CHANGE_SCOPE_JOBS", "").split()
    if asked:
        unknown = [job for job in asked if contract["jobs"].get(job, {}).get("workflow") != workflow]
        if unknown:
            raise SystemExit(f"change-scope: {workflow} has no job {', '.join(unknown)}")
        found = dict.fromkeys(asked, "asked for by hand")
    else:
        found = select_jobs(contract, workflow, event, changed, reaches=reaches)
    for job in list(found):
        where = waits_for(contract["jobs"][job], os.environ.get("CHANGE_SCOPE_EVENT", ""), os.environ.get("GITHUB_REF", ""))
        tested = contract["jobs"][job].get("database_tests")
        if where and not (tested and reaches_database_tests(tested, changed)):
            print(f"::warning title={job} does not run here::This change reaches {job}; it runs on {where} ({CONTRACT}).")
            del found[job]
    print(json.dumps({"workflow": workflow, "event": event, "jobs": found}, ensure_ascii=False))
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8", newline="\n") as handle:
            handle.write(f"jobs={json.dumps(sorted(found))}\n")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    crates = sub.add_parser("crates", help="the workspace crates a pull request affects, for xtask --affected")
    crates.add_argument("--workspace", required=True, help="the Cargo workspace directory, from the repository root")
    crates.add_argument("--includes", help="exit 0 when this member is verified, 3 when it is not")
    select = sub.add_parser("select", help="write jobs=<JSON list>, one workflow's jobs with work, to $GITHUB_OUTPUT")
    select.add_argument("--workflow", required=True)
    sub.add_parser("check", help="the contract and the workflows agree")
    args = parser.parse_args(argv)

    if args.command == "crates":
        return crates_main(args)
    if args.command == "check":
        errors = check()
        for error in errors:
            print(f"FAIL change-scope: {error}", file=sys.stderr)
        if not errors:
            print("OK change-scope")
        return 1 if errors else 0

    return select_main(args.workflow)


if __name__ == "__main__":
    sys.exit(main())
