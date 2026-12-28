"""One question of production, asked once and deleted with this file (contract_check.ONCE): in one 시도, whether the
shapes gold.parcel_boundary is to be rebuilt with, chosen by place (parcel_shape.rs), are those it holds today, byte for
byte. The run names the editions they come from, not the table itself, whose contract holds only from its rebuild. The
answer is counts alone."""

import json

from foundation_dagster import door_comparison

NAME = "shape_comparison"
EDITIONS = "silver.parcel_boundary"
SHAPES = "gold.parcel_boundary"
SIDO = "36"


def question(sido):
    """One SELECT; `{source}` is the editions, the one table of these a run that names them may ask for by name. The
    table is read one row a number: until its rebuild is published, the place its contract keys it by is empty."""
    within = f"pnu >= '{sido}' AND pnu < '{sido}:'"
    numbers = door_comparison.current_rows(door_comparison.NUMBERS, "pnu, place_id", within,
                                           f"lakehouse.{door_comparison.NUMBERS}")
    registry = door_comparison.current_rows(door_comparison.REGISTRY, "place_id, status, current_code",
                                            "unit = 'parcel' AND place_id IN (SELECT place_id FROM numbers)",
                                            f"lakehouse.{door_comparison.REGISTRY}")
    return f"""WITH today AS MATERIALIZED (
  SELECT pnu, geometry_wkb, geometry_checksum_sha256, source_snapshot_id FROM (
    SELECT *, rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC NULLS LAST) AS newest
    FROM lakehouse.{SHAPES} WHERE {within})
  WHERE newest = 1 AND row_state IS DISTINCT FROM 'removed'),
numbers AS MATERIALIZED ({numbers}),
served AS MATERIALIZED (SELECT numbers.pnu FROM numbers JOIN ({registry}) AS place
  ON place.place_id = numbers.place_id AND place.current_code = numbers.pnu WHERE status = 'current'),
rebuilt AS (SELECT pnu, geometry_wkb, geometry_checksum_sha256, source_snapshot_id
  FROM {{source}} JOIN served USING (pnu)
  WHERE {within} AND valid_to_utc IS NULL AND source_snapshot_id = (SELECT max(source_snapshot_id) FROM today))
SELECT CASE WHEN rebuilt.pnu IS NULL THEN 'only today' WHEN today.pnu IS NULL THEN 'only rebuilt'
    WHEN rebuilt.geometry_wkb IS DISTINCT FROM today.geometry_wkb THEN 'another shape'
    WHEN rebuilt.geometry_checksum_sha256 IS DISTINCT FROM today.geometry_checksum_sha256
      OR rebuilt.source_snapshot_id IS DISTINCT FROM today.source_snapshot_id THEN 'the same shape, another label'
    ELSE 'same' END AS shape, count(*) AS parcels
FROM today FULL JOIN rebuilt USING (pnu) GROUP BY ALL ORDER BY ALL"""


def ask(read, log):
    for row in door_comparison.answered(read, NAME, EDITIONS, question(SIDO)):
        log(f"{NAME}: " + json.dumps({"sido": SIDO, **row}))
