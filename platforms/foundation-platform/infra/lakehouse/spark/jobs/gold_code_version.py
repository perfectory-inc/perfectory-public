"""The code version a Gold commit was built by (root ADR-0321, the ADR-0191 §5 `build-source-sha256`).

A Gold producer's rows are a function of its Silver pins and its code. The pins are recorded on every
commit (gold_rebuild.SOURCE_SNAPSHOTS_PROPERTY); this records the code beside them, so the planner
rebuilds when either changes, as a Bazel action key covers both its inputs and its command.

The code is the call graph the producer script runs, at the level of top-level symbols (dbt's
`state:modified.body` per model, Bazel's per-action inputs), not whole modules:

- It starts at what `spark <producer>.py` executes: the script's top-level statements (its
  `if __name__ == "__main__":` block calls `main`).
- A symbol is a top-level function, class (with all its methods: a method call through an instance
  is not resolvable statically, so a reached class counts whole) or assignment of a module in this
  directory. From each reached symbol it follows every name it uses that resolves to another
  symbol: of its own module, of a module it imports (`import x` then `x.f`, or `from x import f`),
  at any depth, deferred imports included. A module used as a value (`getattr(x, name)`) counts
  whole. A module's other top-level statements (a loop filling a registry) count whenever any of
  its symbols is reached; another module's `if __name__ == "__main__":` block does not.
- A name bound to a module outside this directory (`F` for `pyspark.sql.functions`) counts as the
  binding itself, so pointing it elsewhere is a change.
- Every JSON contract a reached symbol names as a string constant, under `infra/lakehouse/contracts/`
  or `config/`, counts too.

A symbol is hashed as its syntax tree without docstrings and without function argument and return
annotations, so a comment, docstring, annotation or formatting change is not a code change, and
neither is any change to a function the producer never reaches (another producer's, a CLI helper's);
JSON is hashed as its canonical form.

The rebuild contract's `code_version` (contracts/gold-panel-rebuild.contract.json) narrows it:
- `plumbing_modules`: modules that cannot change a row (the planner, the Spark session settings),
  with the reason; nothing of theirs is followed.
- `plumbing_symbols`: `module.symbol`s a full build never runs or that only land its rows unchanged
  (the incremental merge machinery and its dependency maps, held to the full build by the parity
  sample and the incremental == full tests, root ADR-0180 §4), with the reason; nothing of theirs is
  followed either. The version is the identity of the full build, the function from pins to rows.
- `scoped_contracts`: a registry many tables share (every table's columns, every by-PNU lane) counts
  only at the entries this table reads: the parts it `keep`s, and under each `entries` path the
  entries its selector picks: `tables` (the Gold table and its inputs) or `lanes` (the by-PNU lanes
  whose Gold is the table, or whose host panel is and which have no producer of their own). An edit to another table's entry is not this table's code.
  `row_neutral_fields` names fields of those entries that cannot change a row, each with its reason
  (a kind line's `versions_table`, root ADR-0564 §6-1): they are left out of the hash. A field only
  some code reads is `{"reason": ..., "unless_reached": "<module>.<symbol>"}`: left out while the
  producer's call graph does not reach that symbol, hashed once it does (a table contract's rendered
  `current_rows_sql`, read by `platform_contracts.current_rows_sql` and the Rust and Dagster readers;
  2026-11-13 #1385 added it to every versioned entry and on 11-16/17 gold.parcel_real_transaction was
  rebuilt whole for it, though its producer derives current rows from `current_row_latest`).

The value is JSON `{"sha256": <of the whole>, "parts": {<path>[::<symbol>]: <sha256 prefix>},
"scheme": <id of the rules>, "blobs": {<path>: <git blob id>}}`: the planner names the symbols and
contracts that changed.

INTERIM (2026-11-19, until the ADR that retires this module for Dagster's own code_version): a change
to the rules themselves (this module, or the contract's `code_version` section) is not a code change.
`scheme` is derived from both; `blobs` are the git blob ids of every file the version read. When the
scheme differs and every file is byte for byte the one the recorded version read, the code that built
the Gold is the code that would build it now, and `same` says so: the Gold is not rebuilt for being
measured differently. 2026-11-18 15a4f570 left `current_rows_sql` out of the hash; the changed hash
rebuilt gold.parcel_panel whole (39,861,511 rows in 4,796 s, changed_keys=0) and every other Gold that
read that entry. A value recorded before this field exists has no blobs and is compared as before.

Row-neutral fields (root ADR-0647, 2026-12-09): an acceptance gate's number, a description and a reason
are read by a gate, a reviewer or a validation, never into a row, so an edit to one, or moving one out
of a contract, is not the table's code. The contract's `code_version.row_neutral` declares them for
every contract: `keys`, a prose key (a name or `*suffix`) whose string value is left out at any
depth, and `fields`, a contract's dotted paths, any value. The hash still covers them, so declaring
one moves no recorded version. The value records beside `parts` the `row_parts` of every contract
that holds one: its hash without them, and without a mapping they alone filled. When both values carry
`row_parts`, a contract is compared by them. So a field leaves a contract in two steps: declared, until
every Gold that hashes the contract has committed once; then removed together with its declaration.
A value recorded before `row_parts` compares its contracts as hashed.
"""
from __future__ import annotations

