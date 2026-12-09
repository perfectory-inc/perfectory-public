#!/usr/bin/env python3
"""When a by-PNU panel Gold table is rebuilt, and what a rebuild may commit (root ADR-0139).

The panel producers (`parcel_panel_silver_to_gold.py`, `building_panel_silver_to_gold.py`) pin
every Silver input to one Iceberg snapshot before Spark reads anything (ADR-0130). A producer
that commits also records those pins in the Gold snapshot's summary, under
SOURCE_SNAPSHOTS_PROPERTY. That record is what this module plans from:

- A Silver input has changed when a snapshot in its `main` ancestry after the recorded pin
  added or deleted rows. A compaction (`replace`) or an empty commit changes nothing. Snapshot
  expiry may have removed the pin itself; the oldest kept snapshot still names it as its parent,
  so the walk stops there. A gap the kept history cannot close counts as a change.
- A Gold snapshot without the record (a schema backfill rewrote it, or it was built by hand
  before this record existed) is read through its ancestry back to the newest snapshot that has
  one. A table that has none at all falls back to the rows' own `published_at_utc`, the time the
  producer started: a Silver change committed after it cannot be in that Gold. A change committed
  between the producer's pin and that stamp can be missed, so the fallback is for the supervised
  first run only: an enabled job plans with `time_fallback=False`, which refuses such a Gold.
- An unconditional rebuild (`unconditional=<reason>`) rebuilds whatever the history says, under the
  same row floor; the supervised first run is one, so every Gold carries pins before the job is on.
- An input the contract lists under `unmeasured_inputs` has not been part of a measured run: the
  Spark size was not shown to hold with it. Once a required one exists the plan refuses; an optional
  one is not read (the producer runs without it, as if absent, and the plan names it under
  `unmeasured_inputs_unread`), so its appearance never stops a scheduled rebuild. A dry run
  (`measuring=True`) reads it, which is how it gets measured.
- An optional input (the parcel lineage) that does not exist is refused unless the contract names
  it under `absent_inputs_accepted` with its reason; the producer then runs without it and the plan
  says so. That entry is refused once the input exists, and an optional input with no rows is
  refused like a missing one, so a Gold is never built without it unnoticed.
- Nothing changed: nothing to do. Otherwise the plan pins every input to its current snapshot and
  states the fewest rows the new Gold may have: the current Gold's row count less the table's
  row-loss bound (the acceptance gate `gold_row_loss`, contracts/acceptance-gates.contract.json). The producer refuses
  fewer before it writes, so a refused rebuild commits nothing.
- A rebuild has a `mode` (root ADR-0180): `incremental` when the contract allows it, the current
  Gold head is a producer commit with pins (compactions may follow), every changed input's pinned
  snapshot is still kept, no changed input is one the producer reads whole, and finding the change
  does not read more rows than the full rebuild (root ADR-0326, from the snapshots' recorded counts);
  the producer then recomputes only the PNUs whose inputs changed (gold_incremental.py). Otherwise `full`, with
  `mode_reasons`. Every table declares `incremental` or the `full_reason` it rebuilds whole for;
  the contract is refused otherwise (root ADR-0312 §2).
- The producer's code is an input too (root ADR-0321): each commit records its code version
  (gold_code_version.PROPERTY, the symbols the producer's call graph reaches) beside the pins. When
  the current code differs from the version the current Gold's pins were recorded with, every row is
  recomputed, but the build is published by key (`publish: changed_keys`): written to a shadow
  branch, compared with the served Gold by `row_digest`, and only the differing keys merged into
  main and recorded (gold_incremental.Outcome.publish_by_key). The plan names the symbols that
  changed. A Gold whose pins carry no code version (built before ADR-0321) is left alone while its
  inputs do not move; once they do, its rebuild is the same full build published by key, which
  records the version (root ADR-0437).

`main` is the Spark entry the scheduled job runs (scripts/ops/gold-panel-rebuild.sh). Everything
else is pure Python, so the CI runner, which has no PySpark, tests the decisions themselves.
"""
from __future__ import annotations

import argparse
import importlib
import json
import math
import os
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Callable

import acceptance_gates
import gold_code_version
import gold_incremental
import vworld_parcel_editions as parcel_editions
from platform_contracts import admit_write
from lakehouse_ingest import SNAPSHOT_PROPERTY_PREFIX

SOURCE_SNAPSHOTS_PROPERTY = "foundation.source-iceberg-snapshots"
# The served cadastral edition a commit reading the parcels was built from (root ADR-0381): a promotion
# moves it without moving any Silver snapshot, so the pins alone cannot say the parcels changed.
SERVED_EDITION_PROPERTY = "foundation.served-parcel-edition"
PLAN_SCHEMA_VERSION = "foundation-platform.gold_rebuild_plan.v1"
CONTRACT_PATH = Path(__file__).resolve().parents[2] / "contracts" / "gold-panel-rebuild.contract.json"
# The acceptance gates a plan carries into its tables' entries (contracts/acceptance-gates.contract.json, root
# ADR-0647): each table's row-loss bound, the unit price history bound, and the one section coverage bound.
ROW_LOSS_GATE = "gold_row_loss"
SHRINK_GATE = "gold_unit_price_history_shrink"
COVERAGE_GATE = "served_section_coverage"
# The fields that held those numbers here before the list; a contract that declares one again is refused.
GATE_FIELDS = ("max_row_loss_fraction", "max_row_loss_reason", "max_price_history_shrink_fraction",
               "max_price_history_shrink_reason", "max_share_drop_fraction", "min_region_pnus")
# Summary counters of a commit that changes rows (Iceberg SnapshotSummary).
ROW_CHANGE_COUNTERS = ("added-records", "deleted-records", "added-position-deletes",
                       "added-equality-deletes")


class PlanError(ValueError):
    pass


