"""One question of production, asked once and deleted with this file (contract_check.ONCE): what became of each registered
factory's lot when its address was read again. The table keeps every load of an edition whole, so the last two loads of
its newest edition are the reading before and the one after."""

import json

from foundation_dagster import door_comparison

NAME = "register_links"
REGISTER = "silver.registered_factory"


def question():
    """A line for each thing that became of the rows; the lost and the moved are named by their line of the file."""
    numbers = door_comparison.current_rows(door_comparison.NUMBERS, "pnu, place_id", "pnu IN (SELECT pnu FROM loads)",
                                           f"lakehouse.{door_comparison.NUMBERS}")
    return f"""WITH loads AS (SELECT source_line_number AS line, pnu, pnu_basis AS basis, pnu_unresolved_reason AS reason,
    dense_rank() OVER (ORDER BY ingested_at_utc DESC) AS back
  FROM {{source}} WHERE source_snapshot_id = (SELECT max(source_snapshot_id) FROM {{source}}) QUALIFY back <= 2),
held AS (SELECT loads.*, n.place_id AS place FROM loads LEFT JOIN ({numbers}) n USING (pnu)),
pairs AS (SELECT line, CASE WHEN before.line IS NULL OR now.line IS NULL THEN 'read once'
    WHEN before.pnu IS NULL AND now.pnu IS NULL THEN 'unplaced both times' WHEN before.pnu IS NULL THEN 'placed now'
    WHEN now.pnu IS NULL THEN 'lost' WHEN before.pnu = now.pnu THEN 'same'
    WHEN before.place = now.place THEN 'another number of its lot' ELSE 'moved' END AS became,
    before.place IS NOT NULL AS on_a_lot_before, now.place IS NOT NULL AS on_a_lot, now.basis, now.reason
  FROM (FROM held WHERE back = 2) before FULL JOIN (FROM held WHERE back = 1) now USING (line))
SELECT became, on_a_lot_before, on_a_lot, basis, reason, count(*) AS rows,
  (list(line ORDER BY line) FILTER (WHERE became IN ('lost', 'moved')))[:200] AS lines
FROM pairs GROUP BY ALL ORDER BY ALL"""


def ask(read, log):
    for row in door_comparison.answered(read, NAME, REGISTER, question()):
        log(f"{NAME}: " + json.dumps({key: value for key, value in row.items() if value is not None}, ensure_ascii=False))
