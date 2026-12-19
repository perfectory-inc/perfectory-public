#!/usr/bin/env python3
"""An acceptance gate's numbers live in its one list and nowhere else (root ADR-0647).

`platforms/foundation-platform/infra/lakehouse/contracts/acceptance-gates.contract.json` declares every bound
that accepts or refuses data as one ODCS v3.1.0 DataQuality entry (`type: custom`, `engine: foundation`), its
numbers in `implementation.thresholds` (one ODCS operator each) and `implementation.arguments`, every number
with its unit and reason. This checker holds three things:

1. The list's shape: only ODCS DataQuality keys, a unique snake_case id, a dimension ODCS names, an
   `implementation` naming the files that read the gate (`evaluatedBy`), and on every threshold exactly one
   numeric ODCS operator, a measure, a unit and a reason; on every argument a numeric value, a unit and a reason;
   the tables the gate is a check of (`tables`), when it names any, a sorted list without repeats.
2. The list and the code agree: every `evaluatedBy` file exists and names the gate's id, and every declared
   number's name is written in one of them (a number no code reads is a dead declaration). A gate whose
   thresholds are one per key (`implementation.keyedBy`) is read by the key: each of its threshold names is a key
   of the list `KEY_SOURCES` names for that kind (`table`: a table of the lakehouse contracts), or its `default`
   (the one for any other key). Every table a gate
   is a check of is a table of the lakehouse contracts, and no definition declares a gate's check itself (its
   `asset_checks`): both code locations declare it on the tables the list names (root ADR-0647, addendum
   2026-12-09 on stage 5).
3. The gate code holds no number of its own. In a gate's code (every `evaluatedBy` file, and the Dagster check
   modules `orchestration/foundation_dagster/*_checks.py`), outside tests:
   - no upper-case constant named like a bound (`MAX`, `MIN`, `LIMIT`, `FLOOR`, `CEILING`, `BOUND`,
     `THRESHOLD`, `SIGMAS`, `TOLERANCE`, `SHARE`, `FRACTION` as a word of its name) is bound to a number
     literal (Python `NAME = 0.5`, Rust `const NAME: f64 = 0.5;`);
   - no comparison is made with a fractional literal other than 0.0 and 1.0 (`share > 0.25`).
   A number that is no gate's (a sample size of a failure message, a grammar's largest lot number) carries
   `acceptance-gates: <why>` on its line or the line above.
4. The serving SLOs hold the same rule in their own home (root ADR-0647, addendum 2026-12-09). A serving bound (a
   by-PNU lane's cutover gate, a canary step's and a monitor's bounds, the bound every lane is held to) lives in
   `platform/definitions/platform.definition.json` (its gateway artifact, `config/r2-connections.contract.json`) and
   nowhere else: every file outside tests that reads one of those bounds by its name is held to rule 3, so a new
   SLO number written in code fails.

What failing this prevents: on 2026-12-09 the gates' numbers were written in 6 files and declared in 5 other
places, and the 실거래 load's minimum sample of unmasked lots was written twice, once in the Python load and once
in the Rust load, with nothing holding the two to the same value; a bound changed in one place kept its old value
in the other, and no one could say from one place what the data was held to or why.

    acceptance-gates-come-from-the-list.py <repository root>
"""

from __future__ import annotations

import json
import os
import pathlib
import re
import sys

AREA = "platforms/foundation-platform"
LIST = f"{AREA}/infra/lakehouse/contracts/acceptance-gates.contract.json"
SCHEMA_VERSION = "foundation-platform.acceptance_gates.v1"
CHECK_MODULES = f"{AREA}/orchestration/foundation_dagster"
TABLES = f"{AREA}/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
# The keys a keyed gate's thresholds may be named by: the kind `implementation.keyedBy` says, and the declared
# object whose keys they are (a file and its top-level field).
KEY_SOURCES = {
    "table": (TABLES, "contracts"),
}
MARKER = "acceptance-gates:"
# The serving SLOs' home (rule 4): the platform definition's gateway artifact, the sections of it that hold
# serving bounds, and the directories no source file is in.
DEFINITIONS = f"{AREA}/definitions"
PLATFORM_DEFINITIONS = f"{AREA}/platform/definitions"
DATASETS = f"{AREA}/datasets"
DEFINITION = f"{PLATFORM_DEFINITIONS}/platform.definition.json"
SERVING_ARTIFACT = f"{AREA}/config/r2-connections.contract.json"
SERVING_SECTIONS = frozenset({"cutover_gate", "canary", "monitor", "by_pnu_lane_rule"})
NOT_SOURCE = frozenset({"target", "node_modules", "__pycache__", ".venv", ".git"})
# What ADR-0647 §5 says is no gate though named like a bound: concurrency, request counts, retries.
NOT_A_BOUND = re.compile(r"(?:^|_)(?:in_flight|concurrency|requests|retries|attempts)(?:_|$)")
# ODCS v3.1.0 DataQuality: the keys a quality entry may hold, the dimensions it names, the operators that compare
# a measured number with one bound (odcs-json-schema-v3.1.0.json, DataQuality and DataQualityOperators).
QUALITY_KEYS = {"id", "name", "description", "dimension", "severity", "businessImpact", "authoritativeDefinitions",
                "customProperties", "tags", "type", "unit", "method", "schedule", "scheduler", "engine",
                "implementation"}
