#!/usr/bin/env python3
"""Are the Silver tables a lane's Gold is built from loaded yet (created and committed to)? (root ADR-0471)

    gold_input_readiness.py <gold table>    `ready ...` (exit 0) or `waiting ...` (exit 75)

The Gold planner refuses a table one of whose inputs does not exist (gold_rebuild.plan: a required
input, or an optional one not named under absent_inputs_accepted), but only inside the gold step, under
Spark, after the cut-over claimed the spark pool and waited for what ran. On 2026-11-09 four cut-overs
failed so in under 75 s (parcel-court-auction 11:59Z and 17:30Z, parcel-building-permits 16:58Z with
8 of its Silver tables not loaded, parcel-nearby 17:42Z with 7), each paging, and the parcel-nearby run
of 18:42Z held the claim behind two Spark jobs for more than 18 minutes while the start of the
data.go.kr load that makes its seven tables waited in the queue behind that claim. This asks the
planner's question first, over the catalog's REST API (iceberg_metadata.py), no Spark and no claim,
with the planner's own input lists (gold_rebuild.producer_inputs) and acceptances. An input not loaded
yet is not ready, not broken: the cut-over records `waiting` and ends (by-pnu-lane-cutover.sh, the
`inputs` step).

A producer that imports Spark at module level (the panel producers) names its inputs only under Spark;
for it the answer is `ready`, saying so, and the planner checks them in the gold step as before.
Exits 65 when it cannot tell (no catalog, a table it cannot read): the cut-over then stops. Waiting is
75 (EX_TEMPFAIL), not 1: an uncaught error exits 1 too, and must fail the step, not wait it out.
"""

from __future__ import annotations

import importlib
import sys
from pathlib import Path

PLATFORM = Path(__file__).resolve().parents[2]
for relative in ("infra/lakehouse/spark/jobs", "scripts/ops"):
    sys.path.insert(0, str(PLATFORM / relative))


def required_inputs(gold_table: str) -> tuple[str, ...] | None:
    """The inputs of `gold_table` whose absence the planner refuses: the producer's required inputs and
    its optional ones the contract does not accept absent; None when the producer cannot be imported
    without Spark."""
    import gold_rebuild  # noqa: PLC0415

    entry = gold_rebuild.load_contract()["tables"].get(gold_table)
    if entry is None:
        graph = graph_inputs(gold_table)
        if graph is None:
            raise ValueError(f"{gold_table} is not a table of gold-panel-rebuild.contract.json or one the "
                             "publisher builds")
        return graph
    try:
        producer = importlib.import_module(entry["producer"])
    except ModuleNotFoundError as error:
        if error.name != "pyspark" and not (error.name or "").startswith("pyspark."):
            raise
        return None
    required, optional, _ = gold_rebuild.producer_inputs(producer, entry)
    accepted = entry.get("absent_inputs_accepted", {})
    return (*required, *(name for name in optional if name not in accepted))


GRAPH = PLATFORM / "docs" / "catalog" / "pipeline-graph.v1.json"


def graph_inputs(gold_table: str, graph_path: Path = GRAPH) -> tuple[str, ...] | None:
    """The inputs of a table of appended row versions the publisher builds (root ADR-0564): every table
    the pipeline graph feeds it from, which its build pins and reads at their heads and refuses to run
    without. None for a table the graph does not hold, or one no data edge feeds."""
    import json  # noqa: PLC0415

    import platform_contracts  # noqa: PLC0415

    if platform_contracts.replaced_of(gold_table) is None:
        return None
    graph = json.loads(graph_path.read_text(encoding="utf-8"))
    nodes = {node["id"]: node for node in graph["nodes"]}
    targets = {node["id"] for node in graph["nodes"] if node.get("table_name") == gold_table}
    inputs = sorted({nodes[edge["from"]]["table_name"] for edge in graph["edges"]
                     if edge["to"] in targets and nodes[edge["from"]].get("table_name")})
    return tuple(inputs) or None


def verdict(gold_table: str, required: tuple[str, ...] | None, loaded) -> tuple[bool, str]:
    """`loaded(name)`: True (it has a snapshot), False, or raises when the catalog cannot tell."""
    if required is None:
        return True, f"ready {gold_table}: its producer names its inputs only under Spark; the gold step's planner checks them"
    missing = [name for name in required if not loaded(name)]
    if missing:
        return False, f"waiting {gold_table}: {len(missing)} of the {len(required)} inputs its planner requires not loaded yet: {', '.join(missing)}"
    return True, f"ready {gold_table}: the {len(required)} inputs its planner requires exist"


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 64
    import iceberg_metadata  # noqa: PLC0415

    try:
        required = required_inputs(argv[0])
    except ValueError as error:
        print(error, file=sys.stderr)
        return 64
    if required is None:
        print(verdict(argv[0], None, None)[1])
        return 0
    try:
        catalog = iceberg_metadata.Catalog("FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_READER_TOKEN",
                                           "foundation-gold-input-readiness")

        def loaded(name: str) -> bool:
            # A table created but never committed to is not loaded either: its pin would be null and the
            # producer refuses it under Spark (2026-11-10 02:57Z..13:43Z: parcel-nearby, six Silver tables
            # created empty by a data.go.kr load that then failed, three gold steps crashed).
            return catalog.table(name, absent_ok=True)["head"] is not None

        ready, line = verdict(argv[0], required, loaded)
    except Exception as error:  # noqa: BLE001 - any failure to read means "cannot tell"
        print(f"cannot tell: {argv[0]}'s inputs unreadable: {error}", file=sys.stderr)
        return 65
    print(line)
    return 0 if ready else 75


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
