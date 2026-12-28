"""One question of production, asked once and deleted with this file: of every parcel number the parcel folders' sources
write, which lot the old way finds (the number under its dong's served code, then the lot shown under it) and which the
door finds (gold.place_number, then the other codes of its dong). contract_check.py asks it beside the checks of
gold.place_number, as the reader principal, which writes nothing; the answer is lines of the run's log."""

import json
import tempfile

from foundation_dagster import collect_lane

NAME = "door_comparison"
NUMBERS = "gold.place_number"
REGISTRY = "gold.place_id_registry"
# What would unhang a row that hangs today, or hang it elsewhere: each dong of these is a line of its own.
STOPS = ("another place", "lost", "lost, two places")
# The Silver tables whose rows a folder hangs on a lot, with the column that names it.
SOURCES = [(f"silver.{name}", "pnu") for name in """
building_energy_monthly_electricity building_energy_monthly_gas building_permit_annex_parking
building_permit_basis_outline building_permit_building_outline building_permit_demolition_loss
building_permit_floor_overview building_permit_major_repair building_permit_parking building_permit_site_location
building_permit_structure_ledger building_permit_temporary_building building_register_closed_main
building_register_master building_register_sewage_facility building_register_sub_parcel building_register_title
building_register_unit building_register_unit_area court_auction_item court_auction_sale_result
employment_insurance_workplace housing_permit_basis_outline juso_related_lot juso_road_address land_characteristic
land_forest_ledger land_individual_price land_ownership land_right_registration land_transfer_history land_use_plan
onbid_real_estate_item registered_factory unit_official_price""".split()] + [
    ("silver.building_register_sub_parcel", "sub_pnu")]
# How many sources one call of the reader is asked of.
CALL = 6


def current_rows(table, columns, rows, source):
    """The current rows of `table` by its contract's rule, read from `source`."""
    from foundation_dagster import contract_judge

    contract, _, _ = contract_judge.contract_of(collect_lane.CONTRACTS / f"{table}.odcs.yaml")
    rule = next(item["value"] for item in contract["customProperties"] if item["property"] == contract_judge.CURRENT_ROWS)
    return rule.replace("{columns}", columns).replace("{filter}", rows).replace("{source}", source)


def script(statements, answer):
    """A question of several statements: the publisher closes a question as one SELECT, so this one ends it at once and
    opens another over `answer`."""
    return "FROM {source} LIMIT 0) AS q;\n" + ";\n".join(statements) + f";\nSELECT to_json(q)::VARCHAR FROM ({answer}"


def ways():
    """The statements that stand both ways on the run's disk, one after the other: at once the nation's lots and numbers
    do not fit the task's memory. A number is an unsigned integer, eight bytes. They leave `verdicts`, what became of
    each number a lot holds, and the tables a number none holds is looked up in."""
    registry = current_rows(REGISTRY, "place_id, status, current_code", "unit = 'parcel'", f"lakehouse.{REGISTRY}")
    numbers = current_rows(NUMBERS, "pnu, place_id", "TRUE", f"lakehouse.{NUMBERS}")
    yield f"""CREATE TABLE shown AS SELECT TRY_CAST(current_code AS UBIGINT) AS pnu, CAST(place_id AS UUID) AS place
  FROM ({registry}) WHERE status = 'current' AND current_code IS NOT NULL"""
    yield f"""CREATE TABLE numbers AS SELECT TRY_CAST(pnu AS UBIGINT) AS pnu, CAST(place_id AS UUID) AS place
  FROM ({numbers})"""
    yield """CREATE TABLE renumbered AS WITH changes AS (SELECT * FROM lakehouse.silver.legal_dong_code_change
  WHERE coalesce(old_code, '') <> '' AND coalesce(new_code, '') <> ''),
pairs AS (SELECT old_code, new_code,
    arg_min(coalesce(level, ''), coalesce(nullif(CAST(effective_date AS VARCHAR), ''), '~')) AS level
  FROM changes c WHERE kind = 'pair' AND (starts_with(coalesce(source, ''), 'steward:') OR NOT EXISTS (
    SELECT 1 FROM changes w WHERE w.kind = 'supersession' AND w.old_code = c.old_code AND w.new_code = c.new_code))
  GROUP BY old_code, new_code, coalesce(source, '')),
leaf AS (SELECT DISTINCT CAST(old_code AS UBIGINT) AS old_code, CAST(new_code AS UBIGINT) AS new_code
  FROM pairs WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code),
one AS (SELECT old_code, new_code FROM leaf
  QUALIFY count(*) OVER (PARTITION BY old_code) = 1 AND count(*) OVER (PARTITION BY new_code) = 1),
served AS (SELECT DISTINCT pnu // 1000000000 AS code FROM shown),
both_ways AS (SELECT old_code AS src, new_code AS dst,
    NOT EXISTS (SELECT 1 FROM one back WHERE back.old_code = p.new_code AND back.new_code = p.old_code) AS forward
  FROM one p UNION ALL SELECT new_code, old_code, FALSE FROM one)
SELECT src, min(dst) AS dst FROM (SELECT DISTINCT src, dst FROM both_ways
    WHERE dst IN (SELECT code FROM served) AND (forward OR src NOT IN (SELECT code FROM served)))
  GROUP BY src HAVING count(*) = 1"""
    yield """CREATE TABLE other_codes AS WITH former AS (SELECT CAST(code AS UBIGINT) AS code,
    CAST(current_code AS UBIGINT) AS current_code, hops
  FROM lakehouse.silver.legal_dong_code_current WHERE status = 'current' AND hops > 0
  QUALIFY count(*) OVER (PARTITION BY current_code ORDER BY hops) = hops),
dong AS (FROM former UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former),
known AS (SELECT code AS held, current_code, hops AS held_hops FROM dong
  WHERE code IN (SELECT DISTINCT pnu // 1000000000 FROM numbers))
SELECT code, held FROM dong JOIN known USING (current_code)
  WHERE hops > held_hops OR code NOT IN (SELECT held FROM known)"""
    yield """CREATE TABLE verdicts AS SELECT numbers.pnu, CAST(CASE WHEN was.place IS NULL THEN 'new, a former number'
    WHEN was.place <> numbers.place THEN 'another place' ELSE 'same' END
    AS ENUM ('same', 'another place', 'new, a former number')) AS why
  FROM numbers LEFT JOIN renumbered ON src = numbers.pnu // 1000000000
  LEFT JOIN shown was ON was.pnu = coalesce(dst * 1000000000 + numbers.pnu % 1000000000, numbers.pnu)"""


