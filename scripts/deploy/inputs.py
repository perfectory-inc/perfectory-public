"""What a build or a plan reads, as one digest: scripts/deploy/images.py names an image by it, and
scripts/deploy/aws-stack.py plans a stack again only when it moved."""

from __future__ import annotations

import functools
import hashlib
import json
import os
import pathlib
import re
import sys
from typing import Callable

ROOT = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "ci"))
from change_scope import checkout_files  # noqa: E402

# What git tracks and what the declared definitions generate. What a step made in the checkout is neither, whatever its
# name: one job builds the images and others name them, each after steps of its own.
files = functools.cache(checkout_files)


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


def files_under(path: str, root: pathlib.Path) -> list[str]:
    """The files of `root`'s checkout that a path, a folder or a glob names."""
    if re.search(r"[*?{]", path):
        pattern = glob_pattern(path)
        return [each for each in files(root) if pattern.match(each)]
    folder = "" if path == "." else f"{path}/"
    return [each for each in files(root) if each == path or each.startswith(folder)]


def files_digest(paths: set[str], left_out: Callable[[str], bool] = lambda _: False) -> str:
    """The SHA-256 of every file the paths name but those left out, as this checkout holds them, by name and by whether it
    runs; a path that names nothing counts as missing."""
    found: dict[str, str] = {}
    for path in sorted(paths):
        names = [each for each in files_under(path, ROOT) if not left_out(each)]
        for each in names:
            runs = " runs" if os.access(ROOT / each, os.X_OK) else ""
            found[each] = hashlib.sha256((ROOT / each).read_bytes()).hexdigest() + runs
        if not names:
            found[path] = "missing"
    return hashlib.sha256(json.dumps(found, sort_keys=True).encode()).hexdigest()
