"""Five papers of open rounds: an appraisal and, of notices, a text page, two scans and an HWP. The first run reads four, the
next one the last, and the one after that none; the paper of a closed round is never read."""

import hashlib
import pathlib

MEDIA = pathlib.Path(__file__).parent / "objects" / "media"
AT = "2026-12-01T00:00:00Z"
# Made up for this. The text page stands where the edge serves from already; the plain scan is put there by its check;
# the scan with the words of a register and the HWP stay where they were received. Of the appraisal two of its four
# pages are cut out: the cover and the table that names the owner are not.
PAPERS = [next(MEDIA.glob(f"*/sha256/{digest}*")) for digest in ("83238634", "20ece011", "a7d595e2", "caa1cd01", "bdf7a6bd")]

ENVIRONMENT = {"MAX_PAPERS": "4"}
TABLE = "silver.media_paper_check"
RUNS = [
    {"summary": {"owed": 5, "read": 4, "outcomes": {"shown": 3, "withheld": 1}, "pages": 7, "scans": 4}, "rows": {TABLE: 4}},
    {"summary": {"owed": 1, "read": 1, "outcomes": {"unread": 1}, "pages": 0, "scans": 0}, "rows": {TABLE: 5}},
    {"summary": {"owed": 0, "read": 0}, "rows": {TABLE: 5}},
]


def rows():
    source = {"source_record_id": "e2e", "source_line_number": 1, "source_snapshot_id": "e2e", "ingested_at_utc": AT}
    # A round each, so that the soonest to end is read first.
    ends = [f"2099-01-0{number}T08:00:00Z" for number in range(1, 6)] + ["2026-12-01T08:00:00Z"]
    items = [{**source, "cltr_mng_no": f"e2e-{number}", "pbct_cdtn_no": number, "prpt_div_cd": "0", "pvct_trgt_yn": "N",
              "bid_ends_at": end} for number, end in enumerate(ends)]
    photos = [{**source, "cltr_mng_no": f"e2e-{number}", "pbct_cdtn_no": number, "media_kind": "announcement_attachment" if number else "appraisal",
               "sha256": hashlib.sha256(paper.read_bytes()).hexdigest(), "media_format": paper.suffix[1:],
               "size_bytes": paper.stat().st_size} for number, paper in enumerate(PAPERS)]
    photos.append({**photos[0], "cltr_mng_no": "e2e-5", "pbct_cdtn_no": 5, "sha256": "0" * 64})
    return {"silver.onbid_real_estate_item": items, "silver.onbid_real_estate_item_photo": photos}