def kind_tables(template: dict[str, Any], kinds: dict[str, Any],
                panels: dict[str, dict[str, Any]]) -> dict[str, dict[str, Any]]:
    """One table entry per by-PNU data kind (root ADR-0193), from the contract's `kind_tables`.

    A section of the host panel reads a subset of the panel's inputs, pinned to the panel's current
    snapshots and checked against it. A kind with its own producer (root ADR-0287) reads its own
    inputs at their own heads, so it carries no pin and no parity check.
    """
    tables = {}
    for lane, kind in kinds.items():
        pin = template["pins_from_host_panel"]
        entry = {
            "unit": lane, "lane": lane, "producer": kind.producer or template["producer"],
            "producer_arguments": ["--lane", lane],
            **{k: template[k] for k in ("spark",) if k in template},
            # The lineage is optional to every parcel kind: the host's leave to go without it.
            "absent_inputs_accepted": panels.get(kind.host_panel, {}).get("absent_inputs_accepted", {}),
        }
        override = template.get("overrides", {}).get(lane, {})
        # Root ADR-0180: every kind merges only its changed PNUs, an own producer by its own key map
        # (root ADR-0312 §2); a kind that cannot says why under `overrides.<lane>.full_reason`.
        if "full_reason" in override:
            entry["full_reason"] = override["full_reason"]
        elif "incremental" in override:
            # A kind whose unit of change is wider than a PNU (the 실거래 kind's 법정동, root ADR-0371)
            # states its own bounds: each parity PNU reads its whole unit.
            entry["incremental"] = override["incremental"]
        elif "incremental" in template:
            entry["incremental"] = template["incremental"]
        if kind.follows_host_panel:
            # Its host panel's: a kind reads a subset of the panel's inputs at the panel's pins.
            entry.update({
                "unmeasured_inputs": panels.get(kind.host_panel, {}).get("unmeasured_inputs", {}),
                "pins_from": {"gold_table": kind.host_panel, "inputs": "all",
                              "parity_argument": pin["parity_argument"], "reason": pin["reason"]},
            })
        tables[kind.gold_table] = entry
    return tables


ENGINE_CONTRACT_PATH = Path(__file__).resolve().parents[2] / "contracts" / "lakehouse-engine.contract.json"


def producer_left_spark(producer: str | None, path: Path = ENGINE_CONTRACT_PATH) -> bool:
    """Whether the engine ledger records `producer` as moved off Spark (root ADR-0559 §2)."""
    if producer is None:
        return False
    sessions = json.loads(path.read_text(encoding="utf-8"))["engines"]["spark_sessions"]
    return "moved" in sessions.get(producer, {})


def load_contract(path: Path = CONTRACT_PATH, kinds: dict[str, Any] | None = None) -> dict[str, Any]:
    contract = json.loads(path.read_text(encoding="utf-8"))
    tables = contract.get("tables")
    if not isinstance(tables, dict) or not tables:
        raise PlanError("gold rebuild contract names no tables")
    template = contract.get("kind_tables", {})
    declared = [*(f"tables.{name}" for name, table in tables.items() if set(GATE_FIELDS) & set(table)),
                *(["kind_tables"] if set(GATE_FIELDS) & set(template) else []),
                *(f"kind_tables.overrides.{lane}" for lane, override in template.get("overrides", {}).items()
                  if set(GATE_FIELDS) & set(override)),
                *(["section_coverage"] if "section_coverage" in contract else [])]
    if declared:
        raise PlanError(f"{declared} declare acceptance-gate numbers; they live in "
                        "contracts/acceptance-gates.contract.json (root ADR-0647)")
    if "kind_tables" in contract:
        import by_pnu_kinds
        found = by_pnu_kinds.kinds() if kinds is None else kinds
        # A kind whose producer left Spark (its engine ledger line is `moved`, root ADR-0559) is built
        # by the publisher into its table of appended row versions (root ADR-0564): Spark rebuilds none.
        found = {lane: kind for lane, kind in found.items() if not producer_left_spark(kind.producer)}
        derived = kind_tables(contract["kind_tables"], found, tables)
        clash = sorted(set(derived) & set(tables))
        if clash:
            raise PlanError(f"{clash} are kind tables: their line in the R2 connection contract is their entry")
        tables = contract["tables"] = {**tables, **derived}
        # Root ADR-0272: every table that carries served sections (a kind's host panel, and each kind)
        # is held to the one section coverage bound, the acceptance gate's.
        carriers = {kind.host_panel for kind in found.values()} | set(derived)
        coverage = {"max_share_drop_fraction": acceptance_gates.threshold(COVERAGE_GATE, "section_share_drop").value,
                    "min_region_pnus": acceptance_gates.argument(COVERAGE_GATE, "min_region_pnus")}
        for name in carriers & set(tables):
            tables[name]["section_coverage"] = coverage
    # Each table's row-loss bound (its own, or the kinds' default) and the price history bound of the table
    # the gate names, from the list.
    histories = acceptance_gates.thresholds(SHRINK_GATE)
    for name, table in tables.items():
        table["max_row_loss_fraction"] = acceptance_gates.threshold_for(ROW_LOSS_GATE, name).value
        if name in histories:
            table["max_price_history_shrink_fraction"] = histories[name].value
    try:
        gold_code_version.settings(contract)
        gold_incremental.row_level_mode(contract)
    except ValueError as error:
        raise PlanError(str(error)) from None
    for name, table in tables.items():
        fraction = table.get("max_row_loss_fraction")
        if type(fraction) not in (int, float) or not 0 <= fraction < 1:
            raise PlanError(f"{name}: max_row_loss_fraction must be a number from 0 up to 1")
        if not isinstance(table.get("producer"), str):
            raise PlanError(f"{name}: names no producer")
        args = table.get("producer_arguments", [])
        # Flags and their values; the rebuild script splits them on whitespace.
        if not (isinstance(args, list) and all(isinstance(a, str) and a and not any(c.isspace() for c in a)
                                               for a in args) and (not args or args[0].startswith("--"))):
            raise PlanError(f"{name}: producer_arguments must be a list of flags and their values")
        unmeasured = table.get("unmeasured_inputs", {})
        if not (isinstance(unmeasured, dict)
                and all(isinstance(why, str) and why.strip() for why in unmeasured.values())):
            raise PlanError(f"{name}: unmeasured_inputs must map each input to why it is unmeasured")
        accepted = table.get("absent_inputs_accepted", {})
        if not (isinstance(accepted, dict)
                and all(isinstance(why, str) and why.strip() for why in accepted.values())):
            raise PlanError(f"{name}: absent_inputs_accepted must map each input to why it may be absent")
        incremental = table.get("incremental")
        # Root ADR-0312 §2: a rebuild is partial unless the contract says why not. 2026-10-24..28 the
        # 공매 kind declared neither and rebuilt whole every run (230 -> 511 s for 4.6K rows).
        if (incremental is None) == (not str(table.get("full_reason", "")).strip()):
            raise PlanError(f"{name}: declare exactly one of incremental or full_reason (why it rebuilds whole)")
        if incremental is not None:
            fraction = incremental.get("max_changed_key_fraction")
            sample = incremental.get("parity_sample_keys")
            if type(fraction) not in (int, float) or not 0 < fraction <= 1:
                raise PlanError(f"{name}: incremental.max_changed_key_fraction must be in (0, 1]")
            if type(sample) is not int or sample < 0:
                raise PlanError(f"{name}: incremental.parity_sample_keys must be a non-negative integer")
            if not str(incremental.get("reason", "")).strip():
                raise PlanError(f"{name}: incremental needs its reason")
        shrink = table.get("max_price_history_shrink_fraction")
        if shrink is not None and (type(shrink) not in (int, float) or not 0 <= shrink < 1):
            raise PlanError(f"{name}: max_price_history_shrink_fraction must be a number from 0 up to 1")
        follows = table.get("pins_from")
        if follows is not None:
            inputs = follows.get("inputs")
            if (follows.get("gold_table") not in tables or follows.get("gold_table") == name
                    or not (inputs == "all" or isinstance(inputs, list) and inputs
                            and all(isinstance(i, str) for i in inputs))
                    or not str(follows.get("reason", "")).strip()):
                raise PlanError(f"{name}: pins_from names another table of this contract, the inputs it "
                                "pins and its reason")
            parity = follows.get("parity_argument")
            if parity is not None and not (isinstance(parity, str) and parity.startswith("--")):
                raise PlanError(f"{name}: pins_from.parity_argument must be a producer flag")
    return contract