DIMENSIONS = {"accuracy", "completeness", "conformity", "consistency", "coverage", "timeliness", "uniqueness"}
OPERATORS = ("mustBeLessThan", "mustBeLessOrEqualTo", "mustBeGreaterThan", "mustBeGreaterOrEqualTo")
GATE_ID = re.compile(r"^[a-z][a-z0-9_]*$")
BOUND_WORD = r"(?:MAX|MIN|LIMIT|FLOOR|CEILING|BOUND|THRESHOLD|SIGMAS|TOLERANCE|SHARE|FRACTION)"
BOUND_NAME = re.compile(rf"(?:^|_){BOUND_WORD}(?:_|$)")
BOUND_KEY = re.compile(rf"(?:^|_){BOUND_WORD}(?:_|$)", re.IGNORECASE)
NUMBER = r"-?(?:\d[\d_]*)?\.?\d[\d_]*(?:[eE][-+]?\d+)?(?:_?(?:f32|f64|u\d+|i\d+|usize|isize))?"
PY_CONSTANT = re.compile(rf"^([A-Z][A-Z0-9_]*)\s*(?::\s*[^=]+)?=\s*({NUMBER})\s*$")
RS_CONSTANT = re.compile(rf"^(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+([A-Z][A-Z0-9_]*)\s*:[^=]+=\s*({NUMBER})\s*;$")
FRACTION = r"(?:\d+\.\d+|\.\d+)(?:[eE][-+]?\d+)?"
COMPARED = re.compile(rf"(?:(?<![-=<>!])(?:<=?|>=?)(?![=>])\s*-?({FRACTION}))|(?:({FRACTION})\s*(?:<=?|>=?)(?![=>]))")
STRING = re.compile(r'"(?:[^"\\]|\\.)*"|\'(?:[^\'\\]|\\.)*\'')
TEST_PATH = re.compile(r"(^|/)(tests?|fixtures?)/|(^|/)test_[^/]*\.py$|_test\.py$|(^|/|_)tests?\.rs$")


def shape(declared: dict) -> list[str]:
    """What is wrong with the list's shape (rule 1)."""
    errors = []
    if declared.get("schema_version") != SCHEMA_VERSION:
        errors.append(f"schema_version is not {SCHEMA_VERSION}")
    gates = declared.get("gates")
    if not isinstance(gates, list) or not gates:
        return [*errors, "it declares no gates"]
    seen = set()
    for entry in gates:
        gate = entry.get("id", "<no id>")
        where = f"gate {gate}"
        if not isinstance(gate, str) or not GATE_ID.match(gate):
            errors.append(f"{where}: an id is snake_case")
        if gate in seen:
            errors.append(f"{where}: declared twice")
        seen.add(gate)
        errors += [f"{where}: {key} is no ODCS DataQuality key" for key in sorted(set(entry) - QUALITY_KEYS)]
        if entry.get("type") != "custom" or entry.get("engine") != "foundation":
            errors.append(f"{where}: an acceptance gate is type custom, engine foundation")
        if entry.get("dimension") not in DIMENSIONS:
            errors.append(f"{where}: dimension {entry.get('dimension')!r} is none of ODCS's {sorted(DIMENSIONS)}")
        for key in ("name", "description", "severity"):
            if not isinstance(entry.get(key), str) or not entry[key].strip():
                errors.append(f"{where}: no {key}")
        implementation = entry.get("implementation")
        if not isinstance(implementation, dict):
            errors.append(f"{where}: no implementation")
            continue
        readers = implementation.get("evaluatedBy")
        if not isinstance(readers, list) or not readers or not all(isinstance(path, str) for path in readers):
            errors.append(f"{where}: implementation.evaluatedBy names no file")
        thresholds = implementation.get("thresholds", {})
        arguments = implementation.get("arguments", {})
        if not thresholds and not arguments:
            errors.append(f"{where}: it declares no number")
        for name, bound in thresholds.items():
            compared = [key for key in OPERATORS if key in bound]
            if len(compared) != 1 or not _number(bound[compared[0]]):
                errors.append(f"{where}: threshold {name} needs exactly one numeric ODCS operator of {OPERATORS}")
            errors += _explained(where, f"threshold {name}", bound, ("measure", "unit", "reason"))
        for name, argument in arguments.items():
            if not _number(argument.get("value")):
                errors.append(f"{where}: argument {name} has no numeric value")
            errors += _explained(where, f"argument {name}", argument, ("unit", "reason"))
        tables = implementation.get("tables")
        if tables is not None and (not isinstance(tables, list) or not tables
                                   or not all(isinstance(table, str) for table in tables)
                                   or tables != sorted(set(tables))):
            errors.append(f"{where}: implementation.tables is a sorted list of table names without repeats")
    return errors