import ast
import fnmatch
import hashlib
import json
import sys
from pathlib import Path
from typing import Any, Iterable

PROPERTY = "foundation.build-source-sha256"
JOBS = Path(__file__).resolve().parent
LAKEHOUSE = JOBS.parents[1]
PLATFORM = JOBS.parents[3]
CONTRACT_DIRS = (LAKEHOUSE / "contracts", PLATFORM / "config")
PART_DIGITS = 16
SELECTORS = ("tables", "lanes")
# The part a module's top-level statements other than its symbols are hashed under.
MODULE_STATEMENTS = "<module>"
WHOLE = "*"


def _normalized(tree: ast.AST) -> ast.AST:
    """`tree` without docstrings and without function argument and return annotations."""
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            body = node.body
            if body and isinstance(body[0], ast.Expr) and isinstance(body[0].value, ast.Constant) \
                    and isinstance(body[0].value.value, str):
                node.body = body[1:] or [ast.Pass()]
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            node.returns = None
        if isinstance(node, ast.arg):
            node.annotation = None
    return tree


def _is_main_block(node: ast.stmt) -> bool:
    test = getattr(node, "test", None)
    return (isinstance(node, ast.If) and isinstance(test, ast.Compare) and isinstance(test.left, ast.Name)
            and test.left.id == "__name__")