def producer_inputs(module: Any, entry: dict[str, Any] | None = None) -> tuple[tuple[str, ...], dict[str, str], str]:
    """(required inputs, optional input -> flag the producer takes without it, anchor input).

    The lists are the producer's own constants (ADR-0130: the producer owns its input list); a kind
    table's are its section's (`lane_inputs`).
    """
    if entry is not None and "lane" in entry:
        return module.lane_inputs(entry["lane"])[:3]
    optional = {module.LINEAGE_SOURCE: "--no-carry-lineage"} if hasattr(module, "LINEAGE_SOURCE") else {}
    anchor = getattr(module, "PARCEL_SOURCE", None) or module.TITLE_SOURCE
    return tuple(module.ALL_SOURCES), optional, anchor


def holds_no_rows(state: dict[str, Any]) -> bool:
    """True when the table has no `main` snapshot or its head snapshot records zero rows."""
    if state.get("head") is None:
        return True
    head = next((s for s in state["snapshots"] if s["snapshot_id"] == state["head"]), None)
    return head is not None and (head.get("summary") or {}).get("total-records") == "0"


def changes_row_data(snapshot: dict[str, Any]) -> bool:
    if snapshot.get("operation") == "replace":
        return False
    summary = snapshot.get("summary") or {}
    return any(int(summary.get(counter) or 0) > 0 for counter in ROW_CHANGE_COUNTERS)


def ancestry(snapshots: list[dict[str, Any]], head: str) -> list[dict[str, Any]]:
    """The kept snapshots from `head` back through parent_id, newest first."""
    by_id = {s["snapshot_id"]: s for s in snapshots}
    chain, current = [], head
    while current in by_id and len(chain) <= len(by_id):
        chain.append(by_id[current])
        current = by_id[current].get("parent_id")
    if not chain:
        raise PlanError(f"head snapshot {head} is not in the table's snapshot history")
    return chain


def input_change_since_pin(snapshots: list[dict[str, Any]], head: str, pin: str) -> str | None:
    """Why the input changed after `pin`, or None when no kept snapshot after it changed rows."""
    for snapshot in ancestry(snapshots, head):
        if snapshot["snapshot_id"] == pin:
            return None
        if changes_row_data(snapshot):
            return f"snapshot {snapshot['snapshot_id']} ({snapshot.get('operation')}) changed rows after pin {pin}"
        if snapshot.get("parent_id") == pin:
            return None
    return f"pin {pin} is not in the kept history of head {head}"


def utc(value: str) -> datetime:
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None:
        raise PlanError(f"timestamp {value!r} has no time zone")
    return parsed.astimezone(timezone.utc)


def input_change_since_time(snapshots: list[dict[str, Any]], head: str, built_at: str) -> str | None:
    """Why the input changed after `built_at` (ISO UTC), or None."""
    chain = ancestry(snapshots, head)
    for snapshot in chain:
        if utc(snapshot["committed_at"]) <= utc(built_at):
            return None
        if changes_row_data(snapshot):
            return f"snapshot {snapshot['snapshot_id']} ({snapshot.get('operation')}) changed rows at {snapshot['committed_at']}, after the Gold was built at {built_at}"
    if chain[-1].get("parent_id") is not None:
        return f"the kept history starts after the Gold was built at {built_at}"
    return None