def _number(value) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _explained(where: str, what: str, entry: dict, keys: tuple[str, ...]) -> list[str]:
    return [f"{where}: {what} has no {key}" for key in keys
            if not isinstance(entry.get(key), str) or not entry[key].strip()]


def agreement(root: pathlib.Path, declared: dict) -> list[str]:
    """Where the list and the code disagree (rule 2)."""
    errors = []
    keys = {kind: set(json.loads((root / path).read_text(encoding="utf-8")).get(field, {}))
                  if (root / path).is_file() else set()
            for kind, (path, field) in KEY_SOURCES.items()}
    for entry in declared.get("gates", []):
        gate = entry.get("id")
        implementation = entry.get("implementation") or {}
        texts = []
        for path in implementation.get("evaluatedBy") or []:
            file = root / path
            if not file.is_file():
                errors.append(f"gate {gate}: evaluatedBy {path} is no file")
                continue
            text = file.read_text(encoding="utf-8")
            texts.append(text)
            if f'"{gate}"' not in text:
                errors.append(f'gate {gate}: evaluatedBy {path} never names "{gate}"')
        keyed = implementation.get("keyedBy")
        default = implementation.get("default")
        if keyed is not None and keyed not in KEY_SOURCES:
            errors.append(f"gate {gate}: keyedBy {keyed!r} is none of {sorted(KEY_SOURCES)}")
        if default is not None and (keyed is None or default not in implementation.get("thresholds", {})):
            errors.append(f"gate {gate}: default {default!r} names no threshold of a keyed gate")
        for section in ("thresholds", "arguments"):
            for name in implementation.get(section, {}):
                if keyed and section == "thresholds":
                    if name != default and name not in keys.get(keyed, set()):
                        source = KEY_SOURCES.get(keyed, ("?",))[0]
                        errors.append(f"gate {gate}: threshold {name!r} is no {keyed} of {source} nor its default")
                elif texts and not any(f'"{name}"' in text for text in texts):
                    errors.append(f'gate {gate}: no evaluatedBy file reads its {section[:-1]} "{name}"')
        tables = implementation.get("tables")
        for table in tables if isinstance(tables, list) else ():
            if table not in keys["table"]:
                errors.append(f"gate {gate}: implementation.tables names {table!r}, no table of {TABLES}")
    gates = {entry.get("id") for entry in declared.get("gates", [])}
    for path in [*sorted((root / DEFINITIONS).glob("*.definition.json")),
                 *sorted((root / PLATFORM_DEFINITIONS).glob("*.definition.json")),
                 *sorted((root / DATASETS).rglob("dataset.definition.json"))]:
        for check in json.loads(path.read_text(encoding="utf-8")).get("asset_checks", []):
            if check.get("check") in gates:
                errors.append(f"{path.relative_to(root).as_posix()}: asset check {check['check']} is an acceptance "
                              "gate's; the list names the tables it is a check of (implementation.tables)")
    return errors


def gate_code(root: pathlib.Path, declared: dict) -> list[pathlib.Path]:
    """The files a gate's numbers are read in: every evaluatedBy file and the Dagster check modules."""
    paths = {root / path for entry in declared.get("gates", [])
             for path in (entry.get("implementation") or {}).get("evaluatedBy") or []}
    paths |= set((root / CHECK_MODULES).glob("*_checks.py"))
    return sorted(path for path in paths if path.is_file()
                  and not TEST_PATH.search(path.relative_to(root).as_posix()))


