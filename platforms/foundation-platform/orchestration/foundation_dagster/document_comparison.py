"""One question of production, asked once and deleted with this file: how the documents its lanes built anew by place for
SIDOS (each table's rebuild branch) differ from those built by lot number, which are read today (its `main`).
contract_check.py asks it beside the checks of gold.place_id_registry, as the reader principal, which writes nothing; the
answer is lines of the run's log."""

import json
import re

from foundation_dagster import collect_lane
from foundation_dagster.door_comparison import NUMBERS, REGISTRY, current_rows

NAME = "document_comparison"
# The table whose run asks it: none of DOCUMENTS, whose own checks would hold the rows read today to the new key.
ASKED_WITH = REGISTRY
# 세종 whole, then 인천, whose dongs were given new codes: a 시도 not built yet is not compared.
SIDOS = ("36", "28")


def of_them():
    """The numbers of the 시도 compared."""
    return " OR ".join(f"pnu >= '{sido}' AND pnu < '{sido}:'" for sido in SIDOS)


def told(document, entries, fields, where="TRUE"):
    """What the `entries` of `document` for which `where` (over one, `r`) say in `fields`, in one order."""
    return (f"coalesce(list_sort([CAST(json_extract_string(r, {fields}) AS VARCHAR)"
            f" FOR r IN json_extract({document}, '$.{entries}[*]') IF {where}]), [])")


def alike(entries, fields, where="TRUE"):
    return f"{told('was', entries, fields, where)} = {told('built', entries, fields, where)}"


MONTH = ["use_ym", "electricity_usage", "electricity_rows", "gas_usage", "gas_rows"]
OWNER = ["co_owner_serial_no", "ownership_kind_code", "ownership_kind_name", "state_agency_kind_code",
         "state_agency_kind_name", "ownership_change_reason_code", "ownership_change_reason", "ownership_changed_on",
         "co_owner_count"]
REPORT = ["demolition_kind_name", "demolition_start_date", "demolition_end_date", "demolition_loss_date",
          "building_count"]
# What a move and a right are told by under any number of their lot: under a new one the source counts them anew and
# tells what came of them since.
MOVE, UNIT = ["moved_at", "reason_code", "reason"], ["dong_name", "floor_name", "ho_name", "room_name"]
LAND = "gold.parcel_profile"
LAND_DOCUMENT = """to_json({'zonings': CAST(zonings_json AS JSON), 'characteristics': CAST(characteristics_json AS JSON),
    'forest_ledger': CAST(forest_ledger_json AS JSON), 'legal_dong': CAST(legal_dong_json AS JSON),
    'price': json_extract(price_json, ['price_per_m2', 'base_year', 'base_month', 'announced_date']),
    'transfers': CAST(transfer_history_json AS JSON), 'rights': CAST(land_rights_json AS JSON),
    'right_total': land_right_total})"""


def right_order(right):
    """Where `right` stands among a document's, which tells the first 200 alone."""
    names = ["right_serial_no", "dong_name", "floor_name", "ho_name", "room_name"]
    return f"[coalesce(name, '') FOR name IN json_extract_string({right}, {names})]"


WITHIN = f"""json_array_length(built, '$.rights') < 200
            OR {right_order("r")} <= {right_order("json_extract(built, '$.rights[#-1]')")}"""