def recorded_served_edition(gold_snapshots: list[dict[str, Any]], gold_head: str,
                            contract: dict[str, Any]) -> str | None:
    """The served edition (its source_snapshot_id) the current Gold's pinned commit was built from: the
    one it recorded, or, for a commit from before the record (root ADR-0381), the edition the
    promotions ledger served when it was committed. None when the head records no pins."""
    for snapshot in ancestry(gold_snapshots, gold_head):
        summary = snapshot.get("summary") or {}
        if summary.get(SOURCE_SNAPSHOTS_PROPERTY) is None:
            continue
        if summary.get(SERVED_EDITION_PROPERTY):
            return summary[SERVED_EDITION_PROPERTY]
        served = parcel_editions.served_at(contract, str(snapshot.get("committed_at") or ""))
        return parcel_editions.snapshot_id(contract, served)
    return None


def recorded_code_version(gold_snapshots: list[dict[str, Any]], gold_head: str) -> str | None:
    """The code version recorded beside the newest source pins in the head's ancestry (root
    ADR-0321), or None."""
    for snapshot in ancestry(gold_snapshots, gold_head):
        summary = snapshot.get("summary") or {}
        if summary.get(SOURCE_SNAPSHOTS_PROPERTY) is not None:
            return summary.get(gold_code_version.PROPERTY)
    return None


def recorded_pins(gold_snapshots: list[dict[str, Any]], gold_head: str) -> dict[str, str] | None:
    """The source pins of the newest Gold snapshot in the head's ancestry that records them."""
    for snapshot in ancestry(gold_snapshots, gold_head):
        value = (snapshot.get("summary") or {}).get(SOURCE_SNAPSHOTS_PROPERTY)
        if value is not None:
            pins = json.loads(value)
            if not (isinstance(pins, dict) and all(isinstance(v, str) for v in pins.values())):
                raise PlanError(f"Gold snapshot {snapshot['snapshot_id']} records malformed source pins")
            return pins
    return None


def producer_whole_table_inputs(module: Any, entry: dict[str, Any] | None = None) -> tuple[str, ...]:
    """Inputs whose change the producer's incremental rebuild does not map to PNUs (ADR-0180)."""
    if entry is not None and "lane" in entry:
        return module.lane_inputs(entry["lane"])[3]
    return tuple(getattr(module, "WHOLE_TABLE_INPUTS", ()))


def head_build_pins(gold_snapshots: list[dict[str, Any]], gold_head: str) -> dict[str, str] | None:
    """The pins of the producer commit the current Gold rows are, or None.

    Only a compaction (`replace`) may sit between that commit and the head: it moves rows between
    files without changing them. Any other commit without pins (a backfill, a hand write) changed
    the rows outside the producer, so the Gold is not what the build makes of those pins.
    """
    for snapshot in ancestry(gold_snapshots, gold_head):
        value = (snapshot.get("summary") or {}).get(SOURCE_SNAPSHOTS_PROPERTY)
        if value is not None:
            return recorded_pins([snapshot], snapshot["snapshot_id"])
        if snapshot.get("operation") != "replace":
            return None
    return None


def incremental_mode(entry: dict[str, Any], gold: dict[str, Any] | None,
                     silver: dict[str, dict[str, Any] | None], pins: dict[str, str],
                     whole_table_inputs: tuple[str, ...], unconditional: str | None
                     ) -> tuple[str, list[str], dict[str, str] | None]:
    """("incremental", [], previous pins) when a rebuild may merge only changed PNUs, else
    ("full", reasons, None) (root ADR-0180 §3)."""
    if entry.get("incremental") is None:
        why = str(entry.get("full_reason", "")).strip()
        return "full", ["the contract declares no incremental rebuild for this table" + (f": {why}" if why else "")], None
    if unconditional:
        return "full", ["an unconditional rebuild is a full rebuild"], None
    if gold is None or gold.get("head") is None:
        return "full", ["there is no Gold to merge into"], None
    previous = head_build_pins(gold["snapshots"], gold["head"])
    if previous is None:
        return "full", ["the current Gold head is not a producer commit with recorded pins "
                        "(only compactions may follow one)"], None
    reasons = []
    if set(previous) != set(pins):
        reasons.append(f"the inputs changed from {sorted(previous)} to {sorted(pins)}")
    changed = [name for name in sorted(pins) if previous.get(name) not in (None, pins[name])]
    whole = [name for name in changed if name in whole_table_inputs]
    if whole:
        reasons.append(f"{whole} changed, and the producer does not map a change there to PNUs")
    for name in changed:
        kept = {s["snapshot_id"] for s in (silver.get(name) or {}).get("snapshots", [])}
        if previous[name] not in kept:
            reasons.append(f"{name}: snapshot {previous[name]} the Gold was built from is no longer kept, "
                           "so the change cannot be read")
    if not reasons:
        reasons += costlier_to_read_the_change(silver, pins, previous, changed)
    return ("full", reasons, None) if reasons else ("incremental", [], previous)


def total_rows(snapshots: list[dict[str, Any]], snapshot_id: str) -> int | None:
    snapshot = next((s for s in snapshots if s["snapshot_id"] == snapshot_id), None)
    total = None if snapshot is None else (snapshot.get("summary") or {}).get("total-records")
    return None if total is None else int(total)


def change_read_rows(snapshots: list[dict[str, Any]], pin: str, head: str) -> int | None:
    """The rows the incremental rebuild reads to find what changed in one input from `pin` to `head`
    (root ADR-0326): the rows the appends added when every snapshot since the pin appends (root
    ADR-0189, the producer's own test), else both snapshots whole (root ADR-0180 §1). None when a
    snapshot does not record what it needs."""
    from gold_incremental import appended_span

    chain = {int(s["snapshot_id"]): (None if s.get("parent_id") is None else int(s["parent_id"]), s.get("operation"))
             for s in snapshots}
    if appended_span(chain, int(pin), int(head)):
        added = 0
        for snapshot in ancestry(snapshots, head):
            if snapshot["snapshot_id"] == pin:
                return added
            value = (snapshot.get("summary") or {}).get("added-records")
            if value is None:
                return None
            added += int(value)
        return None
    old, new = total_rows(snapshots, pin), total_rows(snapshots, head)
    return None if old is None or new is None else old + new


