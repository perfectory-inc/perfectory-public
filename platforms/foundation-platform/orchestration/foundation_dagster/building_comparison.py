"""One question of production, asked once and deleted with this file: does each building and each unit say, in the
documents the building and the unit price folders make under the place key, what it says in those read today? Both lanes
build the nation in one run, so here the folders' own SQL makes the documents of one 시도. The registers hold no row
newer than those read today were made of (2026-12-16), so what differs, the rules made. contract_check.py asks it beside
the checks of a small table, as the reader principal, which writes nothing; the run's log holds counts and reasons,
never a lot, an address or a name."""

import json
import re
from functools import partial

from foundation_dagster import collect_lane
from foundation_dagster.door_comparison import NUMBERS, REGISTRY, answered, current_rows

NAME = "building_comparison"
FOLDERS = {"gold.building_profile": "by-pnu/building-profile", "gold.unit_official_price": "by-pnu/unit-price"}
CODES = "silver.legal_dong_code_current"
TITLES, UNITS = "silver.building_register_title", "silver.building_register_unit"
# A 시도's documents are made and compared a slice of its places at a time: 인천's do not fit the task's memory at once.
SLICES = 8

# {table: its documents taken apart, a row for each thing one tells of} over `{documents}`.
ENTRIES = {"gold.building_profile": """
  SELECT 'document' AS part, place_id, '' AS holder, '' AS pk, CAST('{}' AS JSON) AS entry FROM {documents}
  UNION ALL SELECT 'building', place_id, '', b ->> 'register_pk', json_merge_patch(b, '{"units": null}')
    FROM (SELECT place_id, unnest(CAST(buildings_json AS JSON[])) AS b FROM {documents})
  UNION ALL SELECT 'unit of a building', place_id, holder, u ->> 'register_pk', u
    FROM (SELECT place_id, b ->> 'register_pk' AS holder, unnest(CAST(b -> 'units' AS JSON[])) AS u
      FROM (SELECT place_id, unnest(CAST(buildings_json AS JSON[])) AS b FROM {documents}))
  UNION ALL SELECT 'unit of no building', place_id, '', u ->> 'register_pk', u
    FROM (SELECT place_id, unnest(CAST(unlinked_units_json AS JSON[])) AS u FROM {documents})""",
           "gold.unit_official_price": """
  SELECT 'document' AS part, place_id, building_id AS holder, '' AS pk, CAST('{}' AS JSON) AS entry FROM {documents}
  UNION ALL SELECT 'priced unit', place_id, building_id, u ->> 'id', u
    FROM (SELECT place_id, building_id, unnest(CAST(units_json AS JSON[])) AS u FROM {documents})"""}

# What an entry read today says in the words of the new ones: its lot by its place, and no person's name.
RENAMED = {"gold.building_profile": """CASE WHEN part = 'building' THEN
      json_merge_patch(entry, json_object('parcel_id', e.place_id))
    WHEN part <> 'document' THEN json_merge_patch(entry, json_object('unit_pnu', NULL,
      'parcel_id', coalesce(own.place_id, e.place_id), 'dong_name', unnamed(entry ->> 'dong_name'),
      'building_name', unnamed(entry ->> 'building_name')))
    ELSE entry END""", "gold.unit_official_price": "entry"}


def folder_of(table):
    """The dataset folder of `table`: its definition, its SQL and its contracts by name, and what makes its functions."""
    import yaml  # which the image's code-versions stage has not

    root = collect_lane.PLATFORM_ROOT
    home = root / "datasets" / FOLDERS[table]
    folder = yaml.safe_load((home / "dataset.yaml").read_text(encoding="utf-8"))
    contracts = {name: (root / path).read_text(encoding="utf-8") for name, path in folder["contracts"].items()}
    functions = []
    for path in folder["functions"].values():
        text = (root / path).read_text(encoding="utf-8")
        for name, contract in contracts.items():
            text = text.replace(f"@{name}@", "('" + contract.replace("'", "''") + "'::JSON)")
        functions.append(text.strip().rstrip(";"))
    sql = {name: (home / name).read_text(encoding="utf-8")
           for name in [folder["sql"], *(step["sql"] for step in folder["steps"].values())]}
    return folder, sql, contracts, functions