class Module:
    """One module of the jobs directory: its symbols, import bindings and other statements."""

    def __init__(self, name: str, path: Path) -> None:
        self.name, self.path = name, path
        tree = _normalized(ast.parse(path.read_text(encoding="utf-8")))
        self.symbols: dict[str, list[ast.AST]] = {}
        self.bindings: dict[str, tuple[str, str | None]] = {}  # alias -> (module, attribute or None)
        self.statements: list[ast.stmt] = []
        self.main_block: list[ast.stmt] = []
        for node in tree.body:
            self._bind_imports(node)
            names = self._defines(node)
            if names:
                for name_ in names:
                    self.symbols.setdefault(name_, []).append(node)
            elif _is_main_block(node):
                self.main_block.append(node)
            elif not isinstance(node, (ast.Import, ast.ImportFrom)):
                self.statements.append(node)
        # Imports inside functions (deferred) bind for the whole module: a name resolves to them too.
        for node in ast.walk(tree):
            self._bind_imports(node)

    def _bind_imports(self, node: ast.AST) -> None:
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.asname:
                    self.bindings.setdefault(alias.asname, (alias.name, None))
                else:
                    top = alias.name.split(".")[0]
                    self.bindings.setdefault(top, (top, None))
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            for alias in node.names:
                if alias.name == "*":
                    self.bindings.setdefault(f"*{node.module}", (node.module, WHOLE))
                else:
                    self.bindings.setdefault(alias.asname or alias.name, (node.module, alias.name))

    @staticmethod
    def _defines(node: ast.stmt) -> list[str]:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            return [node.name]
        targets = node.targets if isinstance(node, ast.Assign) else \
            [node.target] if isinstance(node, (ast.AnnAssign, ast.AugAssign)) else []
        names = [n.id for t in targets for n in ast.walk(t) if isinstance(n, ast.Name)]
        # Only a plain binding names a symbol; `D[k] = v` is a statement of the module.
        return names if targets and all(isinstance(t, (ast.Name, ast.Tuple, ast.List)) for t in targets) else []

    def references(self, nodes: list[ast.AST]) -> tuple[set[tuple[str, str]], set[str]]:
        """((module, symbol) the nodes use, JSON names they mention). `symbol` is WHOLE for a module
        used as a value; the module is this one for a name it defines."""
        used: set[tuple[str, str]] = set()
        contracts: set[str] = set()
        module_aliases = {alias for alias, (_, attribute) in self.bindings.items() if attribute is None}

        def visit(node: ast.AST) -> None:
            if isinstance(node, ast.Attribute) and isinstance(node.value, ast.Name) \
                    and node.value.id in module_aliases and node.value.id not in self.symbols:
                used.add((self.bindings[node.value.id][0], node.attr))
                return
            if isinstance(node, ast.Name):
                if node.id in self.symbols:
                    used.add((self.name, node.id))
                elif node.id in self.bindings:
                    module, attribute = self.bindings[node.id]
                    used.add((module, attribute or WHOLE))
                    used.add((self.name, f"import:{node.id}"))
            elif isinstance(node, ast.Constant) and isinstance(node.value, str) and node.value.endswith(".json") \
                    and "/" not in node.value and "{" not in node.value:
                contracts.add(node.value)
            for child in ast.iter_child_nodes(node):
                visit(child)

        for node in nodes:
            visit(node)
        for alias, (module, attribute) in self.bindings.items():
            if attribute == WHOLE:
                used.add((module, WHOLE))
        return used, contracts


def settings(contract: dict[str, Any], jobs: Path = JOBS,
             contract_dirs: tuple[Path, ...] = CONTRACT_DIRS) -> dict[str, Any]:
    """The rebuild contract's `code_version`, checked: {"plumbing": {...}, "scoped": {...}, ...}."""
    declared = contract.get("code_version") or {}
    plumbing = declared.get("plumbing_modules", {})
    if not (isinstance(plumbing, dict) and all(isinstance(w, str) and w.strip() for w in plumbing.values())):
        raise ValueError("code_version.plumbing_modules must map each module to why it cannot change a row")
    missing = sorted(name for name in plumbing if not (jobs / f"{name}.py").is_file())
    if missing:
        raise ValueError(f"code_version.plumbing_modules names modules that do not exist: {missing}")
    symbols = declared.get("plumbing_symbols", {})
    if not (isinstance(symbols, dict) and all(isinstance(w, str) and w.strip() for w in symbols.values())):
        raise ValueError("code_version.plumbing_symbols must map each module.symbol to why it cannot change a "
                         "full build's rows")
    absent = sorted(qualified for qualified in symbols if "." not in qualified
                    or not (jobs / f"{qualified.split('.')[0]}.py").is_file()
                    or qualified.split(".", 1)[1] not in Module(qualified.split(".")[0],
                                                                jobs / f"{qualified.split('.')[0]}.py").symbols)
    if absent:
        raise ValueError(f"code_version.plumbing_symbols names symbols that do not exist: {absent}")
    scoped = declared.get("scoped_contracts", {})
    for name, rule in scoped.items():
        entries = rule.get("entries", {}) if isinstance(rule, dict) else None
        if not (isinstance(entries, dict) and set(entries.values()) <= set(SELECTORS)
                and isinstance(rule.get("keep", []), list) and str(rule.get("reason", "")).strip()):
            raise ValueError(f"code_version.scoped_contracts.{name} needs `entries` (path -> one of {SELECTORS}), "
                             "an optional `keep` list and its reason")
        left_out = rule.get("row_neutral_fields", {})

        def declared(why: Any) -> bool:
            if isinstance(why, str):
                return bool(why.strip())
            return (isinstance(why, dict) and set(why) == {"reason", "unless_reached"}
                    and str(why["reason"]).strip() != ""
                    and isinstance(why["unless_reached"], str) and why["unless_reached"].count(".") == 1
                    and (jobs / f"{why['unless_reached'].split('.')[0]}.py").is_file())
        if not (isinstance(left_out, dict) and all(declared(w) for w in left_out.values())):
            raise ValueError(f"code_version.scoped_contracts.{name}.row_neutral_fields must map each entry field "
                             "to why it cannot change a row (or {reason, unless_reached: <module>.<symbol>} "
                             "of a module that exists)")
    return {"plumbing": plumbing, "plumbing_symbols": symbols, "scoped": scoped,
            "row_neutral": _row_neutral((contract.get("code_version") or {}).get("row_neutral"), contract_dirs)}