def costlier_to_read_the_change(silver: dict[str, dict[str, Any] | None], pins: dict[str, str],
                                previous: dict[str, str], changed: list[str]) -> list[str]:
    """Why the full rebuild is cheaper than finding the change, or nothing (root ADR-0326).

    The incremental rebuild reads every changed input twice over before it knows how many PNUs
    changed; the full rebuild reads every input once. When the first is more rows, the merge cannot
    be the cheaper commit whatever it finds: on 2026-10-28 the building panel read 2.3 billion rows for
    117 minutes to learn that every PNU changed, then timed out in the full rebuild it fell back to.
    Unknown counts decide nothing; the producer's own bound (max_changed_key_fraction) still applies.
    """
    reading = [change_read_rows(silver[name]["snapshots"], previous[name], pins[name]) for name in changed]
    building = [total_rows(silver[name]["snapshots"], pins[name]) for name in pins]
    if not changed or None in reading or None in building or sum(reading) <= sum(building):
        return []
    return [f"finding the change reads {sum(reading)} rows of {changed}, more than the {sum(building)} rows "
            "the full rebuild reads, so the full rebuild is the cheaper commit"]


def plan(table: str, entry: dict[str, Any], inputs: tuple, gold: dict[str, Any] | None,
         silver: dict[str, dict[str, Any] | None], *, unconditional: str | None = None,
         time_fallback: bool = True, measuring: bool = False,
         whole_table_inputs: tuple[str, ...] = (),
         pinned_gold: dict[str, Any] | None = None,
         code_version: Callable[[list[str]], str] | None = None,
         parcel_contract: dict[str, Any] | None = None,
         in_progress: dict[str, str] | None = None) -> dict[str, Any]:
    """Decide one Gold table's rebuild.

    `gold`: {"head", "snapshots", "row_count", "published_at_utc"} or None when the table does
    not exist. `silver`: input -> {"head", "snapshots"}, or None for a table that does not exist.
    `in_progress`: the pins of the table's plan an earlier run left unfinished
    (`gold_incremental.plan_in_progress`, root ADR-0447). `unconditional`: the reason to rebuild regardless of the history. `time_fallback`: whether a
    Gold without recorded pins may be judged by its publish time (the job is not enabled yet).
    `measuring`: a dry run, which may read an input the contract lists as unmeasured.
    `pinned_gold`: the state of the table the contract's `pins_from` names, like `gold`: the inputs
    it lists are pinned to the snapshots that table's current Gold was built from, not to their heads.
    With `pins_from.parity_argument` every input must be pinned so, and the producer gets that flag with
    the followed table's head snapshot, against which it checks its rows before it writes.
    `code_version`: the producer's current gold_code_version value for the inputs it reads (root ADR-0321).
    `parcel_contract`: the cadastral source contract, for a table that reads the parcels: when the edition
    it serves is not the one the current Gold was built from, the parcels changed (root ADR-0381).
    """
    if unconditional is not None and not unconditional.strip():
        raise PlanError(f"{table}: an unconditional rebuild needs its reason")
    required, optional, anchor = inputs
    missing = [name for name in required if silver.get(name) is None]
    if missing:
        raise PlanError(f"{table}: required Silver inputs do not exist: {missing}")
    # A table created but never committed to has no snapshot to pin; the producer refused its null pin
    # under Spark (2026-11-10 parcel-nearby, six Silver tables a failed data.go.kr load left empty).
    uncommitted = [name for name in required if silver[name].get("head") is None]
    if uncommitted:
        raise PlanError(f"{table}: required Silver inputs exist but were never loaded (no snapshot): {uncommitted}")
    accepted = entry.get("absent_inputs_accepted", {})
    # An optional input no run was measured with is not read by a real rebuild: the Gold is built
    # without it, as if it were absent, and the plan says so. Only a dry run reads it, which is how
    # it is measured. Its appearance therefore never refuses a scheduled rebuild.
    held_back = {name: why for name, why in entry.get("unmeasured_inputs", {}).items()
                 if name in optional and silver.get(name) is not None and not measuring}
    absent = [name for name in optional if silver.get(name) is None]
    unread = [*absent, *held_back]
    unaccepted = [name for name in absent if name not in accepted]
    if unaccepted:
        raise PlanError(
            f"{table}: {unaccepted} do not exist, so the Gold would be built without them and every column "
            "they feed left empty; load them, or name each with its reason under absent_inputs_accepted "
            "(contracts/gold-panel-rebuild.contract.json)")
    stale = sorted(name for name in accepted if silver.get(name) is not None and name not in held_back)
    # A dry run measures the input that just appeared, before the entry can go (unmeasured_inputs).
    if stale and not measuring:
        raise PlanError(f"{table}: {stale} now exist; remove them from absent_inputs_accepted so the Gold reads them")
    empty = [name for name in optional if name not in unread and holds_no_rows(silver[name])]
    if empty:
        raise PlanError(f"{table}: {empty} exist but hold no rows; an empty input is refused like a missing one")
    present = [*required, *(name for name in optional if name not in unread)]
    unmeasured = {name: why for name, why in entry.get("unmeasured_inputs", {}).items() if name in present}
    if unmeasured and not measuring:
        raise PlanError(
            f"{table}: {sorted(unmeasured)} now exist but no run was measured with them "
            f"({'; '.join(unmeasured.values())}); measure a dry run (gold-panel-rebuild.sh --dry-run) "
            "within the Spark cap, then remove them from unmeasured_inputs "
            "(contracts/gold-panel-rebuild.contract.json)")
    pins = {name: silver[name]["head"] for name in present}
    follows = entry.get("pins_from")
    if follows is not None:
        followed = None
        if pinned_gold is not None and pinned_gold.get("head") is not None:
            followed = recorded_pins(pinned_gold["snapshots"], pinned_gold["head"])
        if followed is None:
            raise PlanError(f"{table}: its {follows['inputs']} are pinned to what {follows['gold_table']} was "
                            "built from, and that table records no source pins")
        for name in present if follows["inputs"] == "all" else follows["inputs"]:
            if name not in pins or name not in followed:
                raise PlanError(f"{table}: {name} is pinned to {follows['gold_table']}, but it is not an input "
                                "of both producers")
            pins[name] = followed[name]
    resumed = resumable_pins(pins, in_progress, silver, gold, follows, present)
    if resumed is not None:
        pins = resumed
    flags = [flag for name, flag in optional.items() if name in unread]
    if follows is not None and follows.get("parity_argument"):
        # Root ADR-0193 §6-2: the producer checks its rows against the followed table's, which is only
        # a check when every input it reads is pinned where that table's were.
        unpinned = [] if follows["inputs"] == "all" else sorted(set(present) - set(follows["inputs"]))
        if unpinned:
            raise PlanError(f"{table}: checks parity with {follows['gold_table']}, but {unpinned} are not "
                            "pinned to what that table was built from")
        flags += [follows["parity_argument"], pinned_gold["head"]]
    reasons: list[str] = [f"unconditional rebuild: {unconditional.strip()}"] if unconditional else []
    previous = None
    if gold is None or gold.get("head") is None:
        reasons.append("the Gold table has no snapshot")
    else:
        previous = int(gold["row_count"])
        recorded = recorded_pins(gold["snapshots"], gold["head"])
        if recorded is not None:
            vanished = [name for name in recorded if silver.get(name) is None]
            if vanished:
                raise PlanError(f"{table}: inputs the current Gold was built from no longer exist: {vanished}")
            for name in present:
                if name not in recorded:
                    reasons.append(f"{name}: a new input the current Gold was not built from")
                    continue
                why = input_change_since_pin(silver[name]["snapshots"], pins[name], recorded[name])
                if why:
                    reasons.append(f"{name}: {why}")
        elif unconditional:
            pass
        elif not time_fallback:
            raise PlanError(
                f"{table}: the current Gold records no source pins, and an enabled job does not plan "
                "from its published_at_utc (stamped when the producer started, so it can miss a "
                "change); rebuild it once with gold-panel-rebuild.sh --unconditional <reason>")
        else:
            built_at = gold.get("published_at_utc")
            if not built_at:
                reasons.append("the Gold records no source pins and no published_at_utc")
            else:
                for name in present:
                    why = input_change_since_time(silver[name]["snapshots"], pins[name], built_at)
                    if why:
                        reasons.append(f"{name}: {why}")
    edition_moved = None
    if previous is not None and parcel_contract is not None and "silver.parcel_boundary" in pins:
        built_from = recorded_served_edition(gold["snapshots"], gold["head"], parcel_contract)
        served_now = parcel_editions.snapshot_id(parcel_contract, parcel_editions.served(parcel_contract))
        if built_from is not None and built_from != served_now:
            edition_moved = built_from
            reasons.append(f"silver.parcel_boundary: the served edition moved from {built_from} to {served_now}")
    code_changed = None
    current_code = None if code_version is None else code_version(sorted(pins))
    recorded_code = None if previous is None else recorded_code_version(gold["snapshots"], gold["head"])
    if current_code is not None and recorded_code is not None \
            and not gold_code_version.same(recorded_code, current_code):
        code_changed = gold_code_version.changed_parts(recorded_code, current_code)
        reasons.append(f"the producer code changed since the current Gold was built: {code_changed}")
    # Root ADR-0437: a Gold that records no code version is not known to be what the current code
    # makes of its pins, so a rebuild its inputs already call for recomputes every row and publishes
    # by key. The incremental merge's parity sample would find the difference only after the
    # incremental phases, and the full fallback after them outran the time limit on every run
    # (gold.parcel_panel, 2026-11-03..06: no commit, nothing served for 192 h).
    code_unrecorded = (current_code is not None and previous is not None and recorded_code is None
                       and bool(reasons))
    minimum = None if previous is None else math.ceil(previous * (1 - entry["max_row_loss_fraction"]))
    mode, mode_reasons, previous_pins = ("none", [], None)
    if reasons:
        mode, mode_reasons, previous_pins = incremental_mode(entry, gold, silver, pins, whole_table_inputs,
                                                             unconditional)
    settings = entry.get("incremental") or {}
    if edition_moved is not None and mode == "incremental" and code_changed is None and not code_unrecorded:
        # The comparison side reads the edition the Gold was built from: only the PNUs whose parcel
        # inputs differ between the two editions are recomputed (root ADR-0381).
        flags += ["--incremental-from-parcel-edition", edition_moved]
    publish = None
    if code_changed is not None or code_unrecorded:
        # Root ADR-0321 §5: which rows a code change touches is not derivable from the code, so every
        # row is recomputed (the declared full exception); it is written to a shadow branch, and only
        # the rows whose row_digest differs from the served Gold reach main (Write-Audit-Publish).
        what = (f"the producer code changed ({code_changed})" if code_changed is not None
                else "the current Gold records no code version, so the current code may build it differently")
        mode, previous_pins, publish = "full", None, "changed_keys"
        mode_reasons = [f"{what}: every row is recomputed on a shadow branch, and only the rows whose "
                        "row_digest differs are merged into main"]
        flags += ["--publish-changed-keys", repr(float(settings.get("max_changed_key_fraction", 1.0)))]
    coverage = entry.get("section_coverage")
    # Root ADR-0272: the producer measures its sections against the served Gold before it writes.
    against = None if coverage is None or previous is None else gold["head"]
    if against is not None:
        flags += ["--section-coverage-snapshot", str(against),
                  "--max-section-coverage-drop", repr(float(coverage["max_share_drop_fraction"])),
                  "--section-coverage-min-pnus", str(coverage["min_region_pnus"])]
    return {
        "schema_version": PLAN_SCHEMA_VERSION,
        "gold_table": table,
        "action": "rebuild" if reasons else "nothing_to_do",
        "reasons": reasons,
        "producer": entry["producer"],
        "producer_arguments": [*entry.get("producer_arguments", []), *flags],
        # Inputs built without, by the contract's leave; the run log says so on every run.
        "absent_inputs": {name: accepted[name] for name in absent},
        "unmeasured_inputs_unread": held_back,
        "anchor_input": anchor,
        "source_snapshots": pins,
        "previous_gold_snapshot_id": None if gold is None else gold.get("head"),
        "previous_row_count": previous,
        "minimum_row_count": minimum,
        "max_row_loss_fraction": entry["max_row_loss_fraction"],
        "section_coverage_against": against,
        # How a rebuild runs (root ADR-0180): merge only the changed PNUs, or rebuild whole and why.
        "mode": mode,
        "mode_reasons": mode_reasons,
        "previous_source_snapshots": previous_pins,
        "max_changed_key_fraction": settings.get("max_changed_key_fraction"),
        "parity_sample_keys": settings.get("parity_sample_keys"),
        # Root ADR-0321: the code the rebuild runs, and whether the current Gold recorded the code it ran.
        "code_version": current_code,
        "code_version_recorded": recorded_code is not None,
        "code_changed_parts": code_changed,
        # How a full build reaches main: by its changed keys after a shadow branch (a code change), or
        # by overwrite (None).
        "publish": publish,
        # Root ADR-0381: the served edition the current Gold was built from, when a promotion moved it.
        "previous_parcel_edition": edition_moved,
        # Root ADR-0447: the unfinished plan's pins this run keeps, where the heads have moved past them.
        "resumed_plan_pins": None if resumed is None else {name: pin for name, pin in sorted(resumed.items())
                                                            if pin != silver[name]["head"]},
    }