# {table: (its document, {part of it: when it may be told otherwise though each source row hangs where it did})}: SQL
# over `was` and `built`.
OTHER_LOT = ["mgmt_key", "register_kind_name", "other_jibun"]
DOCUMENTS = {
    # The source's later month came on 2026-12-21: the months told before are told alike.
    "gold.parcel_energy_use": ("energy_json", {
        "months": "list_has_all({}, {})".format(told("was", "months", MONTH), told(
            "built", "months", MONTH,
            "json_extract_string(r, 'use_ym') <= json_extract_string(was, 'latest_use_ym')")),
        "latest_use_ym": "json_extract_string(was, 'latest_use_ym') < json_extract_string(built, 'latest_use_ym')"}),
    "gold.parcel_register_master": ("register_masters_json", {}),
    # A month brings inspections, whose rows name no lot; the 50 newest are told.
    "gold.parcel_building_permit": ("building_permits_json", {"regular_inspections": """
        json_array_length(built, '$.regular_inspections.records') = 50 OR list_has_all(
          json_extract(built, '$.regular_inspections.records[*]'), json_extract(was, '$.regular_inspections.records[*]'))"""}),
    # The other lot is told by its number of now, no longer by the one the source wrote.
    "gold.parcel_sub_parcel": ("sub_parcels_json", {
        entries: alike(entries, OTHER_LOT) for entries in ("on_other_parcels", "from_other_parcels")}),
    # Without the owners' residence since 2026-12-26, which the monthly edition does not say.
    "gold.parcel_ownership": ("ownership_json", {
        "owners": alike("owners", OWNER), "base_year_month": "TRUE", "data_reference_date": "TRUE"}),
    # With the closed registers since 2026-12-27: the reports told before are told alike.
    "gold.parcel_demolition": ("demolitions_json", {"records": alike(
        "records", REPORT, f"list_count(json_extract_string(r, {REPORT})) > 0")}),
    # Its transfers and rights are held one by one since 2026-12-26, where several had one key: each told before is told.
    LAND: (LAND_DOCUMENT, {
        "transfers": f"""list_has_all(json_extract(built, '$.transfers[*]'), json_extract(was, '$.transfers[*]'))
          OR before.pnu <> after.pnu
            AND list_has_all({told("built", "transfers", MOVE)}, {told("was", "transfers", MOVE)})""",
        "right_total": """CAST(json_extract(was, '$.right_total') AS BIGINT)
          < CAST(json_extract(built, '$.right_total') AS BIGINT)""",
        "rights": f"""list_has_all(json_extract(built, '$.rights[*]'),
            [r FOR r IN json_extract(was, '$.rights[*]') IF {WITHIN}])
          OR before.pnu <> after.pnu
            AND list_has_all({told("built", "rights", UNIT)}, {told("was", "rights", UNIT, WITHIN)})"""}),
}
FOLDERS = {"gold.parcel_energy_use": "energy", "gold.parcel_register_master": "register-masters",
           "gold.parcel_building_permit": "building-permits", "gold.parcel_sub_parcel": "sub-parcels",
           "gold.parcel_ownership": "ownership", "gold.parcel_demolition": "demolitions", LAND: "parcel-land"}
# The day after the documents read today were made, and the one after their lots' edition was registered.
MADE, REGISTERED = "2026-12-17", "2026-12-29"
# The sources whose every row came since, which say nothing of what changed (DOCUMENTS tells what each may add), and
# those that name no lot.
SINCE = {f"silver.{name}" for name in ("building_register_closed_main", "land_individual_price", "land_transfer_history",
                                       "land_right_registration", "juso_road_address", "juso_related_lot",
                                       "legal_dong_code", "land_use_zone_code",
                                       "building_maintenance_regular_inspection_history")} | {REGISTRY}


def sources(table):
    """What the sources of `table` say of the numbers in `theirs`, in the columns its folder reads: a row of each number
    and saying, how often it is told `now` and how much oftener than when the documents read today were made."""
    import yaml  # which the image's code-versions stage has not

    folder = yaml.safe_load((collect_lane.PLATFORM_ROOT / "datasets" / "by-pnu" / FOLDERS[table] / "dataset.yaml")
                            .read_text(encoding="utf-8"))
    for read in [read for part in (folder, *folder.get("steps", {}).values()) for read in part.get("reads", {}).values()]:
        source = read["table"]
        if source in SINCE:
            continue
        said = ", ".join(column for column in read["columns"] if column not in folder.get("renumbering_reissues", []))
        numbers = ["pnu", "sub_pnu"] if "sub_pnu" in said else ["pnu"]
        (key,) = re.findall(r"PARTITION BY (\w+) ORDER BY", current_rows(source, "", "", ""))
        named = " OR ".join(f"{number} IN (SELECT pnu FROM theirs)" for number in numbers)
        rows = named if key == "pnu" else f"{key} IN (SELECT {key} FROM lakehouse.{source} WHERE {named})"
        told_then_and_now = " UNION ALL ".join(
            current_rows(source, f"unnest([{', '.join(numbers)}]) AS pnu, hash({said}) AS said, {now} AS now", of,
                         f"lakehouse.{source}")
            for now, of in ((1, rows), (-1, f"({rows}) AND ingested_at_utc < '{MADE}'")))
        yield (f"SELECT '{source.partition('.')[2]}' AS source, pnu, said, count(*) FILTER (now > 0) AS now,"
               f" sum(now) AS more FROM ({told_then_and_now}) GROUP BY pnu, said")


