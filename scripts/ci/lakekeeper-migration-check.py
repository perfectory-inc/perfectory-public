#!/usr/bin/env python3
"""A declared table's column change the Lakekeeper reconciler cannot make fails here, not at its deploy.

  lakekeeper-migration-check.py [--root DIR] [--base SHA]

The reconciler holds every declared table to its contract and fails the apply on any drift, so a
live table is the contract of the last apply, and each contract main carries since is one more step the next apply
takes. This judges the step from the base commit (--base, else CHANGE_SCOPE_BASE: the pull request's base, the merge
group's, or the pushed range's) to this tree; steps it allows one by one, the reconciler takes in one apply.

The reconciler takes a step in two ways (services/foundation-outbox-publisher/src/lakehouse_catalog_reconcile.rs):
it adds the optional primitive columns the contract declares, each at its declared place (the live columns keep their
order), it makes optional a required column the contract has optional (2026-12-11 addendum 4, Iceberg's
makeColumnOptional), it gives the table the partitioning and order the contract declares, it removes a column the
contract dropped, required or not, that no partition spec reads (Iceberg's deleteColumn: the column's field id is never
given again), it renames the columns reconciler.renamed names
(renameColumn: the field id stays), and it starts the rebuild of a table whose rebuild id (config/lakekeeper-prod.contract.json
reconciler.rebuild) changed. A change of the rule a declared table's rows pile up under (the rows written
under one rule are not rows of another; #2204 turned an editions table into a latest-per-key one) must change the
table's rebuild id in the same change.

A rebuild is built on a branch of the same table and published by its writer's contract step (2026-12-15 addendum 5),
so it keeps the table's schema and needs that writer: any other change of a declared table's columns (a required one
added, a list or other nested one, a changed type, an optional one made required, a partition column
removed, a reordered one) is refused, rebuild or not, and a new rebuild id is refused for a table whose one writer is not an AWS load lane that runs
whole (no files, slices or task) with a data contract for the table. A rebuild names a declared table and never migrated
state, whose ids are served (config/lakekeeper-prod.contract.json migrated_state). With no base (a dispatched or
scheduled run) it says so and passes.

A removed column is refused while anything still reads it: its name, a whole word, in a tracked code file (Rust, Python,
SQL, TypeScript, JavaScript), dataset folder or definition. A name another table still declares says nothing of whose
column it is (`kind`), so for it only the places that name the table with the column count (together()). Code that names
the table elsewhere is not seen: mostly the table's own writer, which the contract holds to its columns.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from functools import partial
from pathlib import Path

AREA = "platforms/foundation-platform"
# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / AREA / "orchestration" / "redaction"))
from redact import redact  # noqa: E402
sys.path.insert(0, str(Path(__file__).resolve().parent))
import change_scope  # noqa: E402
import declared_definitions  # noqa: E402  (scripts/catalog, on the path change_scope set)

CONTRACTS = f"{AREA}/contracts/lakehouse/industrial_complex_lakehouse_contracts.json"
JOB_DEFINITIONS = f"{AREA}/jobs"
# Where the job definitions were at older commits (a base before the repository layout overhaul).
OLD_DEFINITIONS = (f"{AREA}/definitions", f"{AREA}/platform/definitions")
DATASETS = f"{AREA}/datasets"
FAMILIES = f"{AREA}/contracts/lakehouse"
CATALOG = f"{AREA}/config/lakekeeper-prod.contract.json"
DECLARATION = f"{AREA}/config/lakekeeper-declaration.v1.json"
PLATFORM = f"{AREA}/config/aws-platform.contract.json"
JOBS = f"{AREA}/orchestration/jobs.v1.json"
DATA_CONTRACTS = f"{AREA}/generated/data-contracts"
# Where the table contracts are declared, and with one the constant that code may name the table by.
TABLE_CONTRACTS = f"{AREA}/crates/lakehouse/lakehouse-domain/src"
# Where a reader of a column lives: code and the definitions consumers declare their reads in. A generated contract
# artifact, a data contract and a document name a column without reading it.
READER_FILES = ["*.rs", "*.py", "*.sql", "*.ts", "*.tsx", "*.js", f"{JOB_DEFINITIONS}/*.definition.json",
                f"{DATASETS}/*/dataset.definition.json"]
# A quoted text of a code file: a column's name, or SQL.
QUOTED = r'\bb?r(?P<hashes>#*)".*?"(?P=hashes)|"{3}.*?"{3}|"(?:\\.|[^"\\])*"'

# A statement that makes a table of every column of what it reads.
WHOLE_COPY = re.compile(r"\bAS\s+(?:SELECT\s+\*\s+)?FROM\b", re.IGNORECASE)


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


def dropped(before: list, after: list) -> list:
    """The columns of `before` that `after` does not name."""
    names = {column[0] for column in after}
    return [column for column in before if column[0] not in names]


def pinned(contract: dict) -> set[str]:
    """The columns a table contract's partition spec reads, by name (`truncate(2, pnu)`: pnu): a file is read by the
    spec it was written under, whatever the table's is now."""
    return {word for transform in contract.get("partition_spec") or []
            for word in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", transform)}


def appended(before: list, after: list, divided_by: set[str] = frozenset()) -> bool:
    """Whether `after` is `before` in its order with optional primitive columns added at any place, required
    columns made optional and columns no partition field reads (`divided_by`) removed: the change
    the reconciler makes itself."""
    removed = dropped(before, after)
    if any(column[0] in divided_by for column in removed):
        return False
    held = iter([column for column in before if column not in removed])
    pending = next(held, None)
    evolved = bool(removed)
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


def publishers(declaration: dict, platform: dict, contracts: set[str]) -> set[str]:
    """The tables whose rebuild their writer publishes (2026-12-15 addendum 5): each written (the declaration's write
    grant: one writer) by an AWS load lane that starts on its inputs and runs whole, no files, slices or task, so its
    run writes the branch and its contract step, which needs the table's data contract in `contracts`, publishes it
    (orchestration/foundation_dagster/lanes.py contract_definitions)."""
    lanes = platform["collect"]["lanes"]
    found = set()
    for job_id, grants in declaration["lanes"].items():
        lane = lanes.get(job_id)
        if lane is None or lane.get("started_by") != "inputs" or any(key in lane for key in ("files", "task")):
            continue
        found.update(table for table in grants.get("write", []) if table in contracts)
    return found


def together(path: str, text: str, names: set[str], column: str) -> bool:
    """Whether the file `path` says a table (one of `names`) and `column` together: in one read of a dataset.yaml or as
    the table's own column there, in one statement of a SQL file, in a definition (the column a whole value) or in one
    top-level item of code that quotes the column."""
    table = re.compile(rf"\b(?:{'|'.join(map(re.escape, names))})\b")
    if not table.search(text):
        return False
    # Not part of a hyphened word, nor a key of a JSON text.
    word = re.compile(rf'(?<![\w-]){re.escape(column)}(?![\w-]|\\?"\s*:)')
    if path.endswith(".sql"):
        said = re.sub(r"--[^\n]*", "", text)
        naming = [statement for statement in said.split(";") if table.search(statement)]
        # A table made of every column of this one hands them on to the statements after it.
        return any(word.search(said if WHOLE_COPY.search(statement) else statement) for statement in naming)
    if path.endswith(".json"):
        return bool(re.search(rf'"{re.escape(column)}"(?!\s*:)', text))
    # Comments go and each quoted text is put on one line, so a formatted file's next item is at the next margin.
    comment = "#" if path.endswith(".py") else "//"
    said = re.sub(rf'''(?P<quoted>{QUOTED})|'\\?"'|{comment}[^\n]*''',
                  lambda found: (found["quoted"] or "").replace("\n", " "), text, flags=re.DOTALL)
    return any(table.search(item) and any(word.search(quoted[0]) for quoted in re.finditer(QUOTED, item))
               for item in re.split(r"\n(?=[^\s)\]}])", said))


def given(definition: dict, names: set[str] | None, column: str) -> bool:
    """Whether the `definition` of a dataset folder reads `column` of a table (one of `names`; None: of any), its steps'
    reads too, or says of it what it can mean."""
    reads = (read for part in (definition, *definition.get("steps", {}).values()) for read in part.get("reads", {}).values()
             if "table" in read)
    own = (definition,) if definition.get("table") else ()
    return any(column in (*said.get("columns", ()), *said.get("as_written", ())) and (names is None or said["table"] in names)
               for said in (*own, *reads))


def readers(root: Path, column: str, table: str | None = None) -> list[str]:
    """The tracked code files and definitions that name `column`, a whole word: what still reads it. Of a column
    another table has too, `table` says whose is meant: the files that say the two together."""
    listed = subprocess.run(["git", "grep", "-l", "-w", "-F", "-e", column, "--", *READER_FILES], cwd=root,
                            capture_output=True, text=True, encoding="utf-8", check=False)
    if listed.returncode not in (0, 1):
        raise SystemExit(f"lakekeeper-migration-check: git grep failed: {redact(listed.stderr).strip()}")
    files = listed.stdout.split()

    def folders(names: set[str] | None) -> list[str]:
        held = declared_definitions.dataset_folders(root)["folders"].items()
        return [f"{DATASETS}/{place}/{declared_definitions.FOLDER_FILE}" for place, folder in held
                if given(folder["definition"], names, column)]

    if table is None:
        return files + folders(None)
    declared = "".join(path.read_text(encoding="utf-8") for path in sorted((root / TABLE_CONTRACTS).rglob("*.rs")))
    constants = re.findall(rf'(?:const|static) (\w+): LakehouseTableContract\b[^"]*"{re.escape(table)}"', declared)
    names = {table, f"{table}__current", *constants}
    return [path for path in files if together(path, (root / path).read_text(encoding="utf-8"), names, column)] + folders(names)


def refusals(base: dict, head: dict, base_rebuild: dict, head_rebuild: dict, declared: set[str],
             migrated: set[str], held: set[str] | None = None, published: set[str] | None = None,
             read=None, renamed: dict | None = None) -> list[str]:
    """What the next apply could not do: each declared table's change of columns that is not appended optional
    columns, rebuild or not, and each column it removes that something still reads (`read`, readers(): the files that
    read a column, of the table given when another table has the name too; None: every removed column is read); each
    change of its rows' rule without a changed rebuild id; and each rebuild of an
    undeclared table or of migrated state, and each new one no writer publishes (`published`, publishers(); None:
    every table). `held` is what the catalog held at the base (None: every declared table): a declared table it did
    not hold is made new from its contract, whatever an older contract under its name said (a by-PNU lane's takeover
    gives its versions table the Basin Gold's name)."""
    found = []
    judged = declared if held is None else declared & held
    for table in sorted(head_rebuild):
        if table not in declared:
            found.append(f"{table}: a rebuild of a table the Lakekeeper declaration does not hold")
        if table in migrated:
            found.append(f"{table}: migrated state is never rebuilt from Bronze (its ids are served)")
        if published is not None and table not in published and head_rebuild[table] != base_rebuild.get(table):
            found.append(f"{table}: a rebuild is built on a branch and published by its writer's contract step, and "
                         "the table's one writer is not an AWS load lane that runs whole (no files, slices or task) "
                         "with the table's data contract")
    for table in sorted(judged & base.keys() & head.keys()):
        before, after = columns(base[table]), columns(head[table])
        held = {column[0] for column in before}
        renames = {old: new for old, new in (renamed or {}).get(table.removesuffix("__current"), {}).items()
                   if new not in held}
        before = [(renames.get(column[0], column[0]), *column[1:]) for column in before]
        divided_by = {renames.get(name, name) for name in pinned(base[table])}
        if before != after and not appended(before, after, divided_by):
            found.append(f"{table}: columns {before} become {after}: the reconciler only adds optional primitive "
                         "columns, makes required ones optional and removes ones no partition field "
                         "reads, the live ones kept in their order, and a rebuild keeps the table's schema, since it "
                         "is built on a branch of the same table: make the change such an evolution, or give the "
                         "reconciler the evolution Iceberg allows (a rename, a type promotion)")
        for column in dropped(before, after):
            shared = any(column[0] in {named[0] for named in columns(head[other])} for other in head if other != table)
            still = [column[0]] if read is None else read(column[0], table if shared else None)
            if still:
                found.append(f"{table}: removes column {column[0]}, which {', '.join(still)} still reads: a column "
                             "is removed when nothing reads it")
        if row_rule(base[table]) == row_rule(head[table]) or (
                head_rebuild.get(table) and head_rebuild.get(table) != base_rebuild.get(table)):
            continue
        found.append(f"{table}: its rows' rule {row_rule(base[table])} becomes {row_rule(head[table])}: this change "
                     f"declares the table's rebuild (a new id under {CATALOG} reconciler.rebuild)")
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
    lakekeeper_declaration), which are its definitions' marked assets, every HUB family lane's Silver table
    (family_definitions marks them all) and the table of every dataset folder's lane (folder_definitions)."""
    def git(*args: str, stdin: bytes | None = None) -> bytes:
        shown = subprocess.run(["git", *args], cwd=root, input=stdin, capture_output=True, check=False)
        if shown.returncode != 0:
            raise SystemExit(f"lakekeeper-migration-check: git {args[0]} failed: "
                             f"{redact(shown.stderr.decode('utf-8', 'replace')).strip()}")
        return shown.stdout

    def documents(directory: str, matches) -> list[dict]:
        listed = git("ls-tree", "-r", base, "--", f"{directory}/").decode("utf-8").splitlines()
        blobs = [line.split("\t", 1)[0].split()[2] for line in listed if matches(line.split("\t", 1)[1].rsplit("/", 1)[-1])]
        batch, at, read = git("cat-file", "--batch", stdin="".join(f"{blob}\n" for blob in blobs).encode()), 0, []
        for _ in blobs:
            header_end = batch.index(b"\n", at)
            size = int(batch[at:header_end].split()[2])
            read.append(json.loads(batch[header_end + 1:header_end + 1 + size]))
            at = header_end + 1 + size + 1
        return read

    # A table node is named by the commit's contract artifact, its id the table name in kebab case (SSOT item 6,
    # declared_definitions.table_ids); a commit from before that writes `table_name` on the node.
    contracts = (at_base(root, base, CONTRACTS) or {}).get("contracts", {})
    named = {declared_definitions.kebab(table.replace(".", "-")): table for table in contracts}
    held = {asset.get("table_name") or named.get(asset.get("id"))
            for directory in (JOB_DEFINITIONS, *OLD_DEFINITIONS, DATASETS)
            for definition in documents(directory, lambda name: name.endswith(".definition.json"))
            for asset in definition.get("assets", []) if asset.get("catalog") == "lakekeeper"} - {None}
    families = documents(FAMILIES, lambda name: name.startswith("hub-lane-family-") and name.endswith(".v1.json"))
    held |= {entry.get("table", f"silver.{lane.replace('-', '_')}") for family in families for lane, entry in family["lanes"].items()}
    held |= {folder["table"] for folder in (at_base(root, base, declared_definitions.FOLDERS) or {"folders": {}})["folders"].values()
             if "lane" in folder}
    # A versioned table's current table is held with it, a family lane's too (declared_definitions.current_tables).
    return held | {contracts[table]["current_table"] for table in held if (contracts.get(table) or {}).get("current_table")}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--base", default=change_scope.scope_env()[1])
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
    contracts = {path.name.removesuffix(".odcs.yaml") for path in (args.root / DATA_CONTRACTS).glob("*.odcs.yaml")}
    platform = json.loads((args.root / PLATFORM).read_text(encoding="utf-8"))
    platform["collect"]["lanes"].update(declared_definitions.dataset_folders(args.root)["lanes"])
    # What starts a lane is its job's started_by, said by its definition only (SSOT item 5): the generated job list's.
    listed = json.loads((args.root / JOBS).read_text(encoding="utf-8"))
    started = {job["id"]: job.get("started_by") for job in listed.get("aws_jobs", [])}
    for job_id, lane in platform["collect"]["lanes"].items():
        if started.get(job_id) is not None:
            lane["started_by"] = started[job_id]
    published = publishers(json.loads(declaration.read_text(encoding="utf-8")), platform, contracts)
    found = refusals(base_contracts, head, base_catalog.get("reconciler", {}).get("rebuild", {}),
                     head_catalog["reconciler"].get("rebuild", {}), declared,
                     set(head_catalog.get("migrated_state", {}).get("tables", {})), held_at(args.root, base), published,
                     partial(readers, args.root), head_catalog["reconciler"].get("renamed"))
    for line in found:
        print(f"lakekeeper-migration-check: {line}")
    print(f"lakekeeper-migration-check: {len(declared)} declared tables judged against {base[:9]}: "
          f"{len(found)} refused")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