def resumable_pins(heads: dict[str, str], in_progress: dict[str, str] | None,
                   silver: dict[str, dict[str, Any] | None], gold: dict[str, Any] | None,
                   follows: dict[str, Any] | None, present: list[str]) -> dict[str, str] | None:
    """The pins of the table's unfinished plan, when this run keeps them instead of the heads (root
    ADR-0447), else None.

    A plan is named by its pins (`gold_incremental.plan_key`), so a run pinned to newer heads names
    another plan and deletes the stages the unfinished one kept: a build longer than its unit, resumed
    from its shards (root ADR-0440), would start over whenever a Silver input committed between two
    of its runs, and a daily input never lets it finish. Kept only while each pinned snapshot is still
    in its table's history (an expired one cannot be read), the record names this run's inputs,
    every pin taken from a followed Gold (`pins_from`) is still that Gold's, and the Gold has not
    committed those pins already (a plan that committed is finished; its directory is a leftover).
    The run after the commit plans from the heads, an incremental catch-up.
    """
    if in_progress is None or set(in_progress) != set(heads) or in_progress == heads:
        return None
    if gold is not None and gold.get("head") is not None             and recorded_pins(gold["snapshots"], gold["head"]) == in_progress:
        return None
    for name, pin in in_progress.items():
        if not any(snapshot["snapshot_id"] == pin for snapshot in (silver.get(name) or {}).get("snapshots", [])):
            return None
    followed = set() if follows is None else set(present if follows["inputs"] == "all" else follows["inputs"])
    if any(in_progress[name] != heads[name] for name in followed if name in heads):
        return None
    return dict(in_progress)