def serving_names(root: pathlib.Path) -> set[str]:
    """The names of the serving SLOs' bounds (rule 4): every key named like a bound (and not a concurrency, a
    request count or a retry, ADR-0647 §5) that holds a number, or an object of numbers, inside a serving section
    of the platform definition's gateway artifact."""
    path = root / DEFINITION
    if not path.is_file():
        return set()
    artifact = json.loads(path.read_text(encoding="utf-8")).get("artifacts", {}).get(SERVING_ARTIFACT, {})
    names = set()

    def numeric(value):
        if isinstance(value, dict):
            return bool(value) and all(numeric(inner) for inner in value.values())
        return isinstance(value, (int, float)) and not isinstance(value, bool)

    def walk(value, inside):
        if isinstance(value, dict):
            for key, inner in value.items():
                within = inside or key in SERVING_SECTIONS
                if within and BOUND_KEY.search(key) and not NOT_A_BOUND.search(key) and numeric(inner):
                    names.add(key)
                walk(inner, within)
        elif isinstance(value, list):
            for inner in value:
                walk(inner, inside)

    walk(artifact, False)
    return names


def serving_code(root: pathlib.Path, names: set[str], skip: set[pathlib.Path]) -> list[pathlib.Path]:
    """The files outside tests that read a serving bound by its name (rule 4), but those in `skip`."""
    if not names:
        return []
    reads = re.compile(r"\b(?:" + "|".join(sorted(map(re.escape, names))) + r")\b")
    found = []
    for directory, subdirectories, files in os.walk(root / AREA):
        subdirectories[:] = [name for name in subdirectories if name not in NOT_SOURCE]
        for name in files:
            path = pathlib.Path(directory, name)
            if path.suffix not in (".rs", ".py") or path in skip:
                continue
            if TEST_PATH.search(path.relative_to(root).as_posix()):
                continue
            if reads.search(path.read_text(encoding="utf-8", errors="replace")):
                found.append(path)
    return sorted(found)


def written_numbers(path: pathlib.Path, relative: str, home: str = "the acceptance-gate list") -> list[str]:
    """The bounds `path` writes as numbers (rule 3); `home` is where they belong."""
    errors = []
    rust = path.suffix == ".rs"
    lines = path.read_text(encoding="utf-8").splitlines()
    in_tests = False
    for number, line in enumerate(lines, 1):
        if rust and re.match(r"^\s*#\[cfg\(test\)\]", line):
            in_tests = True  # a Rust file's own tests module ends it
        if in_tests:
            break
        if MARKER in line or (number > 1 and MARKER in lines[number - 2]):
            continue
        code = _code(line, rust)
        if not code.strip():
            continue
        constant = (RS_CONSTANT if rust else PY_CONSTANT).match(code.strip() if rust else code)
        if constant and BOUND_NAME.search(constant.group(1)):
            errors.append(f"{relative}:{number}: {constant.group(1)} = {constant.group(2)} is a bound written as "
                          f"a number; declare it in {home} and read it from there")
            continue
        for match in COMPARED.finditer(code):
            literal = match.group(1) or match.group(2)
            if float(literal) not in (0.0, 1.0):
                errors.append(f"{relative}:{number}: a comparison with {literal} is a bound written as a number; "
                              f"declare it in {home} and read it from there")
    return errors


def _code(line: str, rust: bool) -> str:
    """The line without its string literals and its comment."""
    stripped = STRING.sub('""', line)
    comment = stripped.find("//" if rust else "#")
    return stripped if comment < 0 else stripped[:comment]


def main(argv: list[str]) -> int:
    root = pathlib.Path(argv[1] if len(argv) > 1 else pathlib.Path(__file__).resolve().parents[2]).resolve()
    path = root / LIST
    if not path.is_file():
        print(f"FAIL acceptance-gates-come-from-the-list: {LIST} is missing", file=sys.stderr)
        return 1
    declared = json.loads(path.read_text(encoding="utf-8"))
    errors = [f"{LIST}: {error}" for error in shape(declared)]
    errors += [f"{LIST}: {error}" for error in agreement(root, declared)]
    gates = gate_code(root, declared)
    for file in gates:
        errors += written_numbers(file, file.relative_to(root).as_posix())
    for file in serving_code(root, serving_names(root), set(gates)):
        errors += written_numbers(file, file.relative_to(root).as_posix(),
                                  f"the platform definition's serving SLOs ({DEFINITION})")
    for error in errors:
        print(f"FAIL acceptance-gates-come-from-the-list: {error}", file=sys.stderr)
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
