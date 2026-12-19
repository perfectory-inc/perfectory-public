"""The acceptance gates' numbers, read from their one list (root ADR-0647).

`infra/lakehouse/contracts/acceptance-gates.contract.json` declares every bound that accepts or refuses data as one ODCS v3.1.0
DataQuality entry: what the gate measures, its numbers, each number's unit and reason. A gate's code asks this
module for its numbers by the gate's id and never writes one itself; scripts/guard/acceptance-gates-come-from-the-list.sh
refuses a bound written as a number in a gate's code. The gate is still judged where it runs, before anything is
written; only its numbers live in the list. The list also names the tables each gate judges (`tables`): both code
locations declare the gate's asset check on those tables from it, and the run that judges reports the verdict. No
PySpark here: the shape-ledger check runs on the host without it.
"""

from __future__ import annotations

import functools
import json
import operator
import os
from dataclasses import dataclass
from pathlib import Path
from typing import Any

SCHEMA_VERSION = "foundation-platform.acceptance_gates.v1"
PATH = Path(__file__).resolve().parents[2] / "infra" / "lakehouse" / "contracts" / "acceptance-gates.contract.json"
# ODCS v3.1.0 DataQualityOperators, the ones that compare a measured number with one bound.
OPERATORS = {
    "mustBeLessThan": (operator.lt, "<"),
    "mustBeLessOrEqualTo": (operator.le, "<="),
    "mustBeGreaterThan": (operator.gt, ">"),
    "mustBeGreaterOrEqualTo": (operator.ge, ">="),
}


@dataclass(frozen=True)
class Bound:
    """One threshold of a gate: a measured value passes when `measured <operator> value`."""

    gate: str
    name: str
    operator: str
    value: float

    def admits(self, measured: float) -> bool:
        return OPERATORS[self.operator][0](measured, self.value)

    def __str__(self) -> str:
        return f"{OPERATORS[self.operator][1]} {self.value:g}"


@functools.cache
def gates() -> dict[str, dict[str, Any]]:
    """Gate id -> its entry, read once per process (the list changes only with a release)."""
    declared = json.loads(PATH.read_text(encoding="utf-8"))
    if declared.get("schema_version") != SCHEMA_VERSION:
        raise ValueError(f"{PATH.name}: schema_version {declared.get('schema_version')!r}, expected {SCHEMA_VERSION!r}")
    return {entry["id"]: entry for entry in declared["gates"]}


def gate(gate_id: str) -> dict[str, Any]:
    """The entry of `gate_id`; a gate the list does not declare is an error, never a default."""
    try:
        return gates()[gate_id]
    except KeyError:
        raise KeyError(f"{PATH.name} declares no acceptance gate {gate_id!r}") from None


def threshold(gate_id: str, name: str) -> Bound:
    """The threshold `name` of `gate_id`, with the one ODCS operator it is compared by."""
    entry = _named(gate_id, "thresholds", name)
    compared = [key for key in OPERATORS if key in entry]
    if len(compared) != 1:
        raise ValueError(f"{PATH.name}: {gate_id}.{name} needs exactly one of {sorted(OPERATORS)}, has {compared}")
    return Bound(gate_id, name, compared[0], entry[compared[0]])


def thresholds(gate_id: str) -> dict[str, Bound]:
    """Every threshold of `gate_id` by its name (a keyed gate names one per key: a table, a file)."""
    return {name: threshold(gate_id, name) for name in gate(gate_id)["implementation"].get("thresholds", {})}


def threshold_for(gate_id: str, key: str) -> Bound:
    """The threshold of `key` in a gate keyed by it (`implementation.keyedBy`), else the gate's `default`."""
    implementation = gate(gate_id)["implementation"]
    name = key if key in implementation.get("thresholds", {}) else implementation.get("default")
    if name is None:
        raise KeyError(f"{PATH.name}: acceptance gate {gate_id!r} declares no threshold for {key!r} and no default")
    return threshold(gate_id, name)


def argument(gate_id: str, name: str) -> float:
    """The argument `name` of `gate_id`: a parameter of the measure (a floor, a minimum sample)."""
    return _named(gate_id, "arguments", name)["value"]


def tables(gate_id: str) -> tuple[str, ...]:
    """The tables `gate_id` is an asset check of (`implementation.tables`): each table a run judges the gate on and
    reports it for (root ADR-0647, addendum 2026-12-09 on stage 5). Empty for a gate judged over the catalog after
    the commits, which no writing run reports."""
    return tuple(gate(gate_id)["implementation"].get("tables", ()))


def on_table(table: str) -> list[str]:
    """The gates whose check `table` carries, in the list's order."""
    return [gate_id for gate_id in gates() if table in tables(gate_id)]


# The file a run's child hands the verdicts it judged to: the command that started it reports them as its own
# (foundation_publisher_core::pipes::GATE_RELAY_ENV and child_of_the_run, root ADR-0647 addendum 2026-12-11).
RELAY_ENV = "FOUNDATION_PIPES_GATE_RELAY"


def relay_verdict(gate_id: str, table: str, passed: bool, entries: dict[str, Any]) -> None:
    """Hands a verdict of `gate_id` on `table` to the command that started this process, the line
    foundation_publisher_core::pipes::gate_verdict writes in a child of the run; nothing where no command waits for one
    (RELAY_ENV unset: the host). A table the list does not name for the gate is an error, as there."""
    if table not in tables(gate_id):
        raise ValueError(f"the acceptance gate {gate_id} judged {table}, which {PATH.name} does not name for it")
    relay = os.environ.get(RELAY_ENV)
    if relay:
        with open(relay, "a", encoding="utf-8") as lines:
            lines.write(json.dumps({"gate": gate_id, "table": table, "passed": passed, "entries": entries},
                                   ensure_ascii=False, sort_keys=True) + "\n")


def blocking(gate_id: str) -> bool:
    """Whether a failed check of `gate_id` holds back what reads the table: an ODCS severity `error` refuses, a
    `warning` only shows."""
    return gate(gate_id)["severity"] == "error"


def check_metadata(gate_id: str) -> dict[str, Any]:
    """The gate's numbers and their reasons, as its check's metadata, so the table's page shows what it is held to
    and why (Dagster stores each section as JSON)."""
    implementation = gate(gate_id)["implementation"]
    return {"acceptance_gate": gate_id, **{f"acceptance_gate_{section}": implementation[section]
                                          for section in ("thresholds", "arguments") if section in implementation}}


def _named(gate_id: str, section: str, name: str) -> dict[str, Any]:
    try:
        return gate(gate_id)["implementation"][section][name]
    except KeyError:
        raise KeyError(f"{PATH.name}: acceptance gate {gate_id!r} declares no {section[:-1]} {name!r}") from None