def assert_minimum_row_count(row_count: int, minimum: int | None) -> None:
    """Refuse a Gold that lost more rows than its contract allows (checked before the write)."""
    if minimum is not None and row_count < minimum:
        raise ValueError(
            f"Gold has {row_count} rows, fewer than the {minimum} the previous snapshot allows "
            "(the acceptance gate gold_row_loss, contracts/acceptance-gates.contract.json); nothing was written"
        )


def pins_property_value(pins: dict[str, str]) -> str:
    """The SOURCE_SNAPSHOTS_PROPERTY value of a Gold snapshot built from `pins`."""
    return json.dumps(pins, sort_keys=True, separators=(",", ":"))


def pins_properties(table: str, pins: dict[str, str]) -> dict[str, str]:
    """The summary entries of a producer commit of `table` built from `pins`: the pins, and beside
    them the code version of the producer this process runs (root ADR-0321)."""
    code = gold_code_version.of_running_producer(table, pins)
    served = {}
    if "silver.parcel_boundary" in pins:
        contract = parcel_editions.load()
        served = {SERVED_EDITION_PROPERTY: parcel_editions.snapshot_id(contract, parcel_editions.served(contract))}
    return {SOURCE_SNAPSHOTS_PROPERTY: pins_property_value(pins),
            **({} if code is None else {gold_code_version.PROPERTY: code}), **served}