def _row_neutral(declared: Any, contract_dirs: tuple[Path, ...]) -> dict[str, Any]:
    """`code_version.row_neutral`, checked: each key and field with its reason, each field in its contract."""
    if not declared:
        return {"keys": {}, "fields": {}}
    keys, fields = declared.get("keys", {}), declared.get("fields", {})

    def reasoned(names: Any) -> bool:
        return isinstance(names, dict) and all(isinstance(why, str) and why.strip() for why in names.values())

    if not (str(declared.get("reason", "")).strip() and reasoned(keys) and isinstance(fields, dict)
            and all(reasoned(paths) for paths in fields.values())):
        raise ValueError("code_version.row_neutral needs its reason, `keys` (a key or *suffix -> why it cannot "
                         "change a row) and `fields` (contract -> dotted path -> why)")
    for name, paths in fields.items():
        found = [directory / name for directory in contract_dirs if (directory / name).is_file()]
        if not found:
            raise ValueError(f"code_version.row_neutral.fields names a contract that does not exist: {name}")
        document = json.loads(found[0].read_text(encoding="utf-8"))
        absent = sorted(path for path in paths if not _holds(document, path))
        if absent:
            raise ValueError(f"code_version.row_neutral.fields.{name} names fields the contract does not hold "
                             f"(a field's declaration leaves with the field): {absent}")
    return {"keys": keys, "fields": fields}


def _holds(document: Any, path: str) -> bool:
    *parents, last = path.split(".")
    for part in parents:
        document = document.get(part) if isinstance(document, dict) else None
    return isinstance(document, dict) and last in document


def without_row_neutral(document: Any, rule: dict[str, Any], name: str) -> Any:
    """`document` (the contract `name`) without its row-neutral fields, and without a mapping they
    alone filled, so moving a block out whole is no change either."""
    fields = set(rule.get("fields", {}).get(name, {}))
    keys = list(rule.get("keys", {}))

    def strip(node: Any, path: str) -> Any:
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


def _at(document: Any, path: str) -> Any:
    for part in path.split("."):
        document = document.get(part) if isinstance(document, dict) else None
    return document


def _picks(selector: str, key: str, entry: Any, table: str, tables: set[str]) -> bool:
    if selector == "tables":
        return key in tables
    from by_pnu_kinds import HOST_PANELS
    entry = entry if isinstance(entry, dict) else {}
    # A kind with its own producer shares its host panel's lane but is no section of it (root ADR-0287):
    # the panel never reads its line (2026-11-09 18:49Z: adding parcel-nearby rebuilt gold.parcel_panel
    # whole, 8,679 s, and every lane's cut-over waited for the rebuild lock).
    host_panel = HOST_PANELS.get(entry.get("host")) if entry.get("producer") is None else None
    return table in {entry.get("gold_table"), "gold." + key.replace("-", "_"), host_panel}


