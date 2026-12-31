"""What a build or a plan reads, as one digest: scripts/deploy/images.py names an image by it, and
scripts/deploy/aws-stack.py plans a stack again only when it moved."""

from __future__ import annotations

import hashlib
import json
import os
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]
# Below these a tool keeps what it made, never what anyone wrote.
NOT_INPUTS = {".terraform", ".build", "__pycache__", "node_modules", "dist"}


def glob_pattern(glob: str) -> re.Pattern:
    """OpenTofu fileset's glob (`*`, `**`, `?`, `{a,b}`) as a whole-path pattern."""
    out, at = "", 0
    while at < len(glob):
        if glob.startswith("**/", at):
            out, at = out + "(?:.*/)?", at + 3
        elif glob.startswith("**", at):
            out, at = out + ".*", at + 2
        elif glob[at] == "*":
            out, at = out + "[^/]*", at + 1
        elif glob[at] == "?":
            out, at = out + "[^/]", at + 1
        elif glob[at] == "{":
            end = glob.index("}", at)
            out, at = out + "(?:" + "|".join(re.escape(part) for part in glob[at + 1:end].split(",")) + ")", end + 1
        else:
            out, at = out + re.escape(glob[at]), at + 1
    return re.compile(out + r"\Z")


def files_digest(paths: set[str]) -> str:
    """The SHA-256 of every file the paths name, as this checkout holds them (generated files included: several are
    generated, never committed), by name and by whether it runs; a path that names nothing counts as missing."""
    found: dict[str, str] = {}
    for path in sorted(paths):
        wild = re.search(r"[*?{]", path)
        start = ROOT / (path[:path.rfind("/", 0, wild.start()) + 1] if wild else path)
        names = [start] if start.is_file() else sorted(p for p in start.rglob("*") if p.is_file()) if start.is_dir() else []
        if wild:
            pattern = glob_pattern(path)
            names = [p for p in names if pattern.match(p.relative_to(ROOT).as_posix())]
        names = [p for p in names if not NOT_INPUTS & set(p.relative_to(ROOT).parts)]
        for each in names:
            runs = " runs" if os.access(each, os.X_OK) else ""
            found[each.relative_to(ROOT).as_posix()] = hashlib.sha256(each.read_bytes()).hexdigest() + runs
        if not names:
            found[path] = "missing"
    return hashlib.sha256(json.dumps(found, sort_keys=True).encode()).hexdigest()
