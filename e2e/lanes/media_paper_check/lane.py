"""Eight papers: an appraisal and, of notices, a text page, two scans, an HWP, one the front names already, one that shows a
resident number whole and one the front keeps shut, which no run reads. The first run puts up the named one and reads four,
the next one the other two, and the one after that none."""

import pathlib

MEDIA = pathlib.Path(__file__).parent / "objects" / "media"
AT = "2026-12-01T00:00:00Z"
# Made up for this. Every one is shown as it was received but the last two.
PAPERS = [next(MEDIA.glob(f"*/sha256/{digest}*")) for digest in ("83238634", "20ece011", "a7d595e2", "caa1cd01", "bdf7a6bd", "88888888", "1a7f8802", "99999999")]

ENVIRONMENT = {"MAX_PAPERS": "4"}
TABLE = "silver.media_paper_check"
RUNS = [
    {"summary": {"owed": 7, "read": 5, "outcomes": {"shown": 4, "shown_before": 1}, "pages": 7, "scans": 6, "unread": 0, "kept_shut": 1}, "rows": {TABLE: 5}},
    {"summary": {"owed": 2, "read": 2, "outcomes": {"shown": 1, "withheld": 1}, "kept_shut": 1}, "rows": {TABLE: 7}},
    {"summary": {"owed": 0, "read": 0, "kept_shut": 1}, "rows": {TABLE: 7}},
]


def rows():
    source = {"source_record_id": "e2e", "source_line_number": 1, "source_snapshot_id": "e2e", "ingested_at_utc": AT}
    # A round each, so that the soonest to end is read first.
    items = [{**source, "cltr_mng_no": f"e2e-{number}", "pbct_cdtn_no": number, "prpt_div_cd": "0", "pvct_trgt_yn": "N",
              "bid_ends_at": f"2099-01-0{number + 1}T08:00:00Z"} for number in range(len(PAPERS))]
    photos = [{**source, "cltr_mng_no": f"e2e-{number}", "pbct_cdtn_no": number, "media_kind": "announcement_attachment" if number else "appraisal",
               "sha256": paper.stem, "media_format": paper.suffix[1:],
               "size_bytes": paper.stat().st_size} for number, paper in enumerate(PAPERS)]
    return {"silver.onbid_real_estate_item": items, "silver.onbid_real_estate_item_photo": photos}
