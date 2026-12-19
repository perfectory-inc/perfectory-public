#!/usr/bin/env python3
"""SSOT item 16: an environment variable name more than one reader spells is declared once.

The list is platforms/foundation-platform/config/environment-variable-naming.contract.json
`declared_names`; foundation-shared-kernel's build script makes settings::names / settings::prefixes
from it and the Dagster AWS package reads it through collect_lane.env_name. Refused:
  - a declared name written as a string in Rust or in the Dagster AWS package (it is a copy);
  - a FOUNDATION_PLATFORM_ name two Rust source files, or Rust and Python, spell without declaring it;
  - a declared name nothing reads any more.
"""
from __future__ import annotations

import json
import pathlib
import re
import subprocess
import sys

AREA = "platforms/foundation-platform"
CONTRACT = f"{AREA}/config/environment-variable-naming.contract.json"
LITERAL = re.compile(r'(?<!\\)"(FOUNDATION_PLATFORM_[A-Z0-9_]+)"')
NO_COPIES_PY = f"{AREA}/orchestration/foundation_dagster/"


def is_test(path: str) -> bool:
    return "/tests/" in path or path.endswith("tests.rs") or "/test_" in path or path.endswith("_test.py")


def main(root: pathlib.Path) -> int:
    declared = json.loads((root / CONTRACT).read_text(encoding="utf-8"))["declared_names"]
    names = set(declared["names"]) | set(declared["prefixes"])
    files = subprocess.run(["git", "-C", str(root), "ls-files", f"{AREA}/*.rs", f"{AREA}/*.py"],
                           check=True, capture_output=True, text=True).stdout.split()
    rust: dict[str, set[str]] = {}
    python: set[str] = set()
    read: set[str] = set()
    problems = []
    for path in files:
        text = (root / path).read_text(encoding="utf-8", errors="replace")
        spelled = set(LITERAL.findall(text))
        if path.endswith(".rs"):
            read |= {f"FOUNDATION_PLATFORM_{c}" for c in re.findall(r"settings::(?:names|prefixes)::([A-Z0-9_]+)", text)}
            for name in sorted(spelled & names):
                problems.append(f"{path}: spells {name}; name it as foundation_shared_kernel::settings::names::{name[20:]}")
            if not is_test(path):
                for name in spelled:
                    rust.setdefault(name, set()).add(path)
        else:
            read |= {f"FOUNDATION_PLATFORM_{c}" for c in re.findall(r'env_name\("([A-Z0-9_]+)"\)', text)}
            if path.startswith(NO_COPIES_PY):
                for name in sorted(spelled & names):
                    problems.append(f"{path}: spells {name}; read it as env_name(\"{name[20:]}\")")
            if not is_test(path):
                python |= spelled
                read |= spelled & names
    for name, where in sorted(rust.items()):
        if name not in names and (len(where) > 1 or name in python):
            problems.append(f"{name} is spelled in {', '.join(sorted(where))}{' and Python' if name in python else ''}; declare it in {CONTRACT} declared_names")
    for name in sorted(names - read):
        problems.append(f"{name} is declared but nothing reads it; drop it from {CONTRACT}")
    for p in problems:
        print(f"FAIL env-names-are-declared: {p}", file=sys.stderr)
    if not problems:
        print(f"OK env-names-are-declared: {len(names)} declared names")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parents[2])))
