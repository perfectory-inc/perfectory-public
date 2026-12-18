"""An AWS lane's code version from the files it runs (root ADR-0499, ADR-0635): `lane_version`, read by
collect_lane.code_version, and the crates of the workspace (`_crates`, read by code_versions.py).

Dagster gives every asset a `code_version` and AutomationCondition.code_version_changed() starts it
again when a deployment changes it. The version is computed from the tree, so nothing is kept by hand:
the digest is SHA-256 over the SHA-256 of each file's bytes (a JSON contract's without its row-neutral fields),
in their own order, not over the files' paths: a file moved to another folder moves no lane's version (the
repository layout overhaul, coordinator 2026-12-18; root ADR-0663). Two files of the same bytes trading places is
the one change it cannot see, and no row can. A file that cannot be read is a part of its own ("unreadable"), so a
version is always made.
"""

from __future__ import annotations

import ast
import fnmatch
import functools
import hashlib
import json
import os
import pathlib
import tomllib

PLATFORM = pathlib.Path(__file__).resolve().parents[3]
# The files of the tree a lane file may import (beside it) and the contracts it reads.
FOLLOWED = (".sh", ".py", ".json", ".jsonc", ".sql", ".toml", ".yml", ".yaml", ".mjs", ".js", ".ts", ".service")
# Not followed: generated or vendored trees, and what no run reads.
SKIPPED_DIRS = {".git", "node_modules", "target", ".terraform", "__pycache__", "docs", "tests", "test"}


@functools.cache
def _tree(platform: pathlib.Path) -> tuple[frozenset, dict]:
    """(every followed file of the tree, platform-relative; file name -> the files of that name)."""
    files, names = set(), {}
    for directory, subdirectories, entries in os.walk(platform):
        subdirectories[:] = sorted(name for name in subdirectories if name not in SKIPPED_DIRS)
        for entry in entries:
            if entry.endswith(FOLLOWED):
                relative = (pathlib.Path(directory) / entry).relative_to(platform).as_posix()
                files.add(relative)
                names.setdefault(entry, []).append(relative)
    return frozenset(files), names


@functools.cache
def _crates(platform: pathlib.Path) -> tuple[dict, dict]:
    """(binary or package name -> its crate directory, crate directory -> its path dependencies)."""
    root = tomllib.loads((platform / "Cargo.toml").read_text(encoding="utf-8"))
    shared = {name: spec["path"] for name, spec in root.get("workspace", {}).get("dependencies", {}).items()
              if isinstance(spec, dict) and "path" in spec}
    binaries, depends = {}, {}
    for member in root.get("workspace", {}).get("members", []):
        for crate in sorted(platform.glob(member)):
            manifest = crate / "Cargo.toml"
            if not manifest.is_file():
                continue
            parsed = tomllib.loads(manifest.read_text(encoding="utf-8"))
            directory = crate.relative_to(platform).as_posix()
            package = parsed.get("package", {}).get("name")
            if package:
                binaries.setdefault(package, directory)
            for binary in parsed.get("bin", []):
                if binary.get("name"):
                    binaries.setdefault(binary["name"], directory)
            found = set()
            for table in ("dependencies", "build-dependencies"):
                for name, spec in parsed.get(table, {}).items():
                    if not isinstance(spec, dict):
                        continue
                    if "path" in spec:
                        found.add((crate / spec["path"]).resolve().relative_to(platform.resolve()).as_posix())
                    elif spec.get("workspace") and name in shared:
                        found.add(pathlib.PurePosixPath(shared[name]).as_posix())
            depends[directory] = found
    return binaries, depends


def _imported(platform: pathlib.Path, source: str, text: str) -> set[str]:
    """The modules beside `source` (a Python file) that it imports."""
    files, _ = _tree(platform)
    try:
        tree = ast.parse(text)
    except (SyntaxError, ValueError):
        return set()
    here = pathlib.PurePosixPath(source).parent
    modules = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            modules.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module and not node.level:
            modules.add(node.module)
    return {path for module in modules if (path := (here / (module.replace(".", "/") + ".py")).as_posix()) in files}


@functools.cache
def _digest(platform: pathlib.Path, relative: str) -> str:
    try:
        return hashlib.sha256((platform / relative).read_bytes()).hexdigest()
    except OSError:
        return "unreadable"


def _version_of(relatives: list[str], platform: pathlib.Path, digest_of=None) -> str:
    """The digest of the files' contents, sorted, without their paths (module docstring)."""
    digest = hashlib.sha256()
    for part in sorted((digest_of or _digest)(platform, relative) for relative in relatives):
        digest.update(f"{part}\n".encode())
    return digest.hexdigest()


# The rule of what in a contract cannot change a row (root ADR-0647, #2163): the Gold code version's own.
REBUILD_CONTRACT = "infra/lakehouse/contracts/gold-panel-rebuild.contract.json"