def settings():
    """What makes `{source}` of each table the rows its lane built; `{table}` stays the rows readers read."""
    declared = collect_lane.rebuilds()
    return {collect_lane.REBUILD_BRANCHES_ENV: ",".join(
        f"{table}={collect_lane.rebuild_branch(declared[table])}" for table in DOCUMENTS)}


def question(table):
    """One SELECT: a 시도's places by what became of their document, the parts no rule explains (of a known one those told
    otherwise), and what does: `anew`, the sources that tell the place otherwise since, and `renamed`, those that tell it
    under another number of its lot. Of the land document also the `moves` told before, and those of them told now."""
    document, rules = DOCUMENTS[table]
    moves, kept_moves, summed = (
        f", {told('was', 'transfers', MOVE)} AS moves_was, {told('built', 'transfers', MOVE)} AS moves_built",
        ", len(moves_was) AS moves, len([m FOR m IN moves_was IF list_contains(moves_built, m)]) AS moves_kept",
        ", CAST(sum(moves) AS BIGINT) AS moves, CAST(sum(moves_kept) AS BIGINT) AS moves_kept") if table == LAND else ("", "", "")
    kept = " || ".join(["CAST([] AS VARCHAR[])", *(
        f"CASE WHEN {rule} THEN ['{part}'] ELSE [] END" for part, rule in rules.items())])
    columns, rows = f"pnu, place_id, CAST({document} AS JSON) AS document", of_them()
    read_today = current_rows(table, columns, rows, "{table}").replace("PARTITION BY place_id", "PARTITION BY pnu")
    parcels = current_rows(REGISTRY, "status, current_code", "unit = 'parcel'", f"lakehouse.{REGISTRY}")
    return f"""WITH numbers AS MATERIALIZED (
  SELECT pnu, place_id FROM ({current_rows(NUMBERS, "pnu, place_id", rows, f"lakehouse.{NUMBERS}")})),
before AS (SELECT numbers.place_id, count(*) AS documents, min(pnu) AS pnu, min(document) AS was
  FROM (SELECT pnu, document FROM ({read_today})) LEFT JOIN numbers USING (pnu)
  GROUP BY numbers.place_id, CASE WHEN numbers.place_id IS NULL THEN pnu END),
after AS (SELECT place_id, pnu, document AS built FROM ({current_rows(table, columns, rows, "{source}")})),
compared AS MATERIALIZED (SELECT place_id, pnu, [part FOR part IN parts IF NOT list_contains(kept, part)] AS broken,
    parts, CASE WHEN documents > 1 THEN 'several documents in one' WHEN was = built THEN 'same'
      WHEN built IS NULL THEN 'gone' WHEN broken = [] THEN 'known' WHEN was IS NULL THEN 'new' ELSE 'differs' END AS why{kept_moves}
  FROM (SELECT coalesce(after.place_id, before.place_id) AS place_id, coalesce(before.pnu, after.pnu) AS pnu,
      documents, was, built, {kept} AS kept,
      [part FOR part IN list_sort(list_distinct(list_concat(json_keys(was), json_keys(built))))
        IF json_extract(was, '$.' || part) IS DISTINCT FROM json_extract(built, '$.' || part)] AS parts{moves}
    FROM before FULL JOIN after ON after.place_id = before.place_id
    WHERE left(coalesce(after.pnu, before.pnu), 2) IN (SELECT left(pnu, 2) FROM after))),
unlike AS (SELECT DISTINCT place_id FROM compared WHERE why IN ('gone', 'new', 'differs')),
moved AS (SELECT code, current_code FROM lakehouse.silver.legal_dong_code_current WHERE status = 'current' AND hops > 0),
codes AS (FROM moved UNION ALL SELECT DISTINCT current_code, current_code FROM moved),
theirs AS MATERIALIZED (SELECT DISTINCT place_id, coalesce(codes.code, newest) || substr(pnu, 11) AS pnu
  FROM (SELECT place_id, pnu, coalesce(current_code, left(pnu, 10)) AS newest
    FROM numbers LEFT JOIN moved ON code = left(pnu, 10) WHERE place_id IN (FROM unlike))
  LEFT JOIN codes ON current_code = newest),
reasons AS (SELECT place_id, list_sort(list_distinct(list(source) FILTER (more <> 0))) AS anew,
    list_sort(list_distinct(list(source) FILTER (now > 0 AND said.pnu <> compared.pnu))) AS renamed
  FROM ({" UNION ALL ".join(sources(table))}) said JOIN theirs USING (pnu) JOIN compared USING (place_id)
  GROUP BY place_id),
born AS (SELECT place_id FROM lakehouse.{REGISTRY} WHERE unit = 'parcel' AND place_id IN (FROM unlike)
  GROUP BY place_id HAVING min(published_at_utc) >= '{REGISTERED}'),
ended AS (SELECT current_code FROM ({parcels}) WHERE status <> 'current')
SELECT left(compared.pnu, 2) AS sido, CASE WHEN why = 'new' AND place_id IN (FROM born) THEN 'new, its lot was born since'
    WHEN place_id IS NOT NULL THEN why WHEN compared.pnu IN (FROM ended) THEN 'gone, its lot ended since'
    ELSE 'gone, its number has no place' END AS why, nullif(anew, []) AS anew, nullif(renamed, []) AS renamed,
  CASE why WHEN 'differs' THEN broken WHEN 'known' THEN parts END AS parts,
  count(*) AS places{summed}, min(compared.pnu, 5) AS sample
FROM compared LEFT JOIN reasons USING (place_id) GROUP BY ALL ORDER BY sido, why, places DESC, anew, renamed, parts"""


