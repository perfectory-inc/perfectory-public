#!/usr/bin/env python3
"""The scale ledger (docs/scale-ledger.md) is the one list of what is small for today's scale.

A code or contract comment points at a row with `scale-ledger S07`. Every pointed row must exist, row
numbers are unique, and every repository path a row's location column names must exist, so neither the
pointers nor the ledger can go stale without failing here.
"""
from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

LEDGER = "docs/scale-ledger.md"
ROW = re.compile(r"^\| (S\d+) \|(.*)\|\s*$", re.M)
POINTER = re.compile(r"scale-ledger (S\d+)")
LOCATION = re.compile(r"`([^`\s]+/[^`\s]*)`")


def check(root: Path) -> list[str]:
    errors: list[str] = []
    ledger = root / LEDGER
    if not ledger.is_file():
        return [f"{LEDGER} is missing"]
    rows: dict[str, str] = {}
    for number, cells in ROW.findall(ledger.read_text(encoding="utf-8")):
        if number in rows:
            errors.append(f"{LEDGER}: row {number} appears twice")
        rows[number] = cells
        for path in LOCATION.findall(cells.rsplit("|", 1)[-1]):
            if not (root / path).exists():
                errors.append(f"{LEDGER}: row {number} names {path}, which is not in the repository")
    if not rows:
        errors.append(f"{LEDGER}: no rows")
    found = subprocess.run(["git", "-C", str(root), "grep", "-I", "-n", "-E", r"scale-ledger S[0-9]+", "--", ".",
                            f":!{LEDGER}"], stdout=subprocess.PIPE, text=True, encoding="utf-8", check=False)
    if found.returncode not in (0, 1):
        return errors + [f"git grep failed (exit {found.returncode}); its own message is above"]
    for line in found.stdout.splitlines():
        for number in POINTER.findall(line):
            if number not in rows:
                errors.append(f"{line.split(':', 2)[0]}:{line.split(':', 2)[1]} points at {number}, which {LEDGER} does not have")
    return errors


def main() -> int:
    root = Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).resolve().parents[2])
    errors = check(root)
    for error in errors:
        print(f"FAIL scale-ledger: {error}", file=sys.stderr)
    if errors:
        print("FAIL scale-ledger: add the row to docs/scale-ledger.md or fix the pointer or path", file=sys.stderr)
        return 1
    print("OK scale-ledger")
    return 0


if __name__ == "__main__":
    sys.exit(main())