def without_row_neutral(document, rule: dict, name: str):
    """`document` (the contract `name`) without its row-neutral fields, and without a mapping they
    alone filled, so moving a block out whole is no change either."""
    fields = set(rule.get("fields", {}).get(name, {}))
    keys = list(rule.get("keys", {}))

    def strip(node, path: str):
        if isinstance(node, list):
            return [strip(item, f"{path}[]") for item in node]
        if not isinstance(node, dict):
            return node
        kept = {}
        for key, value in node.items():
            at = f"{path}.{key}" if path else key
            if at in fields or (isinstance(value, str) and any(fnmatch.fnmatchcase(key, k) for k in keys)):
                continue
            inner = strip(value, at)
            if inner == {} and value != {}:
                continue
            kept[key] = inner
        return kept

    return strip(document, "")


def split(entry: str) -> tuple[str, str | None]:
    """A `platform_files` value as (its file, its JSON pointer or None): `file#/a/b` names the part of a contract at
    `/a/b` (RFC 6901), so one file can hold the contracts of a dataset and each lane count its own part."""
    file, mark, pointer = entry.partition("#")
    return file, (pointer if mark else None)


def resolve(document, pointer: str):
    """The value at JSON pointer `pointer` in `document`; KeyError, IndexError or TypeError when there is none."""
    value = document
    for part in pointer.split("/")[1:]:
        token = part.replace("~1", "/").replace("~0", "~")
        value = value[int(token)] if isinstance(value, list) else value[token]
    return value


@functools.cache
def _lane_digest(platform: pathlib.Path, relative: str, without: str | None = None) -> str:
    """A lane file's digest: its bytes', or for a JSON contract its content's without the row-neutral fields the
    rebuild contract declares (a description, a reason, a gate's number), so editing one re-runs no lane; `without`,
    a top-level field it counts without as well (a sliced lane's list, `lane_version`).

    A pointer (`file#/a/b`, `split`) counts that part alone, read as a contract named by the pointer's last field: a
    merged file that holds each old contract under its old file name gives the old file's digest."""
    file, pointer = split(relative)
    if not file.endswith(".json"):
        return _digest(platform, file) if pointer is None else "unreadable"
    try:
        document = json.loads((platform / file).read_text(encoding="utf-8"))
        rebuild = json.loads((platform / REBUILD_CONTRACT).read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, ValueError):
        return _digest(platform, file) if pointer is None else "unreadable"
    name = pathlib.PurePosixPath(file).name
    if pointer is not None:
        try:
            document = resolve(document, pointer)
        except (KeyError, IndexError, TypeError, ValueError):
            return "unreadable"
        name = pointer.rsplit("/", 1)[-1].replace("~1", "/").replace("~0", "~") or name
    rule = (rebuild.get("code_version") or {}).get("row_neutral") or {}
    kept = without_row_neutral(document, rule, name)
    if without is not None and isinstance(kept, dict):
        kept = {name: value for name, value in kept.items() if name != without}
    canonical = json.dumps(kept, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode()).hexdigest()


def lane_version(platform_files: list[str], platform: pathlib.Path = PLATFORM, slice_of=None) -> str | None:
    """An AWS lane's code version (root ADR-0635, coordinator 2026-12-03): the digest, as a job's, of its
    `platform_files` (config/aws-platform.contract.json) and the modules beside them they import, so a release that
    changes only those (the pairing rules, or a module of theirs) is a new version, and Dagster's
    code_version_changed() starts the lane's load. A gold-versions lane lists its build's own sources and the
    contracts they read (coordinator 2026-12-10, root ADR-0646), so a release that changes one build re-runs that
    lane alone; a Silver load lists the texts it derives rows with, and re-derives under the new version (root ADR-0120
    2026-12-10 addendum); a contract counts without its row-neutral fields (`_lane_digest`). A slice of a lane cut into slices
    (`slice_of`: the contract that lists them, the list's field, the slice's own entry; collect_lane.slices) counts
    that contract without the list and its own entry instead, so a source added to the list or changed in it re-runs
    that slice alone (coordinator 2026-12-10, root ADR-0646). Imports only, not the names a job's version follows: the pairing
    rules name the platform contract, the job list and the compose file, which change on nearly every release and
    would start the load on each; the lane's image carries the binary, which changes likewise. None for a lane that
    runs no release file."""
    if not platform_files:
        return None
    seen, todo = set(), sorted(platform_files)
    while todo:
        source = todo.pop()
        if source in seen:
            continue
        seen.add(source)
        if source.endswith(".py"):
            try:
                text = (platform / source).read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                continue
            todo.extend(sorted(_imported(platform, source, text) - seen))
    if slice_of is None:
        return _version_of(sorted(seen), platform, _lane_digest)
    contract, listed, entry = slice_of
    if contract not in seen:
        raise ValueError(f"{contract} lists the lane's slices but is none of its platform_files")
    shared = _version_of(sorted(seen), platform,
                         lambda root, relative: _lane_digest(root, relative, listed if relative == contract else None))
    own = json.dumps(entry, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(f"{shared}\0{own}".encode()).hexdigest()

