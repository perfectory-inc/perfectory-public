"""A made-up map of five editions, from an empty registry to the release that serves the fourth: the lineage
between them, their parcels in the registry, every edition it lacks in one run, the numbers the release answers and the
shape each place is served with. What the third edition's parcels of 99 are was decided before the registry was lost: the
file that says so is followed, not the lineage. The fifth draws a 동 no record tells the origin of: the registry leaves the edition out,
the lot a record renumbers with it, and says so.

On the way the registry's run is killed once it wrote, and a reader finds nothing of it. The next one comes while the land
ledger has not reached the third edition: it writes the second alone, which the release then serves. What it wrote stands as
it was when the run after the ledger writes the rest.

A place keeps its id through a number an official record changes (its 동 or its 시도 renumbered, a 등록전환, a 지번변경, a
record of the provider's) and through an edition that lacks it. A lot split off another is a place of its own, and one
merged away or gone from the ledger ends. One number ends in the second edition and another is new there, with no record that
they are one lot; the record comes before the third, which gives the lot its first id back. The first three editions are the source contract's; the others were accepted since."""

import gzip
import hashlib
import json
import struct
import uuid

FIRST, SECOND, THIRD, LAST, LEFT_OUT = "202606", "202609", "202610", "202611", "202612"
AT = "2026-12-01T00:00:00Z"
STANDS = "9999920200"
# A 동 renumbered, and two 시도 made one: 98 and 97 are no 시도's codes, nor is 96.
RENUMBERED = {"9999920100": "9999930100", "9899920100": "9699920100", "9799920100": "9699920200"}
GROWN, UNTOLD = RENUMBERED["9899920100"], "9999940100"
PLACED, SHAPED, METHOD = "gold.place_number", "gold.parcel_boundary", "registration_conversion"


def lot(dong, main, sub=0, ledger=1):
    return f"{dong}{ledger}{main:04}{sub:04}"


def day(edition):
    return f"{edition[:4]}-{edition[4:]}-01"


def snapshot(edition):
    return f"vworldkr__parcel-{edition}"


def place(number, edition=FIRST):
    """The id of the place an edition drew first, under `number`."""
    return str(uuid.uuid5(uuid.NAMESPACE_URL, f"parcel:{number}:{day(edition)}"))


# What the first edition draws, and what each later one changes. More than one place in a hundred of 99 ends: no row was lost.
WOODLAND, MERGED_INTO, LACKED = lot(STANDS, 5, ledger=2), lot(STANDS, 1), lot(STANDS, 7)
DRAWN = [*(lot(dong, main) for dong in RENUMBERED for main in (1, 2, 3)), WOODLAND,
         *(lot(STANDS, main) for main in (1, 2, 3, 4, *range(6, 61)))]
KEPT = [*((SECOND, lot(old, main), lot(new, main), "code_change_official") for old, new in RENUMBERED.items() for main in (1, 2, 3)),
        (SECOND, lot(STANDS, 4), lot(STANDS, 104), "jibun_change"),
        (THIRD, WOODLAND, lot(STANDS, 5), METHOD),
        *((since, lot(STANDS, main), lot(STANDS, 100 + main), "parcel_number_change") for since, main in ((LAST, 6), (LEFT_OUT, 11)))]
# What is known only later: the edition it is told in, the one it is of, and the lot's two numbers.
TOLD_IN, TOLD_OF, LEFT, TAKEN = THIRD, SECOND, lot(STANDS, 12), lot(STANDS, 112)
NEW = [(TOLD_OF, TAKEN), (THIRD, lot(STANDS, 3, 1)), (THIRD, lot(GROWN, 4)), (LAST, lot(GROWN, 5)), *((LEFT_OUT, lot(UNTOLD, main)) for main in (1, 2, 3))]
ENDED = [(TOLD_OF, LEFT, None), (SECOND, lot(STANDS, 8), None), (LAST, lot(STANDS, 2), place(MERGED_INTO))]
# The one link of 99 in the third edition, as the file decided before has it: by another record than the lineage reads now.
DECIDED = {(THIRD, WOODLAND): "jibun_change"}
# A record of long before the first edition: the number no edition drew answers too.
FORMER = (lot(STANDS, 9, ledger=2), lot(STANDS, 9))