def shown(table, columns, held):
    """The columns a step reads of `table`, a person's name emptied where the contract says one may stand."""
    return ", ".join(f"CASE WHEN NOT names_a_person({column}) THEN {column} END AS {column}"
                     if column in held.get(table, ()) else column for column in columns)


def script(table, sido):
    """The statements that leave `told`: for each kind of entry and what became of it, how many of how many places."""
    folder, sql, contracts, functions = folder_of(table)
    held = json.loads(contracts["person_name_words"])["columns"] if "person_name_words" in contracts else {}
    entries = ENTRIES[table]
    texts = "buildings_json, unlinked_units_json" if table == "gold.building_profile" else "building_id, units_json"
    titles, units = TITLES.replace(".", "_"), UNITS.replace(".", "_")

    def of(source, columns, rows):
        return f"({current_rows(source, columns, rows, f'lakehouse.{source}')})"

    def trimmed(column):
        return f"trim({column}, ' ')"

    yield "CREATE TEMP MACRO is_pnu(v) AS coalesce(regexp_full_match(v, '[0-9]{10}[1289][0-9]{8}'), false)"
    yield from functions
    # The door of the 시도's places (place_door.rs): their numbers, then those under the other codes of their dongs.
    born = f"place_unit >= '{sido}' AND place_unit < '{sido}:'"  # ':' comes next after '9'
    theirs = f"pnu IN (SELECT pnu FROM lakehouse.{NUMBERS} WHERE {born})"
    yield f"CREATE TEMP TABLE numbers AS SELECT * FROM {of(NUMBERS, 'pnu, place_id, place_unit', theirs)} WHERE {born}"
    yield f"""CREATE TEMP TABLE other_codes AS WITH former AS (
        SELECT code, current_code, hops FROM lakehouse.{CODES} WHERE status = 'current' AND hops > 0
        QUALIFY count(*) OVER (PARTITION BY current_code ORDER BY hops) = hops),
      dong AS (FROM former UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former),
      known AS (SELECT code AS held, current_code, hops AS held_hops FROM dong
        WHERE code IN (SELECT DISTINCT left(pnu, 10) FROM numbers))
      SELECT code, held FROM dong JOIN known USING (current_code)
      WHERE hops > held_hops OR code NOT IN (SELECT held FROM known)"""
    yield f"""CREATE TEMP TABLE other_numbers AS SELECT o.pnu, min(place_id) AS place_id, min(place_unit) AS place_unit
      FROM (SELECT code || substr(pnu, 11) AS pnu, place_id, place_unit
        FROM numbers JOIN other_codes ON held = left(pnu, 10)) o
      ANTI JOIN {of(NUMBERS, 'pnu', 'left(pnu, 10) IN (SELECT code FROM other_codes)')} h USING (pnu)
      GROUP BY o.pnu HAVING min(place_id) = max(place_id)"""
    yield "INSERT INTO numbers FROM other_numbers"
    parcels = "unit = 'parcel' AND place_id IN (SELECT place_id FROM numbers)"
    yield f"""CREATE TEMP TABLE served AS SELECT place_id, place_unit, pnu FROM (SELECT place_id, current_code AS pnu
      FROM {of(REGISTRY, 'place_id, status, current_code', parcels)} WHERE status = 'current')
      JOIN numbers USING (pnu, place_id)"""
    # The documents read today, which were kept by number: the 시도's by range, as their files are, then the few others.
    ours = f"pnu >= '{sido}' AND pnu < '{sido}:'"
    today = " UNION ALL FROM ".join(
        of(table, f"pnu, {texts}", rows).replace("PARTITION BY place_id", "PARTITION BY pnu")
        for rows in (ours, f"pnu IN (SELECT pnu FROM numbers WHERE NOT ({ours}))"))
    yield f"""CREATE TEMP TABLE today AS SELECT n.place_id, d.* EXCLUDE (pnu)
      FROM (FROM {today}) d LEFT JOIN numbers n USING (pnu)"""
    # Every register row that names one of these places, or a building that does.
    yield f"""CREATE TEMP TABLE titled AS SELECT DISTINCT mgm_bldrgst_pk AS pk FROM lakehouse.{TITLES}
      WHERE {trimmed('pnu')} IN (SELECT pnu FROM numbers)"""
    yield f"""CREATE TEMP TABLE linked AS
      SELECT DISTINCT mgm_bldrgst_pk AS pk, {trimmed('building_mgm_bldrgst_pk')} AS title FROM lakehouse.{UNITS}
      WHERE {trimmed('pnu')} IN (SELECT pnu FROM numbers)
        OR {trimmed('building_mgm_bldrgst_pk')} IN (SELECT pk FROM titled)"""
    # And those the documents read today tell of, whose numbers may be of no place now.
    yield f"""CREATE TEMP TABLE wanted AS SELECT pk FROM titled UNION SELECT pk FROM linked UNION SELECT title FROM linked
      UNION SELECT pk FROM ({entries.replace('{documents}', 'today')})"""
    reads = {}
    for step in folder["steps"].values():
        for given in step["reads"].values():
            reads.setdefault(given["table"], {"mgm_bldrgst_pk": None}).update(dict.fromkeys(given["columns"]))
    for source, columns in reads.items():
        rows = of(source, ", ".join(columns), "mgm_bldrgst_pk IN (SELECT pk FROM wanted)")
        yield f"CREATE TEMP TABLE {source.replace('.', '_')} AS SELECT * FROM {rows}"
    # A unit's own lot may be one of another 시도.
    others = f"pnu IN (SELECT {trimmed('pnu')} FROM {units}) AND pnu NOT IN (SELECT pnu FROM numbers)"
    yield f"""CREATE TEMP TABLE door AS SELECT pnu, place_id FROM numbers
      UNION ALL SELECT pnu, place_id FROM {of(NUMBERS, 'pnu, place_id', others)}"""
    for name, step in folder["steps"].items():
        given = ", ".join(f"{name} AS (SELECT {shown(rows['table'], rows['columns'], held)}"
                          f" FROM {rows['table'].replace('.', '_')})" for name, rows in step["reads"].items())
        columns = "".join(f", r.{column}" for column in step["columns"])
        yield (f"CREATE TEMP TABLE {name}_of AS SELECT DISTINCT n.place_id{columns} FROM (WITH {given} FROM (\n"
               f"{sql[step['sql']]}\n)) r JOIN numbers n ON n.pnu = r.pnu")
    # The number that says where each register row stands.
    pk = "u.mgm_bldrgst_pk" if table == "gold.building_profile" else "catalog_id('building_unit', u.mgm_bldrgst_pk)"
    yield f"""CREATE TEMP TABLE written AS SELECT {pk} AS pk, {trimmed('coalesce(t.pnu, u.pnu)')} AS pnu
      FROM {units} u LEFT JOIN {titles} t ON t.mgm_bldrgst_pk = evidenced_building(u) AND {trimmed('t.pnu')} <> ''
      UNION ALL SELECT mgm_bldrgst_pk, {trimmed('pnu')} FROM {titles}"""
    if held:
        yield "CREATE TEMP MACRO unnamed(name) AS CASE WHEN names_a_person(name) THEN '' ELSE name END"
    named = " OR ".join(f"names_a_person(entry ->> '{name}')" for name in ("dong_name", "building_name"))
    for at in range(SLICES):
        within = f"hash(place_id) % {SLICES} = {at}"
        for name in folder["steps"]:
            yield f"CREATE OR REPLACE TEMP VIEW {name} AS SELECT * FROM {name}_of WHERE {within}"
        yield f"""CREATE OR REPLACE TEMP TABLE now_told AS WITH made AS (SELECT * FROM (\n{sql[folder['sql']]}\n)
          WHERE place_id IN (SELECT place_id FROM served)) {entries.replace('{documents}', 'made')}"""
        yield f"""CREATE OR REPLACE TEMP TABLE was_told AS
          WITH e AS (WITH kept AS (SELECT * FROM today WHERE {within}) {entries.replace('{documents}', 'kept')})
          SELECT part, e.place_id, holder, pk, {RENAMED[table]} AS entry,
            {f"part LIKE 'unit%' AND ({named})" if held else 'FALSE'} AS named
          FROM e LEFT JOIN door own ON own.pnu = entry ->> 'unit_pnu'"""
        yield f"""{'CREATE TEMP TABLE told AS' if at == 0 else 'INSERT INTO told'} WITH pairs AS (
            SELECT part, place_id, pk, named, was.entry AS was, now.entry AS now
            FROM was_told was FULL JOIN now_told now USING (part, place_id, holder, pk)),
          compared AS (SELECT *, [k FOR k IN json_keys(was)
              IF json_extract(was, '$.' || k) IS DISTINCT FROM json_extract(now, '$.' || k)] AS differs,
              [k FOR k IN json_keys(now) IF NOT list_contains(json_keys(was), k)] AS added
            FROM pairs WHERE was IS NOT NULL AND now IS NOT NULL),
          apart AS (SELECT p.*, CASE WHEN p.place_id IS NULL THEN 'its document is of no place'
              WHEN part = 'document' THEN NULL WHEN w.pnu IS NULL THEN 'no register row'
              WHEN d.place_id IS NULL THEN 'its number has no place'
              WHEN d.place_id <> p.place_id THEN 'its number is of another place'
              WHEN d.pnu <> s.pnu THEN 'its number is a former one of this place'
              ELSE 'its number is the one in force' END AS why
            FROM pairs p LEFT JOIN written w USING (pk) LEFT JOIN door d ON d.pnu = w.pnu
              LEFT JOIN served s ON s.place_id = p.place_id WHERE was IS NULL OR now IS NULL),
          every AS (SELECT part, place_id, named, if(differs = [], 'same', 'differs') AS what, differs, added,
              NULL AS why FROM compared
            UNION ALL SELECT part, place_id, named, if(was IS NULL, 'came', 'gone'), NULL, NULL, why FROM apart)
          SELECT part, what, differs, added, why, count(*) AS entries, count(DISTINCT place_id) AS places,
            count(*) FILTER (named) AS named FROM every GROUP BY ALL"""