def question(column):
    """What became of the numbers `column` of `{source}` writes, over the tables `ways` leaves."""
    return f"""WITH seen AS MATERIALIZED (
  SELECT why, CASE WHEN why IS DISTINCT FROM 'same' THEN pnu END AS pnu, count(*) AS n
  FROM (SELECT TRY_CAST({column} AS UBIGINT) AS pnu FROM {{source}}) LEFT JOIN verdicts USING (pnu) GROUP BY ALL),
unheld AS MATERIALIZED (SELECT pnu FROM seen WHERE why IS NULL AND pnu IS NOT NULL),
again AS (SELECT asked, count(DISTINCT place) AS places, min(place) AS place FROM (
    SELECT unheld.pnu AS asked, held * 1000000000 + unheld.pnu % 1000000000 AS pnu
    FROM unheld JOIN other_codes ON code = unheld.pnu // 1000000000) JOIN numbers USING (pnu) GROUP BY asked),
found AS (SELECT unheld.pnu, CASE
    WHEN places > 1 THEN CASE WHEN was.place IS NULL THEN 'none, two places' ELSE 'lost, two places' END
    WHEN places IS NULL THEN CASE WHEN was.place IS NULL THEN 'none' ELSE 'lost' END
    WHEN was.place IS NULL THEN 'new, another code'
    WHEN was.place <> again.place THEN 'another place' ELSE 'same' END AS why
  FROM unheld LEFT JOIN renumbered ON src = unheld.pnu // 1000000000
  LEFT JOIN shown was ON was.pnu = coalesce(dst * 1000000000 + unheld.pnu % 1000000000, unheld.pnu)
  LEFT JOIN again ON asked = unheld.pnu),
told AS (SELECT coalesce(CAST(seen.why AS VARCHAR), found.why, 'no number') AS why, seen.pnu,
    seen.pnu // 1000000000 AS code, n FROM seen LEFT JOIN found ON seen.why IS NULL AND found.pnu = seen.pnu)
SELECT why, CASE WHEN why IN {STOPS} THEN code END AS dong, count(pnu) AS numbers, CAST(sum(n) AS BIGINT) AS rows,
  count(DISTINCT code) AS dongs, min(pnu, 5) AS sample
FROM told GROUP BY ALL ORDER BY why, dong"""


def answered(read, name, table, sql):
    """The rows `sql` answers of `table`, `read` as contract_checks reads; NotCounted when it answered none."""
    from foundation_dagster import contract_judge

    [answer] = read([(table, sql, None)])
    if answer.get("error") or answer.get("absent"):
        raise contract_judge.NotCounted(f"{name}: {answer.get('error', 'no such table')}")
    return answer["rows"]


def ask(read, log):
    """The question: a line for each source's rows, then one for each source and what became of its numbers. `same`
    counts rows; its numbers are only those no lot has as they are written. A source that was not answered leaves the
    whole unanswered: the others are told, and the run fails naming it."""
    from foundation_dagster import contract_judge  # reads YAML, which the image's code-versions stage has not

    refused, sources = [], []
    counted = read([(source, "SELECT count(*) AS rows FROM {source}", None) for source, _ in SOURCES])
    for source, answer in zip(SOURCES, counted, strict=True):
        log(f"{NAME}: " + json.dumps({key: answer[key] for key in ("table", "rows", "absent", "error") if key in answer}))
        if answer.get("error") or answer.get("absent"):
            refused.append(f"{source[0]}: {answer.get('error', 'no such table')}")
        elif answer["rows"][0]["rows"]:
            sources.append(source)
    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        kept = [f"ATTACH IF NOT EXISTS '{work}/kept.duckdb' AS kept", "USE kept"]
        answered(read, NAME, NUMBERS, script([*kept, *ways()], "SELECT count(*) AS numbers FROM verdicts"))
        for at in range(0, len(sources), CALL):
            asked = sources[at:at + CALL]
            answers = read([(table, script(kept, question(column)), None) for table, column in asked])
            for source, answer in zip(asked, answers, strict=True):
                if answer.get("error"):
                    refused.append(f"{'.'.join(source)}: {answer['error']}")
                for row in answer["rows"]:
                    log(f"{NAME}: " + json.dumps({"source": ".".join(source), **row}))
    if refused:
        raise contract_judge.NotCounted(f"{NAME}: {'; '.join(refused)}")
