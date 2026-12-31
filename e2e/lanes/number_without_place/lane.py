"""Three numbers: one a place holds, one only the ledger has, with a building, and one only a building register names. The
first run finds the last two, beside the four lots the map's lane leaves on the ledger (gold_place_id_versions_build: its
last edition is left out, and no place holds them), and the next one, whose inputs did not move, leaves them. A person
then asks of that table alone: one the lane reads too, a file of the machine and a setting are refused. An answer kept is
a table of the next question."""

AT = "2026-12-01T00:00:00Z"
PLACED, ON_LEDGER, ON_REGISTER = ("9999900000100010000", "9999900000100020000", "9999900000100030000")

ENVIRONMENT = {}
COUNT = 2 + 4
FOUND = {"summary": {"table": "gold.number_without_place"}, "rows": {"gold.number_without_place": COUNT}}
ASKS = [{"tables": ["gold.number_without_place"], "questions": [
    ("SELECT count(*) AS n FROM lakehouse.gold.number_without_place", [{"n": COUNT}]),
    ("SELECT count(*) AS n FROM lakehouse.silver.land_forest_ledger__current", None),
    ("SELECT count(*) AS n FROM read_text('/etc/hostname')", None),
    ("SET lock_configuration = false", None),
    ("SELECT count(DISTINCT pnu) AS n FROM lakehouse.gold.number_without_place", [{"n": COUNT}]),
]}, {"tables": ["gold.number_without_place"], "keep": "e2e", "questions": [
    ("SELECT * FROM lakehouse.gold.number_without_place", [{"rows": COUNT}]),
]}, {"tables": [], "questions": [
    ("SELECT count(DISTINCT pnu) AS n FROM kept('e2e/*')", [{"n": COUNT}]),
    ("SELECT count(*) AS n FROM kept('e2e/2')", None),
]}]
RUNS = [FOUND, {**FOUND, "asks": ASKS}]


def rows():
    register = {"mgm_bldrgst_pk": "e2e", "register_parcel_key": "e2e", "normalization_status": "ok", "normalization_reason": "",
                "source_snapshot_id": "e2e", "bronze_object_key": "e2e", "valid_from_utc": AT, "ingested_at_utc": AT}
    return {
        "gold.place_id_bridge": [{
            "unit": "parcel", "scope": "99999", "place_id": "e2e", "code": PLACED, "valid_from": "2026-12-01", "release_id": "e2e",
            "published_at_utc": AT, "row_digest": "0" * 64, "version_seq": 1}],
        "silver.land_forest_ledger": [{
            "pnu": pnu, "area_m2": 1.0, "source_record_id": pnu, "source_snapshot_id": "e2e", "ingested_at_utc": AT}
            for pnu in (PLACED, ON_LEDGER)],
        "silver.building_register_title": [{
            **register, "title_row_id": "e2e", "pnu": ON_LEDGER, "main_or_annex_kind": "main"}],
        "silver.building_register_unit": [{
            **register, "unit_row_id": "e2e", "pnu": ON_REGISTER, "floor_kind": "above", "building_link_method": "e2e"}],
    }
