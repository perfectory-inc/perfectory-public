"""A case and a public sale somebody decided of before the closing table was lost: Bronze alone has that the case is closed,
and that the sale was and is open again. The first run is asked for nothing and closes the case, with the place of its lot.
In the next a person closes a second case, by its court's name and the number the court prints, and in the last opens the
first."""

import gzip
import hashlib
import json

TABLE = "silver.public_closing"
AT = "2026-12-01T00:00:00Z"
CASES = {f"2099000{number}": (f"2099타경{number}", f"99999000001000{number}0000", f"e2e-{number}") for number in (1, 2)}
FIRST, SECOND = CASES
SALE = "2099-e2e-1"


def decided(revision, state, **thing):
    """A decision's file, as a run that wrote it left it."""
    line = json.dumps({"revision": revision, "row_state": state, **thing}).encode() + b"\n"
    return {f"bronze/source=perfectory__public_closing/decision--sha256-{hashlib.sha256(line).hexdigest()}.gz": gzip.compress(line)}


def shut(before, newly, opened, *cases):
    """A run that finds the decisions of `before` things, and what it leaves closed: `cases`, each with its place."""
    subjects = [f"case/B999999/{case}" for case in cases] + \
        [f"document/B999999/{case}/parcel-court-auction/{CASES[case][2]}" for case in cases]
    return {"summary": {"decided_before": before, "file_written": True, "newly_closed": newly, "opened": opened,
                        "closed_now": {"case": len(cases), "document": len(cases)}},
            "rows": {TABLE: [{"subject": subject} for subject in subjects]}}


ENVIRONMENT = {}
# Lanes after it read the current tables of what it is given.
CURRENTS = True
BRONZE = {
    **decided(1, "closed", court_office_code="B999999", case_no=FIRST),
    **decided(2, "closed", cltr_mng_no=SALE),
    **decided(3, "removed", cltr_mng_no=SALE),
}
RUNS = [
    shut(2, 2, 0, FIRST),
    {"asked": {"close": {"court_office_code": "가상지방법원", "case_no": CASES[SECOND][0]}}, **shut(2, 2, 0, FIRST, SECOND)},
    {"asked": {"open": {"court_office_code": "B999999", "case_no": FIRST}}, **shut(3, 0, 2, SECOND)},
]


def rows():
    source = {"source_record_id": "e2e", "source_line_number": 1, "source_snapshot_id": "e2e", "ingested_at_utc": AT}
    return {
        "silver.court_auction_item": [{
            **source, "court_office_code": "B999999", "court_name": "가상지방법원", "case_no": case, "user_case_no": printed,
            "property_seq": 1, "item_seq": 1, "pnu": lot} for case, (printed, lot, _) in CASES.items()],
        "silver.onbid_real_estate_item": [{
            **source, "cltr_mng_no": SALE, "pbct_cdtn_no": 1, "prpt_div_cd": "0", "pvct_trgt_yn": "N",
            "pnu": "9999900000100030000"}],
        "gold.place_number": [{
            "pnu": lot, "place_id": place, "place_unit": "parcel", "release_id": "e2e", "published_at_utc": AT,
            "row_digest": "0" * 64, "version_seq": 1}
            for lot, place in [*((lot, place) for _, lot, place in CASES.values()), ("9999900000100030000", "e2e-3")]],
    }
