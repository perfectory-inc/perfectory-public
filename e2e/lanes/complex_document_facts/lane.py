"""52 complexes, two of them with an older notice that prints their industries: a run reads 50 of them, in the lane's two batches, the next one the two left, and the
one after that none."""

import hashlib
import pathlib

NOTICES = pathlib.Path(__file__).parent / "objects" / "media" / "received" / "sha256"
AT = "2026-12-01T00:00:00Z"
# The land-use table and the page of the industries, the table alone, and neither, printed by LibreOffice from pages made up
# for this; and a page without a word.
AREA_AND_INDUSTRIES, AREA, NEITHER, WORDLESS = (
    next(NOTICES.glob(f"{digest}*.pdf")) for digest in ("2a3e3d43", "d7d455fb", "2233c692", "53f84e4d"))

ENVIRONMENT = {"MAX_COMPLEXES": "50"}
RUNS = [
    {"summary": {"owed": 52, "read": 50, "outcomes": {"no_table": 1, "read": 49}, "zones": 0, "industry_pages": 49, "newer_unread": {"industry_page": 1, "land_use_area": 1, "management_zone_area": 0}, "excerpts": 50},
     "rows": {"gold.industrial_complex_document_fact": 50}},
    {"summary": {"owed": 2, "read": 2, "outcomes": {"read": 2}, "zones": 0, "industry_pages": 2, "newer_unread": {"industry_page": 0, "land_use_area": 0, "management_zone_area": 0}, "excerpts": 2},
     "rows": {"gold.industrial_complex_document_fact": 52}},
    {"summary": {"owed": 0, "read": 0}, "rows": {"gold.industrial_complex_document_fact": 52}},
]


def rows():
    complexes, attachments, details = [], [], []
    for number in range(52):
        code = f"9999{number:02}"
        # Newest first. The table's notice prints no industries, or the newest one has no words.
        notices = {0: [AREA, AREA_AND_INDUSTRIES], 1: [NEITHER], 2: [WORDLESS, AREA_AND_INDUSTRIES]}.get(number, [AREA_AND_INDUSTRIES])
        source = {"source_record_id": code, "source_snapshot_id": "e2e"}
        complexes.append({
            "complex_id": f"e2e-{code}", "official_complex_code": code, "name": f"합성 {number}", "kind": "general",
            "status": "active", "official_area_sqm": "1000000.00", "parcel_count": 0, "source_snapshot_id": "e2e",
            "iceberg_snapshot_id": "1", "published_at_utc": AT, "row_digest": f"{number:064}", "version_seq": 1})
        for older, notice in enumerate(notices):
            sequence = 990000 + number - 1000 * older
            attachments.append({
                **source, "notice_sequence": sequence, "sha256": hashlib.sha256(notice.read_bytes()).hexdigest(), "file_sequence": 1,
                "official_complex_code": code, "source_url": "https://notices.example.test/1", "media_format": "pdf",
                "size_bytes": notice.stat().st_size, "fetched_at_utc": AT, "source_line_number": 1, "ingested_at_utc": AT})
            details.append({
                **source, "notice_sequence": sequence, "requested_at_utc": AT, "read_outcome": "read", "official_complex_code": code,
                "notice_title": "합성 고시", "notice_number": f"합성 제{sequence}호", "notice_date": f"2026-{11 - older}-01",
                "source_line_number": 1, "ingested_at_utc": AT})
    return {"gold.industrial_complex_profile": complexes, "silver.industrial_complex_notice_attachment": attachments,
            "silver.industrial_complex_notice_detail": details}