def added():
    """One SELECT: how many places of a 시도 tell what the land document did not tell before."""
    built = current_rows(LAND, "pnu, regulations_json, road_addresses_json, price_json", of_them(), "{source}")
    return f"""SELECT left(pnu, 2) AS sido, count(*) AS places, count(regulations_json) AS with_a_plan,
  count(*) FILTER (json_array_length(regulations_json) > 0) AS with_regulations,
  count(*) FILTER (json_array_length(road_addresses_json) > 0) AS with_road_addresses, count(price_json) AS with_a_price,
  count(*) FILTER (json_array_length(price_json, '$.history') > 1) AS with_several_years,
  max(json_array_length(price_json, '$.history')) AS most_years
FROM ({built}) GROUP BY sido ORDER BY sido"""


def ask(read, log):
    """The question of each table; a table that was not compared is named once the others are told."""
    from foundation_dagster import contract_judge  # reads YAML, which the image's code-versions stage has not

    refused = []
    for answer in read([(table, question(table), None) for table in DOCUMENTS] + [(LAND, added(), None)]):
        if answer.get("error") or answer.get("absent"):
            refused.append(f"{answer['table']}: {answer.get('error', 'no such table')}")
        elif not answer["rows"]:
            answer["rows"] = [{"why": "none of them is built yet"}]
        for row in answer["rows"]:
            log(f"{NAME}: " + json.dumps({"table": answer["table"], **row}, ensure_ascii=False))
    if refused:
        raise contract_judge.NotCounted(f"{NAME}: {'; '.join(refused)}")
