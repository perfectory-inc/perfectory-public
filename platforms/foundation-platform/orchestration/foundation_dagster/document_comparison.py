"""One question of production, asked once and deleted with this file: how the documents its lanes built anew by place for
SIDOS (each table's rebuild branch) differ from those built by lot number, which are read today (its `main`).
contract_check.py asks it beside the checks of gold.place_id_registry, as the reader principal, which writes nothing; the
answer is lines of the run's log."""

import json

from foundation_dagster import collect_lane
from foundation_dagster.door_comparison import NUMBERS, REGISTRY, current_rows

NAME = "document_comparison"
# The table whose run asks it: none of DOCUMENTS, whose own checks would hold the rows read today to the new key.
ASKED_WITH = REGISTRY
# 세종 whole, then 인천, whose dongs were given new codes: a 시도 not built yet is not compared.
SIDOS = ("36", "28")
OF_THEM = " OR ".join(f"pnu >= '{sido}' AND pnu < '{int(sido) + 1}'" for sido in SIDOS)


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
UNITS = ["unit_owner_total", "unit_owner_kinds", "latest_changed_on", "base_year_month", "data_reference_date"]
REPORT = ["demolition_kind_name", "demolition_start_date", "demolition_end_date", "demolition_loss_date",
          "building_count"]
LAND = "gold.parcel_profile"
# The parts of the land document whose sources gave nothing since; its price is the newest year's, told before too.
LAND_PARTS = ["zonings", "characteristics", "forest_ledger", "legal_dong", "price"]
LAND_DOCUMENT = """to_json({'zonings': CAST(zonings_json AS JSON), 'characteristics': CAST(characteristics_json AS JSON),
    'forest_ledger': CAST(forest_ledger_json AS JSON), 'legal_dong': CAST(legal_dong_json AS JSON),
    'price': json_extract(price_json, ['price_per_m2', 'base_year', 'base_month', 'announced_date']),
    'transfers': CAST(transfer_history_json AS JSON), 'rights': CAST(land_rights_json AS JSON),
    'right_total': land_right_total})"""


def right_order(right):
    """Where `right` stands among a document's, which tells the first 200 alone."""
    names = ["right_serial_no", "dong_name", "floor_name", "ho_name", "room_name"]
    return f"[coalesce(name, '') FOR name IN json_extract_string({right}, {names})]"


# {table: (its document, why one may differ though each source row hangs where it did)}: SQL over `was` and `built`.
DOCUMENTS = {
    # The source's later month came on 2026-12-21: the months told before are told alike.
    "gold.parcel_energy_use": ("energy_json", "was IS NOT NULL AND list_has_all({}, {})".format(
        told("was", "months", MONTH), told("built", "months", MONTH, "json_extract_string(r, 'use_ym') <= "
                                           "json_extract_string(was, 'latest_use_ym')"))),
    "gold.parcel_register_master": ("register_masters_json", "FALSE"),
    "gold.parcel_building_permit": ("building_permits_json", "FALSE"),
    "gold.parcel_sub_parcel": ("sub_parcels_json", "FALSE"),
    # Without the owners' residence since 2026-12-26, which the monthly edition does not say.
    "gold.parcel_ownership": ("ownership_json", f"{alike('owners', OWNER)}"
                              f" AND json_extract(was, {UNITS}) = json_extract(built, {UNITS})"),
    # With the closed registers since 2026-12-27: the reports told before are told alike.
    "gold.parcel_demolition": ("demolitions_json", alike(
        "records", REPORT, f"list_count(json_extract_string(r, {REPORT})) > 0")),
    # Its transfers and rights are held one by one since 2026-12-26, where several had one key: each told before is told.
    LAND: (LAND_DOCUMENT, f"""was IS NOT NULL AND json_extract(was, {LAND_PARTS}) = json_extract(built, {LAND_PARTS})
      AND list_has_all(json_extract(built, '$.transfers[*]'), json_extract(was, '$.transfers[*]'))
      AND CAST(json_extract(was, '$.right_total') AS BIGINT) <= CAST(json_extract(built, '$.right_total') AS BIGINT)
      AND list_has_all(json_extract(built, '$.rights[*]'), [r FOR r IN json_extract(was, '$.rights[*]')
        IF json_array_length(built, '$.rights') < 200
          OR {right_order("r")} <= {right_order("json_extract(built, '$.rights[#-1]')")}])"""),
}


def settings():
    """What makes `{source}` of each table the rows its lane built; `{table}` stays the rows readers read."""
    declared = collect_lane.rebuilds()
    return {collect_lane.REBUILD_BRANCHES_ENV: ",".join(
        f"{table}={collect_lane.rebuild_branch(declared[table])}" for table in DOCUMENTS)}


def question(table):
    """One SELECT: a 시도's places by what became of their document, and the parts that differ."""
    document, known = DOCUMENTS[table]
    columns = f"pnu, place_id, CAST({document} AS JSON) AS document"
    read_today = current_rows(table, columns, OF_THEM, "{table}").replace("PARTITION BY place_id", "PARTITION BY pnu")
    return f"""WITH numbers AS MATERIALIZED (
  SELECT pnu, place_id FROM ({current_rows(NUMBERS, "pnu, place_id", OF_THEM, f"lakehouse.{NUMBERS}")})),
several AS (SELECT place_id FROM numbers GROUP BY place_id HAVING count(*) > 1),
before AS (SELECT numbers.place_id, count(*) AS documents, min(pnu) AS pnu, min(document) AS was
  FROM (SELECT pnu, document FROM ({read_today})) LEFT JOIN numbers USING (pnu)
  GROUP BY numbers.place_id, CASE WHEN numbers.place_id IS NULL THEN pnu END),
after AS (SELECT place_id, pnu, document AS built FROM ({current_rows(table, columns, OF_THEM, "{source}")})),
compared AS (SELECT coalesce(after.pnu, before.pnu) AS pnu, was, built,
    coalesce(after.place_id, before.place_id) IN (FROM several) AS renumbered,
    CASE WHEN built IS NULL AND before.place_id IS NULL THEN 'gone, its number has no place'
      WHEN documents > 1 THEN 'several documents in one' WHEN was = built THEN 'same'
      WHEN built IS NULL THEN 'gone' WHEN {known} THEN 'known' WHEN was IS NULL THEN 'new' ELSE 'differs' END AS why
  FROM before FULL JOIN after ON after.place_id = before.place_id)
SELECT left(pnu, 2) AS sido, why, renumbered, CASE WHEN why IN ('differs', 'known') THEN list_sort([part FOR part IN
    list_distinct(list_concat(json_keys(was), json_keys(built)))
    IF json_extract(was, '$.' || part) IS DISTINCT FROM json_extract(built, '$.' || part)]) END AS parts,
  count(*) AS places, min(pnu, 5) AS sample
FROM compared WHERE left(pnu, 2) IN (SELECT left(pnu, 2) FROM after)
GROUP BY sido, why, renumbered, parts ORDER BY sido, why, renumbered, places DESC"""


def added():
    """One SELECT: how many places of a 시도 tell what the land document did not tell before."""
    built = current_rows(LAND, "pnu, regulations_json, road_addresses_json, price_json", OF_THEM, "{source}")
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
