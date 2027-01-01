"""The land documents of the places the release of gold_place_id_versions_build left: where each land is (parcel_places_sync),
then what the sources say of it, every section of the document in one run.

The sources are the sections' own test cases (datasets/parcel/<section>/tests), their lots put on those of the release: what
a section makes of its rows its folder holds. Here is whether every section is made on the catalog as production runs it, that
a run over the same tables puts nothing, and that a row for one land puts that land's file again and no other."""

import csv
import importlib.util
import json
import pathlib
import re

HERE = pathlib.Path(__file__).resolve().parent
PLATFORM = HERE.parents[2] / "platforms" / "foundation-platform"
SECTIONS = PLATFORM / "datasets" / "parcel"
# {section: what its folder says}
DEFINITIONS = {place.removeprefix("parcel/"): folder["definition"] for place, folder in json.loads(
    (PLATFORM / "config" / "dataset-folders.v1.json").read_text(encoding="utf-8"))["folders"].items() if place.startswith("parcel/")}
CONTRACTS = json.loads((PLATFORM / "contracts" / "lakehouse" / "industrial_complex_lakehouse_contracts.json")
                       .read_text(encoding="utf-8"))["contracts"]

spec = importlib.util.spec_from_file_location("release", HERE.parent / "gold_place_id_versions_build" / "lane.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

AT = release.AT
REGISTRY, PRICES = "gold.place_id_registry", "silver.land_individual_price"
# What a column no case names holds where its table must have one.
FILLED = {"string": "e2e", "timestamp": AT, "date": AT[:10], "int": 0, "long": 0, "boolean": False}
# The section whose rows a table has that several read: the others find their lands in them too.
OF = {"silver.land_characteristic": "characteristics", "silver.land_forest_register": "land_register",
      "silver.building_register_recap_title": "register_masters", "silver.land_transfer": "movements",
      "silver.building_register_title": "units"}
# {number: (its place, the number it was drawn under first)} of the lands the release serves, and the cases' lots on them.
LANDS = release.numbers(release.LAST)
FREE = iter(sorted(LANDS))
LOTS: dict[str, str] = {}


def given(table, rows):
    """`rows` of a table with what it must have besides."""
    must = {each["name"]: FILLED[each["logical_type"]] for each in CONTRACTS[table]["columns"] if each["required"]}
    # Another lane's run may have said of the same lots that they are gone: what is given here is the newer word.
    if "source_snapshot_id" in must:
        must["source_snapshot_id"] = "z-e2e"
    return [{**must, **{name: value for name, value in row.items() if value not in ("", None)}} for row in rows]


def lot(number):
    """The lot of the release a case's stands on; none once every one is taken."""
    if number not in LOTS and (free := next(FREE, None)) is not None:
        LOTS[number] = free
    return LOTS.get(number)


def moved(row, places):
    """A case's row on the lots of the release; none of one whose lot found no place there."""
    found = {name: lot(cell) if re.fullmatch(r"99999\d{14}", cell or "") else cell for name, cell in row.items()}
    if any(cell is None and row[name] for name, cell in found.items()):
        return None
    if "place_id" in found:
        found["place_id"] = LANDS[lot(places[found["place_id"]])][0]
    return found


def sources():
    """{table: its rows} of the first case of every section, the small ones first: the lots are fewer than the cases name."""
    cases = {}
    for name, definition in sorted(DEFINITIONS.items()):
        folder = SECTIONS / name
        tables = {name: read["table"] for part in (definition, *definition.get("steps", {}).values())
                  for name, read in part.get("reads", {}).items()}
        [case] = [path for path in (folder / "tests").iterdir() if path.name in ("one_edition", "listed")]
        read = {path.stem: list(csv.DictReader(path.open(encoding="utf-8"))) for path in (case / "in").glob("*.csv")}
        places = {row["place_id"]: row["pnu"] for row in read.pop("places")}
        for name, rows in read.items():
            if folder.name == OF.get(tables[name], folder.name) and tables[name] not in cases:
                cases[tables[name]] = (rows, places)
    # The numbers of the lands are the release's.
    cases.pop("gold.place_number", None)
    return {table: given(table, filter(None, (moved(row, places) for row in rows)))
            for table, (rows, places) in sorted(cases.items(), key=lambda each: len(each[1][0]))}


def rows():
    dongs = sorted({number[:10] for number in (*LANDS, *(first for _, first in LANDS.values()))})
    return {
        **sources(),
        "gold.parcel_marker": given("gold.parcel_marker", [
            {"place_id": place, "place_unit": first[:10], "pnu": number, "marker_lon": 127.123, "marker_lat": 36.123, "version_seq": 1}
            for number, (place, first) in LANDS.items()]),
        "silver.legal_dong_code": given("silver.legal_dong_code", [
            {"region_cd": dong, "full_name": f"가상도 가상시 {dong[5:8]}동", "status": "존재"} for dong in dongs])}


def priced():
    """A price of a land that had none."""
    known = {row["pnu"] for row in sources()[PRICES]}
    return {PRICES: given(PRICES, [{"pnu": max(set(LANDS) - known), "base_year": "2099", "base_month": "01",
                                    "price_per_m2": "7", "row_state": "active"}])}


ENVIRONMENT = {}
SIDOS = release.SIDOS
# Its rows are in tables the others write and count.
COMES_LAST = True
HELD = {REGISTRY: len(release.released(release.LAST)[REGISTRY])}
# {section: the dataset of the files it lies in}
FILE = {name: {"slow": "parcel", "daily": "parcel-daily", "unit": "unit", "unit_price": "unit-price"}[definition["file"]]
        for name, definition in DEFINITIONS.items()}


def made():
    """What a reader finds of each dataset: the sections some land says something in."""
    datasets = sorted(set(FILE.values()))
    return {"tables": [], "served": datasets, "questions": [
        [f"SELECT list(DISTINCT name ORDER BY name) AS says FROM (SELECT unnest(json_keys(document, '$.sections')) AS name "
         f"FROM served.\"{dataset}\")", [{"says": sorted([name for name, file in FILE.items() if file == dataset]
                                                         + ["place"] * (dataset == "parcel"))}]] for dataset in datasets]}


RUNS = [
    # A land whose place is not there has no document to say anything in. Each section says so of each 시도.
    {"unmet": ["ready"] * len(FILE) * len(SIDOS), "rows": HELD},
    {"lane": "parcel_places_sync", "summary": {"unnamed": 0}, "rows": HELD},
    {"summary": {"held": []}, "rows": HELD, "asks": [made()]},
    {"summary": {"held": [], "sections": {}, "files": 0}, "rows": HELD},
    {"arrived": priced(), "summary": {"held": [], "files": 1}, "rows": HELD},
]