def _scoped(document: Any, rule: dict[str, Any], table: str, tables: set[str],
            reached: set[str] = frozenset()) -> dict[str, Any]:
    kept = {path: _at(document, path) for path in rule.get("keep", [])}
    for path, selector in rule["entries"].items():
        found = _at(document, path) or {}
        neutral = {field for field, why in rule.get("row_neutral_fields", {}).items()
                   if not (isinstance(why, dict) and why["unless_reached"] in reached)}
        kept[path] = {k: {f: x for f, x in v.items() if f not in neutral} if neutral and isinstance(v, dict) else v
                      for k, v in sorted(found.items()) if _picks(selector, k, v, table, tables)}
    return kept


def _digest(nodes: list[ast.AST]) -> str:
    return hashlib.sha256("\n".join(ast.dump(node) for node in nodes).encode()).hexdigest()


def parts(producer: str, config: dict[str, Any], table: str, inputs: Iterable[str], jobs: Path = JOBS,
          contract_dirs: tuple[Path, ...] = CONTRACT_DIRS, root: Path = PLATFORM,
          start: str | None = None) -> dict[str, str]:
    """{part: sha256} of the code `producer` builds `table` from `inputs` with: each reached symbol as
    `<path relative to the platform>::<symbol>`, each contract as its path. With `start`, the code
    one function of `producer` reaches instead of what its script runs (a migration backfill,
    release_changes.py, root ADR-0437)."""
    return measured(producer, config, table, inputs, jobs, contract_dirs, root, start)[0]


def measured(producer: str, config: dict[str, Any], table: str, inputs: Iterable[str], jobs: Path = JOBS,
             contract_dirs: tuple[Path, ...] = CONTRACT_DIRS, root: Path = PLATFORM,
             start: str | None = None) -> tuple[dict[str, str], dict[str, str]]:
    """(`parts`, {contract: sha256 without its row-neutral fields})."""
    plumbing, scoped = config["plumbing"], config["scoped"]
    neutral = config.get("row_neutral") or {}
    rows: dict[str, str] = {}
    left_out = set(config.get("plumbing_symbols", {}))
    modules: dict[str, Module | None] = {}

    def module(name: str) -> Module | None:
        if name not in modules:
            path = jobs / f"{name}.py"
            reachable = path.is_file() and (name == producer or name not in plumbing)
            modules[name] = Module(name, path) if reachable else None
        return modules[name]

    found: dict[str, str] = {}
    contracts: set[str] = set()
    queue: list[tuple[str, str]] = [(producer, start or MODULE_STATEMENTS)]
    seen: set[tuple[str, str]] = set()
    while queue:
        name, symbol = queue.pop()
        if (name, symbol) in seen or f"{name}.{symbol}" in left_out:
            continue
        seen.add((name, symbol))
        source = module(name)
        if source is None:
            continue
        where = source.path.relative_to(root).as_posix()
        if symbol == WHOLE:
            queue.extend((name, s) for s in source.symbols)
            queue.append((name, MODULE_STATEMENTS))
            continue
        if symbol == MODULE_STATEMENTS:
            nodes = source.statements + (source.main_block if name == producer and start is None else [])
        elif symbol.startswith("import:"):
            alias = symbol.split(":", 1)[1]
            found[f"{where}::{symbol}"] = hashlib.sha256(repr(source.bindings[alias]).encode()).hexdigest()
            continue
        elif symbol in source.symbols:
            nodes = source.symbols[symbol]
            # Any symbol of a module brings the statements that run when it is imported.
            queue.append((name, MODULE_STATEMENTS))
        elif symbol in source.bindings:
            # A name the module re-exports from its own import.
            module_name, attribute = source.bindings[symbol]
            queue.append((module_name, attribute or WHOLE))
            continue
        else:
            continue
        if nodes:
            found[f"{where}::{symbol}"] = _digest(nodes)
        used, named = source.references(nodes)
        queue.extend(used)
        contracts |= named
    for name in sorted(contracts):
        for directory in contract_dirs:
            path = directory / name
            if path.is_file():
                document = json.loads(path.read_text(encoding="utf-8"))
                row_view = without_row_neutral(document, neutral, name)
                if name in scoped:
                    reached = {f"{part.rsplit('/', 1)[-1].split('.py::')[0]}.{part.split('::', 1)[1]}"
                               for part in found if "::" in part}
                    document = _scoped(document, scoped[name], table, {table, *inputs}, reached)
                    row_view = _scoped(row_view, scoped[name], table, {table, *inputs}, reached)
                where = path.relative_to(root).as_posix()
                found[where], rows[where] = _canonical_digest(document), _canonical_digest(row_view)
    return found, rows