def numbers(edition):
    """{number: (its place, the number the place was drawn under first)} of an edition."""
    held = {number: (place(number), number) for number in DRAWN}
    for since, old, new, _ in KEPT:
        if since <= edition:
            held[new] = held.pop(old)
    for since, number in NEW:
        if since <= edition:
            held[number] = (place(number, since), number)
    for since, number, _ in ENDED:
        if since <= edition:
            del held[number]
    if edition >= TOLD_IN:
        held[TAKEN] = (place(LEFT), TAKEN)
    return {number: at for number, at in held.items() if (number, edition) != (LACKED, THIRD)}


def boundary(edition, number, first):
    """A square where the place was drawn first; the lot another went to is drawn over both."""
    left, low = 127.123 + 0.0001 * int(first[11:15]), 36.123 + 0.0001 * [*RENUMBERED, STANDS, GROWN, UNTOLD].index(first[:10])
    right, high = left + (0.0002 if (number, edition) == (MERGED_INTO, LAST) else 0.0001), low + 0.0001
    shape = struct.pack("<BIII10d", 1, 3, 1, 5, left, low, right, low, right, high, left, high, left, low)
    return {"boundary_id": f"{number}-{edition}", "pnu": number, "sido_code": number[:2], "sigungu_code": number[:5],
            "bjdong_code": number[:10], "geometry_wkb": "".join(f"\\x{byte:02X}" for byte in shape), "geometry_srid": 4326,
            "bbox_min_x": left, "bbox_min_y": low, "bbox_max_x": right, "bbox_max_y": high,
            "geometry_checksum_sha256": hashlib.sha256(shape).hexdigest(), "source_record_id": f"e2e-{edition}",
            "source_snapshot_id": snapshot(edition), "valid_from_utc": f"{day(edition)}T00:00:00Z", "ingested_at_utc": AT}


def boundaries(*editions):
    return {"silver.parcel_boundary": [boundary(edition, number, first) for edition in editions
                                       for number, (_, first) in numbers(edition).items()]}


def ledger(edition, on, before=()):
    """The land ledger as of a day in `edition`: its lots, and those of `before` that left it."""
    held = numbers(edition)
    return {"silver.land_forest_ledger": [{
        "pnu": number, "area_m2": 1.0, "data_reference_date": on, "row_state": None if number in held else "removed",
        "source_record_id": number, "source_snapshot_id": on, "ingested_at_utc": AT} for number in {**held, **dict(before)}]}


def moved(number, code, reason, on):
    return {"pnu": number, "transfer_history_seq": 1, "parcel_history_seq": "1", "reason_code": code, "reason": reason,
            "moved_at": on, "source_record_id": "e2e", "source_snapshot_id": "e2e", "ingested_at_utc": AT}


def renumbered(main, on):
    """The provider's record of a lot that became the one a hundred higher."""
    return {"silver.parcel_number_change_history": [{
        "old_pnu": lot(STANDS, main), "new_pnu": lot(STANDS, 100 + main), "is_dong_level": False, "changed_on": on,
        "source_line_number": 1, "duplicate_count": 1, "source_file_name": "e2e", "source_region_code": "99999",
        "source_record_id": "e2e", "source_snapshot_id": "e2e", "provider_updated_on": on, "ingested_at_utc": AT}]}


# The lineage of the first pair as other rules left it: derived again under the rules in force.
BEFORE = {"from_snapshot_id": snapshot(FIRST), "to_snapshot_id": snapshot(SECOND), "rules_version": "parcel-lineage.before",
          "derivation_run_id": "e2e-before", "derived_at_utc": "2026-12-02T00:00:00Z"}


