"""Which lanes of a national plan would be held for a current table, asked before anything starts (2026-12-22: a run was
launched and stopped at six tables the plan itself fills first). prod-check code-changed-lanes prints it."""

import concurrent.futures
import json

from foundation_dagster import collect_lane


def current_state(history, current):
    """How a table's current table stands: `history` and `current` are their catalog metadata (`current` None when the
    catalog holds none). A reader takes the current table alone and is held without it (the publisher's
    load_current_pin): it must stand at the history's rows now, a compaction (`replace`) since changing none."""
    marks = (current or {}).get("properties") or {}
    stands_at = marks.get("foundation.current-of-snapshot") if marks.get("foundation.current-snapshot") else None
    snapshots = {str(each["snapshot-id"]): each for each in history.get("snapshots") or []}
    head = at = snapshots.get(str(history.get("current-snapshot-id")))
    while at and str(at["snapshot-id"]) != stands_at and (at.get("summary") or {}).get("operation") == "replace":
        at = snapshots.get(str(at.get("parent-snapshot-id")))
    rows = ((head or {}).get("summary") or {}).get("total-records")
    return {"empty": head is None, "built": stands_at is not None, "rows": None if rows is None else int(rows),
            "at_head": bool(at) and str(at["snapshot-id"]) == stands_at}


def above(lane, upstream):
    """The lanes that end before `lane` starts: those it reads, and those they read."""
    found, todo = set(), [lane]
    while todo:
        new = upstream.get(todo.pop(), set()) - found
        found |= new
        todo.extend(new)
    return found


def held_reads(reads, states, writers, planned, upstream, approved, most):
    """[{lane, table, why}] of the lanes of the plan (`planned`) that would be held for an input whose current table is
    not there when they run. `reads` {lane: tables}, `states` {table: current_state}, `writers` {table: its lanes},
    `approved` the lanes whose run may fill a history of over `most` rows for the first time."""
    held = []
    for lane in sorted(planned):
        for table in sorted(set(reads.get(lane, ())) & set(states)):
            state, before = states[table], writers.get(table, set()) & planned & above(lane, upstream)
            if state["empty"] or lane in writers.get(table, set()):
                continue
            if before:
                small = state["rows"] is not None and state["rows"] <= most
                if state["built"] or small or before & approved:
                    continue
                why = f"first fill of {state['rows']} rows, over {most}: its writer {', '.join(sorted(before))} is not approved"
            elif state["at_head"]:
                continue
            else:
                why = "its current table does not stand at its rows and no lane before this one fills it"
            held.append({"lane": lane, "table": table, "why": why})
    return held


def check(load, planned, upstream, approved):
    """{"read": the inputs of `planned` that keep a current table, "built": those built once, "held": held_reads}.
    `load(table)` gives a table's catalog metadata, None when the catalog holds none."""
    contracts, first_fill = (json.loads((collect_lane.LAKEHOUSE_CONTRACTS / name).read_text(encoding="utf-8")) for name in (
        "industrial_complex_lakehouse_contracts.json", "lakehouse-maintenance.contract.json"))
    declared = collect_lane.lakekeeper_declaration()["lanes"]
    lanes = collect_lane.contract()["collect"]["lanes"]
    # A pinned read takes the table's history at a snapshot it holds, never its current table.
    reads = {lane: set(declared.get(lane, {}).get("select", [])) - set(lanes.get(lane, {}).get("pinned_reads", ()))
             for lane in planned}
    writers = {}
    for lane, grants in declared.items():
        for table in grants.get("write", []):
            writers.setdefault(table, set()).add(lane)
    kept = {table: contracts["contracts"][table]["current_table"] for tables in reads.values() for table in tables
            if contracts["contracts"].get(table, {}).get("current_table")}

    def state(table):
        history = load(table)
        return history and current_state(history, load(kept[table]))
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        states = {table: found for table, found in zip(kept, pool.map(state, kept), strict=True) if found}
    return {"read": len(states), "built": sum(state["built"] for state in states.values()),
            "held": held_reads(reads, states, writers, planned, upstream, approved,
                               first_fill["current_table_first_fill"]["max_history_rows"])}