def _canonical_digest(document: Any) -> str:
    canonical = json.dumps(document, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(canonical.encode()).hexdigest()


def git_blob(path: Path) -> str:
    """The file's git blob id (`git hash-object`): the same bytes have the same id on every host."""
    data = path.read_bytes()
    return hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest()


def scheme(config: dict[str, Any]) -> str:
    """The id of the rules a version is measured by: this module and the contract's settings."""
    rules = git_blob(Path(__file__)) + json.dumps(config, sort_keys=True, ensure_ascii=False)
    return hashlib.sha256(rules.encode()).hexdigest()[:PART_DIGITS]


def value(producer: str, config: dict[str, Any], table: str, inputs: Iterable[str], **paths: Any) -> str:
    hashed, rows = measured(producer, config, table, inputs, **paths)
    whole = hashlib.sha256(json.dumps(hashed, sort_keys=True).encode()).hexdigest()
    root = paths.get("root", PLATFORM)
    files = sorted({name.split("::", 1)[0] for name in hashed})
    return json.dumps({"sha256": whole, "parts": {k: v[:PART_DIGITS] for k, v in sorted(hashed.items())},
                       "row_parts": {k: v[:PART_DIGITS] for k, v in sorted(rows.items()) if v != hashed[k]},
                       "scheme": scheme(config), "blobs": {f: git_blob(root / f) for f in files}},
                      sort_keys=True, separators=(",", ":"))


def remeasured(recorded: str, current: str) -> bool:
    """The rules changed and nothing they read did: every file is the one the recorded version read."""
    old, new = json.loads(recorded), json.loads(current)
    return ("blobs" in old and old.get("scheme") != new.get("scheme")
            and old["blobs"] == new.get("blobs"))


def changed_parts(recorded: str, current: str) -> list[str]:
    """The symbols and contracts whose hash differs (or that one side lacks) between two values; a
    contract by its hash without its row-neutral fields when both values record it so."""
    if remeasured(recorded, current):
        return []
    old, new = json.loads(recorded), json.loads(current)
    before, after = old.get("parts", {}), new.get("parts", {})
    if "row_parts" in old and "row_parts" in new:
        before, after = {**before, **old["row_parts"]}, {**after, **new["row_parts"]}
    return sorted(name for name in set(before) | set(after) if before.get(name) != after.get(name))


def same(recorded: str, current: str) -> bool:
    return json.loads(recorded)["sha256"] == json.loads(current)["sha256"] or not changed_parts(recorded, current)


def table_name(table: str) -> str:
    """`gold.t` of a table name as a producer writes it (`` `r2`.`gold`.`t` ``, `r2.gold.t`, `gold.t`)."""
    return ".".join(table.replace("`", "").split(".")[-2:])


def of_running_producer(table: str, inputs: Iterable[str]) -> str | None:
    """The code version of the producer this process runs (`spark <producer>.py`) building `table`
    from `inputs`, or None when the entry point is not a producer of this directory (a test runner)."""
    main = getattr(sys.modules.get("__main__"), "__file__", None)
    if main is None or Path(main).resolve().parent != JOBS:
        return None
    from gold_rebuild import CONTRACT_PATH
    config = settings(json.loads(CONTRACT_PATH.read_text(encoding="utf-8")))
    return value(Path(main).stem, config, table_name(table), inputs)