def rows():
    shape = boundary(FIRST, lot(STANDS, 1), lot(STANDS, 1))
    pairs = [(old, new, "2026-07-01") for old, new in RENUMBERED.items()]
    return {
        **boundaries(FIRST),
        "silver.parcel_lineage": [{
            **BEFORE, "predecessor_pnu": FORMER[0], "successor_pnu": FORMER[1], "relation": METHOD, "cardinality": "1:1",
            "effective_date": "1995-05-05", "grade": "official", "evidence_kind": METHOD}],
        "silver.parcel_lineage_run": [{**BEFORE, "sido": sido, "row_count": count, "marker_id": f"e2e-before-{sido}"}
                                      for sido, count in (("99", 1), ("96", 0))],
        "silver.land_transfer_history": [
            moved(FORMER[0], "11", "9번으로 등록전환되어 말소", "1995-05-05"), moved(FORMER[1], "10", "산 9번에서 등록전환", "1995-05-05"),
            moved(lot(STANDS, 104), "43", "4에서 지번변경", "2026-08-03"),
            moved(WOODLAND, "11", "5번으로 등록전환되어 말소", "2026-09-10"), moved(lot(STANDS, 5), "10", "산 5번에서 등록전환", "2026-09-10"),
            moved(lot(STANDS, 3, 1), "21", "3번에서 분할", "2026-09-20"), moved(lot(STANDS, 2), "31", "1번과 합병되어 말소", "2026-10-15")],
        **renumbered(6, "2026-10-20"),
        "silver.legal_dong_code_change": [{
            "change_key": f"{old}-{new}", "kind": "pair", "old_code": old, "new_code": new, "level": "eupmyeondong",
            "effective_date": on, "source": "official:parcel-history", "derivation_run_id": "e2e", "recorded_at_utc": AT}
            for old, new, on in pairs],
        "silver.legal_dong_code_current": [
            *({"code": old, "level": "eupmyeondong", "current_code": new, "status": "current", "hops": 1,
               "last_hop_effective": on.replace("-", "")} for old, new, on in pairs),
            *({"code": new, "level": "eupmyeondong", "current_code": new, "status": "current", "hops": 0} for _, new, _ in pairs)],
        **ledger(SECOND, "2026-09-15"),
        "silver.administrative_boundary": [{
            "administrative_unit_id": UNIT, "scope_kind": "legal-dong", "canonical_code": STANDS, "display_name": "가상동",
            "parent_canonical_code": "9999900000", "parent_display_name": "가상도", "geometry_wkb": shape["geometry_wkb"],
            "geometry_srid": 4326, "geometry_checksum_sha256": shape["geometry_checksum_sha256"], "source_record_id": "e2e",
            "source_snapshot_id": "e2e", "ingested_at_utc": AT}],
    }


UNIT = str(uuid.uuid5(uuid.NAMESPACE_URL, f"legal-dong:{STANDS}"))
ENVIRONMENT = {}
# 96 holds no place until an edition draws a lot there first.
SIDOS = ("96", "97", "98", "99")


def accepted(edition):
    """The collector's record that it took an edition the source contract does not name."""
    month = day(edition)[:7]
    return {f"control/parcel-editions/accepted/{edition}/e2e.json": json.dumps({
        "schema_version": "foundation-platform.vworld_parcel_accepted_edition.v1", "edition": edition, "accepted_at_utc": AT, "entry": {
            "provider_base_month": month, "extracted_on": {"earliest": f"{month}-01", "latest": f"{month}-12"},
            "handoff_prefix": f"work/e2e/edition={edition}", "granularity_counts": {"sido": 0, "sigungu": 1},
            "objects": [{"object_key": f"bronze/source=vworldkr__parcel/e2e-{edition}.zip", "bytes": 1, "granularity": "sigungu",
                         "region_code": "99999", "dataset_name": f"LSMD_CONT_LDREG_99999_{edition}"}]}}).encode()}


def decided():
    """The file of the links 99 was registered over in the third edition."""
    links = [(old, new, since, DECIDED[since, old]) for since, old, new, _ in KEPT if (since, old) in DECIDED]
    lines = b"".join(json.dumps({"edition": day(THIRD), "from": old, "to": new, "of": day(since), "method": method}).encode()
                     + b"\n" for old, new, since, method in [*links, (LEFT, TAKEN, TOLD_OF, METHOD)])
    return {f"bronze/source=perfectory__parcel_link/{THIRD}-99--sha256-{hashlib.sha256(lines).hexdigest()}.gz": gzip.compress(lines)}


BRONZE = {**accepted(LAST), **decided()}


def said(columns, lines):
    """The rows a reader finds, in the order of their columns, nothing last."""
    return [dict(zip(columns, line, strict=True)) for line in sorted(lines, key=lambda line: [(cell is None, cell or "") for cell in line])]


def shaped(*places):
    """A run of the lane after the release, and the edition each place's shape is of."""
    return {"lane": "gold_parcel_boundary_served_versions_build",
            "rows": {SHAPED: said(("pnu", "place_id", "source_snapshot_id"), places)}}


# A lot of a renumbered 동 shows its new number before an edition draws it so.
SHOWN = [(RENUMBERED.get(number[:10], number[:10]) + number[10:], at) for number, (at, _) in numbers(FIRST).items()]
LINKS = [(FORMER[0], FORMER[1], METHOD, SECOND)] * 2 + [(old, new, method, since) for since, old, new, method in KEPT]
REGISTRY = {"lane": "parcel_registry"}