def write_gold_snapshot(frame: Any, table: str, mode: str, pins: dict[str, str], everything: Any,
                        properties: dict[str, str] | None = None, branch: str | None = None, *,
                        contract_table: str, record: bool = False) -> None:
    """Commit `frame` to `table` with the Silver pins it was built from in the snapshot summary.

    `overwrite` replaces every row in one new snapshot (the old one stays in the history, as with
    INSERT OVERWRITE); `append` adds one. `everything` is the always-true filter (F.lit(True)).
    `properties` are further snapshot summary entries (the content fingerprint, root ADR-0274).
    `branch`: commit to that branch of `table` instead of `main` (a shadow build, root ADR-0321 §5).
    `record` says the frame holds no row: the commit only records its properties (root ADR-0286).
    """
    if mode not in ("overwrite", "append"):
        raise ValueError(f"unknown Iceberg write mode {mode}")
    admit_write(contract_table, "record" if record else "replace" if mode == "overwrite" else "append",
                target=table, branch=branch)
    writer = frame.writeTo(table if branch is None else f"{table}.`branch_{branch}`")
    if pins:
        properties = {**pins_properties(table, pins), **(properties or {})}
    for key, value in (properties or {}).items():
        writer = writer.option(f"{SNAPSHOT_PROPERTY_PREFIX}{key}", value)
    if mode == "overwrite":
        writer.overwrite(everything)
    elif mode == "append":
        writer.append()
    else:
        raise ValueError(f"unknown Iceberg write mode {mode}")


# ---- Spark entry -------------------------------------------------------------------------------

def _snapshots(spark: Any, table: str) -> list[dict[str, Any]]:
    rows = spark.sql(
        f"SELECT snapshot_id, parent_id, committed_at, operation, summary FROM {table}.snapshots"
    ).collect()
    return [{
        "snapshot_id": str(r.snapshot_id),
        "parent_id": None if r.parent_id is None else str(r.parent_id),
        "committed_at": r.committed_at.strftime("%Y-%m-%dT%H:%M:%S.%f") + "Z",
        "operation": r.operation,
        "summary": dict(r.summary or {}),
    } for r in rows]


def _table_state(spark: Any, catalog: str, name: str) -> dict[str, Any] | None:
    from lakehouse_engine import current_snapshot
    namespace, table = name.split(".", 1)
    qualified = f"`{catalog}`.`{namespace}`.`{table}`"
    if not spark.catalog.tableExists(f"{catalog}.{namespace}.{table}"):
        return None
    refs = spark.sql(f"SELECT name FROM {qualified}.refs WHERE name = 'main'").collect()
    if not refs:
        return {"head": None, "snapshots": []}
    return {"head": current_snapshot(spark, qualified), "snapshots": _snapshots(spark, qualified),
            "qualified": qualified}


def parse_args(argv=None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gold-table", required=True)
    parser.add_argument("--iceberg-catalog-name",
                        default=os.getenv("FOUNDATION_PLATFORM_SPARK_ICEBERG_CATALOG_NAME", "r2"))
    parser.add_argument("--plan-output", required=True)
    parser.add_argument("--pins-output", required=True)
    parser.add_argument("--unconditional-reason", default=None,
                        help="rebuild regardless of the Silver history, for this logged reason")
    parser.add_argument("--no-time-fallback", dest="time_fallback", action="store_false",
                        help="refuse a Gold without recorded pins instead of judging it by publish time")
    parser.add_argument("--measuring", action="store_true",
                        help="a dry run: an input the contract lists as unmeasured may be read")
    return parser.parse_args(argv)


def main(argv=None) -> int:
    args = parse_args(argv)
    contract = load_contract()
    entry = contract["tables"].get(args.gold_table)
    if entry is None:
        raise PlanError(f"{args.gold_table} is not in the gold rebuild contract")
    producer = importlib.import_module(entry["producer"])
    inputs = producer_inputs(producer, entry)

    from pyspark.sql import SparkSession, functions as F
    from lakehouse_engine import apply_catalog_settings

    builder = SparkSession.builder.appName("gold-rebuild-plan").config("spark.sql.session.timeZone", "UTC")
    spark = apply_catalog_settings(builder, args.iceberg_catalog_name).getOrCreate()
    spark.sparkContext.setLogLevel("WARN")
    try:
        required, optional, _ = inputs
        silver = {name: _table_state(spark, args.iceberg_catalog_name, name) for name in (*required, *optional)}
        gold = _table_state(spark, args.iceberg_catalog_name, args.gold_table)
        follows = entry.get("pins_from")
        pinned_gold = None if follows is None else _table_state(spark, args.iceberg_catalog_name, follows["gold_table"])
        if gold is not None and gold["head"] is not None:
            head = next(s for s in gold["snapshots"] if s["snapshot_id"] == gold["head"])
            gold["row_count"] = int(head["summary"]["total-records"])
            if recorded_pins(gold["snapshots"], gold["head"]) is None and args.time_fallback:
                built = spark.table(gold["qualified"]).agg(F.max("published_at_utc").alias("at")).first().at
                if built is not None and not isinstance(built, str):
                    built = built.replace(tzinfo=timezone.utc).isoformat()  # session time zone is UTC
                gold["published_at_utc"] = built
        decision = plan(args.gold_table, entry, inputs, gold, silver,
                        unconditional=args.unconditional_reason, time_fallback=args.time_fallback,
                        measuring=args.measuring,
                        whole_table_inputs=producer_whole_table_inputs(producer, entry), pinned_gold=pinned_gold,
                        code_version=lambda inputs: gold_code_version.value(
                            entry["producer"], gold_code_version.settings(contract), args.gold_table, inputs),
                        parcel_contract=parcel_editions.load(),
                        in_progress=gold_incremental.plan_in_progress(spark, args.gold_table))
    finally:
        spark.stop()
    for path, value in ((args.pins_output, decision["source_snapshots"]), (args.plan_output, decision)):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        Path(path).write_text(json.dumps(value, ensure_ascii=False, sort_keys=True, indent=1) + "\n",
                              encoding="utf-8")
    print("gold-rebuild-plan " + json.dumps(
        {k: decision[k] for k in ("gold_table", "action", "reasons", "previous_row_count", "minimum_row_count",
                                  "mode", "mode_reasons", "absent_inputs", "unmeasured_inputs_unread",
                                  "code_version_recorded", "code_changed_parts", "publish", "resumed_plan_pins")},
        ensure_ascii=False, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
