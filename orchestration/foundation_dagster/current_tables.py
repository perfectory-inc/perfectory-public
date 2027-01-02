"""Which lanes of a national plan would be held for a current table, asked before anything starts (2026-12-22: a run was
launched and stopped at six tables the plan itself fills first). prod-check code-changed-lanes prints it."""

import concurrent.futures
import json

from foundation_dagster import collect_lane, table_release


def current_state(table, marked):
    """How readers find `table` and its current table, as the mark `marked` of its set names them: a reader takes the
    current table alone and is held without it (the publisher's load_current_pin). Of a set with no mark yet none is
    known to be built."""
    named = marked["tables"].get(table) if marked else {}
    return {"empty": named is None, "built": "current" in (named or {})}


def above(lane, upstream):
    """The lanes that end before `lane` starts: those it reads, and those they read."""
    found, todo = set(), [lane]
    while todo:
        new = upstream.get(todo.pop(), set()) - found
        found |= new
        todo.extend(new)
    return found


def held_reads(reads, states, writers, planned, upstream):
    """[{lane, table, why}] of the lanes of the plan (`planned`) that would be held for an input whose current table is
    not there when they run. `reads` {lane: tables}, `states` {table: current_state}, `writers` {table: its lanes}.
    A writer of the plan that runs before the lane fills the table, a first time too (lanes.py first_build_environment)."""
    held = []
    for lane in sorted(planned):
        for table in sorted(set(reads.get(lane, ())) & set(states)):
            state, writing = states[table], writers.get(table, set())
            if state["empty"] or state["built"] or lane in writing or writing & planned & above(lane, upstream):
                continue
            held.append({"lane": lane, "table": table,
                         "why": "the edition readers read has no current table of it and no lane before this one fills it"})
    return held


def check(load, planned, upstream):
    """{"read": the inputs of `planned` that keep a current table, "built": those built once, "held": held_reads}.
    `load(table)` gives a table's catalog metadata, None when the catalog holds none."""
    contracts = json.loads((collect_lane.LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json")
                           .read_text(encoding="utf-8"))
    declared = collect_lane.lakekeeper_declaration()["lanes"]
    lanes = collect_lane.contract()["collect"]["lanes"]
    # A pinned read takes the table's history at a snapshot it holds, never its current table.
    reads = {lane: set(declared.get(lane, {}).get("select", [])) - set(lanes.get(lane, {}).get("pinned_reads", ()))
             for lane in planned}
    writers = {}
    for lane, grants in declared.items():
        for table in grants.get("write", []):
            writers.setdefault(table, set()).add(lane)
    first = table_release.carriers(sorted({table for tables in reads.values() for table in tables
                                           if contracts["contracts"].get(table, {}).get("current_table")}))
    carrying = sorted(set(first.values()))
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        loaded = dict(zip(carrying, pool.map(load, carrying), strict=True))
    states = {table: current_state(table, table_release.mark(loaded[on])) for table, on in first.items() if loaded[on]}
    return {"read": len(states), "built": sum(state["built"] for state in states.values()),
            "held": held_reads(reads, states, writers, planned, upstream)}