def linked(edition):
    """The lineage with every pair through the one that ends at `edition` in it."""
    return {"silver.parcel_lineage": said(("predecessor_pnu", "successor_pnu", "evidence_kind", "to_snapshot_id"), [
        (old, new, method, snapshot(since)) for old, new, method, since in LINKS if since <= edition])}


def registered(edition):
    """What the registry holds with every edition through `edition` in it."""
    lines = [*((number, at, "current", day(FIRST), None, None, snapshot(FIRST)) for number, (at, _) in numbers(FIRST).items()),
             *(line for since, old, new, method in KEPT for at in [numbers(since)[new][0]]
               for line in ((old, at, "historic", None, day(since), None, snapshot(since)),
                            (new, at, "current", day(since), None, DECIDED.get((since, old), method), snapshot(since)))),
             *((number, place(number, since), "current", day(since), None, None, snapshot(since)) for since, number in NEW),
             *((number, place(number), "historic", None, day(since), None, snapshot(since)) for since, number, _ in ENDED),
             (TAKEN, place(TAKEN, TOLD_OF), "redirected", day(TOLD_IN), None, None, snapshot(TOLD_IN)),
             (TAKEN, place(LEFT), "current", day(TOLD_IN), None, METHOD, snapshot(TOLD_IN))]
    return {"silver.parcel_registry": said(("pnu", "parcel_id", "status", "valid_from", "valid_to", "method", "to_snapshot_id"),
                                           [line for line in lines if line[-1] <= snapshot(edition)])}


def released(edition):
    """What a release that serves `edition` answers for each number, and what it says of each place."""
    here, told = numbers(edition), edition >= TOLD_IN
    return {
        PLACED: said(("pnu", "place_id"), [
            *([(LEFT, place(LEFT))] if told else []),
            *((number, at) for number, (at, _) in here.items()), (FORMER[0], place(FORMER[1])),
            *((old, here.get(new, numbers(since)[new])[0]) for since, old, new, _ in KEPT if since <= edition)]),
        "gold.place_id_registry": said(("place_id", "status", "current_code", "now_at"), [
            *((at, "current", number, None) for number, (at, _) in here.items()), (UNIT, "current", STANDS, None),
            *([(place(TAKEN, TOLD_OF), "redirected", None, None)] if told else []),
            *((place(number), "historic", None, now) for since, number, now in ENDED
              if since <= edition and not (told and number == LEFT))])}


RUNS = [
    {**REGISTRY, "rows": registered(FIRST)},
    {"code": "before", "summary": {"served_edition": snapshot(FIRST), "editions_waiting": 0},
     "rows": {PLACED: len(DRAWN) + 3 * len(RENUMBERED) + 1}},
    shaped(*((number, at, snapshot(FIRST)) for number, at in SHOWN)),
    {"lane": "lineage_derive", "arrived": boundaries(SECOND, THIRD, LAST),
     "summary": {"derive": {"derived": 6, "deferred": 0, "unpaired": 0, "waiting": []}, "folded": 0},
     "rows": linked(LAST)},
    {**REGISTRY, "dies_after": "parcel-registry-summary-json"},
    {**REGISTRY, "before": registered(FIRST), "unmet": ["ready"], "rows": registered(SECOND)},
    {"summary": {"served_edition": snapshot(SECOND), "editions_waiting": 2}, "unmet": ["newest_edition_served"],
     "rows": released(SECOND)},
    # The ledger after the last edition still holds the lot the third lacks.
    {**REGISTRY, "arrived": ledger(LAST, "2026-11-30", numbers(SECOND)), "rows": registered(LAST)},
    {**REGISTRY, "rows": registered(LAST)},
    {"summary": {"served_edition": snapshot(LAST), "editions_waiting": 0}, "rows": released(LAST)},
    # Written again only where the number or the shape is another.
    shaped(*((number, at, snapshot(FIRST if (number, at) in SHOWN and number != MERGED_INTO else LAST))
             for number, (at, _) in numbers(LAST).items())),
    # No link reaches the 동 only the next edition draws, and no record says its lots were made: the edition before stays.
    {"lane": "lineage_derive", "bronze": accepted(LEFT_OUT), "arrived": {**boundaries(LEFT_OUT), **renumbered(11, "2026-11-20")},
     "summary": {"derive": {"derived": 2, "deferred": 0, "unpaired": 0, "waiting": []}, "folded": 0}, "rows": linked(LEFT_OUT)},
    {**REGISTRY, "arrived": ledger(LEFT_OUT, "2026-12-31", numbers(LAST)), "unmet": ["parcel_edition_unknown_dong"],
     "rows": registered(LAST)},
]