ANSWER = """SELECT part, what, differs, added, why, sum(entries)::BIGINT AS entries, sum(places)::BIGINT AS places,
  sum(named)::BIGINT AS named FROM told GROUP BY ALL ORDER BY ALL"""


def ask(asked_with, sido, read, log):
    """The question of `sido`, asked beside the checks of `asked_with`: one table after the other."""
    def quiet(queries):
        # What DuckDB says of a value it refused is the value.
        return [{**answer, "error": re.sub(r"'[^']*'|\"[^\"]*\"|\d{5,}", "…", answer["error"])[:600]}
                if answer.get("error") else answer for answer in read(queries)]

    for table in FOLDERS:
        # A question is one SELECT, whose text the publisher closes: this one ends it and opens another at its end.
        rows = answered(quiet, f"{NAME} {sido} {table}", asked_with, "FROM {source} LIMIT 0) AS q; "
                        + ";\n".join(script(table, sido)) + f";\nSELECT to_json(q)::VARCHAR FROM ({ANSWER}")
        for row in rows:
            log(f"{NAME}: " + json.dumps({"table": table, "sido": sido, **row}, ensure_ascii=False))


# {the table a run names: the question}. Two small tables, so that a run can ask of one 시도 alone.
ONCE = {"silver.sigungu_crosswalk": partial(ask, "silver.sigungu_crosswalk", "36"),
        "silver.legal_dong_code": partial(ask, "silver.legal_dong_code", "28")}
