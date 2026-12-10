#!/usr/bin/env python3
"""A declared table's column change the Lakekeeper reconciler cannot make fails here, not at its deploy (root
ADR-0124, 2026-12-10 addendum).

  lakekeeper-migration-check.py [--root DIR] [--base SHA]

The reconciler holds every declared table to its contract and fails the apply on any drift (root ADR-0624 A6), so a
live table is the contract of the last apply, and each contract main carries since is one more step the next apply
takes. This judges the step from the base commit (--base, else CHANGE_SCOPE_BASE: the pull request's base, the merge
group's, or the pushed range's) to this tree; steps it allows one by one, the reconciler takes in one apply.

The reconciler takes a step in two ways (services/foundation-outbox-publisher/src/lakehouse_catalog_reconcile.rs):
it adds the optional columns the contract puts after the live ones, and it makes again, empty, a table whose rebuild
id (config/lakekeeper-prod.contract.json reconciler.rebuild) changed. Any other change of a declared table's columns
(a column between two others, a required one, a changed type or required, a removed or renamed one), and any change of
the rule its rows pile up under (root ADR-0286: the rows written under one rule are not rows of another; #2204 turned
an editions table into a latest-per-key one), must change the table's rebuild id in the same change. A rebuild names a declared table and never migrated state, whose ids are
served (config/lakekeeper-prod.contract.json migrated_state). With no base (a dispatched or scheduled run) it says so
and passes.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

AREA = "platforms/foundation-platform"
# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / AREA / "orchestration" / "dags"))
from redact import redact  # noqa: E402

CONTRACTS = f"{AREA}/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
CATALOG = f"{AREA}/config/lakekeeper-prod.contract.json"
DECLARATION = f"{AREA}/config/lakekeeper-declaration.v1.json"


def columns(contract: dict) -> list[tuple[str, str, bool]]:
    """A table contract's columns as the reconciler compares them: name, type and required, in order."""
    return [(column["name"], column["logical_type"], bool(column.get("required"))) for column in contract["columns"]]


def row_rule(contract: dict) -> tuple:
    """The rule the table's rows pile up under: its row_versions kind, edition column and groups, and a latest-per-key
    table's key and removal column. Which version a reader takes (`read`, `newest_first`, ties) is not one."""
    versions = contract.get("row_versions") or {}
    latest = contract.get("current_row_latest") or {}
    return (versions.get("kind"), versions.get("edition_column"), versions.get("per"), latest.get("key"),
            latest.get("removal_column"))


def appended(before: list, after: list) -> bool:
    """Whether `after` is `before` with optional columns after it: the change the reconciler makes itself."""
    added = after[len(before):]
    return bool(added) and after[:len(before)] == before and not any(required for _, _, required in added)


def refusals(base: dict, head: dict, base_rebuild: dict, head_rebuild: dict, declared: set[str],
             migrated: set[str]) -> list[str]:
    """What the next apply could not do: each declared table's change of columns that is not appended optional
    columns, or of its rows' rule, without a changed rebuild id; and each rebuild of an undeclared table or of
    migrated state."""
    found = []
    for table in sorted(head_rebuild):
        if table not in declared:
            found.append(f"{table}: a rebuild of a table the Lakekeeper declaration does not hold")
        if table in migrated:
            found.append(f"{table}: migrated state is never rebuilt from Bronze (its ids are served)")
    for table in sorted(declared & base.keys() & head.keys()):
        before, after = columns(base[table]), columns(head[table])
        changed = []
        if before != after and not appended(before, after):
            changed.append(f"columns {before} become {after} (the reconciler adds only optional columns after the "
                           "live ones)")
        if row_rule(base[table]) != row_rule(head[table]):
            changed.append(f"its rows' rule {row_rule(base[table])} becomes {row_rule(head[table])}")
        if not changed or (head_rebuild.get(table) and head_rebuild.get(table) != base_rebuild.get(table)):
            continue
        found.append(f"{table}: {'; '.join(changed)}: this change declares the table's rebuild (a new id under "
                     f"{CATALOG} reconciler.rebuild)")
    return found


def at_base(root: Path, base: str, path: str) -> dict | None:
    """The JSON file `path` at commit `base`, or None when the commit does not hold it."""
    shown = subprocess.run(["git", "show", f"{base}:{path}"], cwd=root, capture_output=True, text=True,
                           encoding="utf-8", check=False)
    if shown.returncode != 0:
        if "exists on disk, but not in" in shown.stderr or "does not exist in" in shown.stderr:
            return None
        raise SystemExit(f"lakekeeper-migration-check: git show {base}:{path} failed: {redact(shown.stderr).strip()}")
    return json.loads(shown.stdout)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--base", default=os.environ.get("CHANGE_SCOPE_BASE", ""))
    args = parser.parse_args(argv)
    base = args.base.strip()
    if not base or set(base) == {"0"}:
        print("lakekeeper-migration-check: no base commit to judge against; nothing judged")
        return 0
    declaration = args.root / DECLARATION
    if not declaration.exists():
        raise SystemExit(f"lakekeeper-migration-check: {DECLARATION} is generated: run scripts/ci/generate-declared.sh")
    declared = set(json.loads(declaration.read_text(encoding="utf-8"))["tables"])
    head_catalog = json.loads((args.root / CATALOG).read_text(encoding="utf-8"))
    base_catalog = at_base(args.root, base, CATALOG) or {}
    head = json.loads((args.root / CONTRACTS).read_text(encoding="utf-8"))["contracts"]
    base_contracts = (at_base(args.root, base, CONTRACTS) or {}).get("contracts", {})
    found = refusals(base_contracts, head, base_catalog.get("reconciler", {}).get("rebuild", {}),
                     head_catalog["reconciler"].get("rebuild", {}), declared,
                     set(head_catalog.get("migrated_state", {}).get("tables", {})))
    for line in found:
        print(f"lakekeeper-migration-check: {line}")
    print(f"lakekeeper-migration-check: {len(declared)} declared tables judged against {base[:9]}: "
          f"{len(found)} refused")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
