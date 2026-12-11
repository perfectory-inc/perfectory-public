#!/usr/bin/env python3
"""A declared table's column change the Lakekeeper reconciler cannot make fails here, not at its deploy (root
ADR-0124, 2026-12-10 addendum).

  lakekeeper-migration-check.py [--root DIR] [--base SHA]

The reconciler holds every declared table to its contract and fails the apply on any drift (root ADR-0624 A6), so a
live table is the contract of the last apply, and each contract main carries since is one more step the next apply
takes. This judges the step from the base commit (--base, else CHANGE_SCOPE_BASE: the pull request's base, the merge
group's, or the pushed range's) to this tree; steps it allows one by one, the reconciler takes in one apply.

The reconciler takes a step in two ways (services/foundation-outbox-publisher/src/lakehouse_catalog_reconcile.rs):
it adds the optional primitive columns the contract declares, each at its declared place (the live columns keep their
order), it makes optional a required column the contract has optional (2026-12-11 addendum 4, Iceberg's
makeColumnOptional), and it makes again, empty, a table whose rebuild id (config/lakekeeper-prod.contract.json
reconciler.rebuild) changed. Any other change of a declared table's columns (a required one, a list or other nested one,
a changed type, an optional one made required, a removed, renamed or reordered one), and any change of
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
DEFINITIONS = f"{AREA}/definitions"
FAMILIES = f"{AREA}/infra/lakehouse/contracts"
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


def primitive(logical_type: str) -> bool:
    """Whether a column of `logical_type` is one Iceberg type with no field of its own (not a list, map or struct)."""
    return not logical_type.startswith(("array<", "list<", "map<", "struct<"))


def appended(before: list, after: list) -> bool:
    """Whether `after` is `before` in its order with optional primitive columns added at any place and required
    columns made optional: the change the reconciler makes itself (root ADR-0124, 2026-12-10 second addendum and
    2026-12-11 addendum 4)."""
    held = iter(before)
    pending = next(held, None)
    evolved = False
    for column in after:
        if column == pending:
            pending = next(held, None)
        elif pending is not None and column[:2] == pending[:2] and pending[2] and not column[2]:
            pending = next(held, None)
            evolved = True
        elif not column[2] and primitive(column[1]):
            evolved = True
        else:
            return False
    return evolved and pending is None


def refusals(base: dict, head: dict, base_rebuild: dict, head_rebuild: dict, declared: set[str],
             migrated: set[str], held: set[str] | None = None) -> list[str]:
    """What the next apply could not do: each declared table's change of columns that is not appended optional
    columns, or of its rows' rule, without a changed rebuild id; and each rebuild of an undeclared table or of
    migrated state. `held` is what the catalog held at the base (None: every declared table): a declared table it
    did not hold is made new from its contract, whatever an older contract under its name said (a by-PNU lane's
    takeover gives its versions table the Basin Gold's name, root ADR-0564 §6-4, ADR-0635 B5)."""
    found = []
    judged = declared if held is None else declared & held
    for table in sorted(head_rebuild):
        if table not in declared:
            found.append(f"{table}: a rebuild of a table the Lakekeeper declaration does not hold")
        if table in migrated:
            found.append(f"{table}: migrated state is never rebuilt from Bronze (its ids are served)")
    for table in sorted(judged & base.keys() & head.keys()):
        before, after = columns(base[table]), columns(head[table])
        changed = []
        if before != after and not appended(before, after):
            changed.append(f"columns {before} become {after} (the reconciler only adds optional primitive columns "
                           "and makes required ones optional, the live ones kept in their order)")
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


def held_at(root: Path, base: str) -> set[str]:
    """The tables the Lakekeeper declaration held at commit `base`, read from the commit, not generated again: the
    declaration's `tables` are the graph's `catalog: lakekeeper` tables (scripts/catalog/declared_definitions.py
    lakekeeper_declaration), which are its definitions' marked assets and every HUB family lane's Silver table
    (family_definitions marks them all, root ADR-0635 B2)."""
    def git(*args: str, stdin: bytes | None = None) -> bytes:
        shown = subprocess.run(["git", *args], cwd=root, input=stdin, capture_output=True, check=False)
        if shown.returncode != 0:
            raise SystemExit(f"lakekeeper-migration-check: git {args[0]} failed: "
                             f"{redact(shown.stderr.decode('utf-8', 'replace')).strip()}")
        return shown.stdout

    def documents(directory: str, matches) -> list[dict]:
        listed = git("ls-tree", base, "--", f"{directory}/").decode("utf-8").splitlines()
        blobs = [line.split("\t", 1)[0].split()[2] for line in listed if matches(line.split("\t", 1)[1].rsplit("/", 1)[-1])]
        batch, at, read = git("cat-file", "--batch", stdin="".join(f"{blob}\n" for blob in blobs).encode()), 0, []
        for _ in blobs:
            header_end = batch.index(b"\n", at)
            size = int(batch[at:header_end].split()[2])
            read.append(json.loads(batch[header_end + 1:header_end + 1 + size]))
            at = header_end + 1 + size + 1
        return read

    held = {asset["table_name"] for definition in documents(DEFINITIONS, lambda name: name.endswith(".definition.json"))
            for asset in definition.get("assets", []) if asset.get("catalog") == "lakekeeper" and asset.get("table_name")}
    families = documents(FAMILIES, lambda name: name.startswith("hub-lane-family-") and name.endswith(".v1.json"))
    return held | {f"silver.{lane.replace('-', '_')}" for family in families for lane in family["lanes"]}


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
                     set(head_catalog.get("migrated_state", {}).get("tables", {})), held_at(args.root, base))
    for line in found:
        print(f"lakekeeper-migration-check: {line}")
    print(f"lakekeeper-migration-check: {len(declared)} declared tables judged against {base[:9]}: "
          f"{len(found)} refused")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
