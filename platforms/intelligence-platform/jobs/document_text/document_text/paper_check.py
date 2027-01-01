"""Whether a paper an institution published shows a resident number whole. One that does is withheld, and every other is shown
as it was published.

    python -m document_text.paper_check --plan plan.jsonl --out checked.jsonl [--jobs N]

A plan line is one file: its hash, its format and the address its bytes are fetched from. An output line says `shown`,
`withheld` or `unreachable` (it did not download, which says nothing of the file), the file's pages, how many of them were
read as they are drawn and how many no one could read. What could not be read keeps no paper back: it is counted.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import tempfile
from collections import Counter
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

from .area_run import Unreachable, download
from .extract import convert_to_pdf, drawn, pages_needing_ocr, pdf_page_words, read_scan
from .person import whole

PICTURES = ("jpg", "png", "gif", "webp", "avif")
# A page whose own text is a number or a stamp is a scan under it.
SCAN_CHARS = 60
# A picture that covers more of a page than a seal or a mark does may hold words.
PICTURED = 0.15
CONVERT_SECONDS = 300


def pictured(pdf: Path) -> Iterator[int]:
    """The pages that pictures cover enough of to hold words."""
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here
    from pypdfium2.raw import FPDF_PAGEOBJ_IMAGE

    with pypdfium2.PdfDocument(pdf) as document:
        for number in range(len(document)):
            with contextlib.closing(document[number]) as page:
                width, height = page.get_size()
                covered = 0.0
                for picture in page.get_objects(filter=[FPDF_PAGEOBJ_IMAGE], max_depth=3):
                    left, bottom, right, top = picture.get_bounds()
                    covered += max(0, min(right, width) - max(left, 0)) * max(0, min(top, height) - max(bottom, 0))
            if covered > PICTURED * width * height:
                yield number + 1


def picture_drawn(picture: Path, to: Path) -> Path:
    from PIL import Image, ImageOps  # pdfplumber's own dependency; unit tests never reach here

    with Image.open(picture) as image:
        ImageOps.exif_transpose(image).convert("L").save(to)
    return to


def check(source: Path, media_format: str, scratch: Path) -> dict:
    """The file's outcome, its pages, how many were read as they are drawn and how many were not read."""
    to = scratch / "page.pgm"
    line = {"outcome": "withheld", "page_count": 1, "scan_count": 1, "unread_count": 0}
    if media_format in PICTURES:
        return line if whole(read_scan(picture_drawn(source, to)), seen=True) else {**line, "outcome": "shown"}
    pdf = source if media_format == "pdf" else convert_to_pdf(source, scratch, CONVERT_SECONDS)
    texts = pdf_page_words(pdf)
    line.update(page_count=len(texts), scan_count=0)
    if any(map(whole, texts)):
        return line
    for page in sorted({*pages_needing_ocr(texts, SCAN_CHARS), *pictured(pdf)}):
        line["scan_count"] += 1
        try:
            if any(whole(read_scan(image), seen=True) for image in drawn(pdf, [page], to)):
                return line
        except FileNotFoundError:  # a program the reader needs is not there: no page would be read
            raise
        except Exception:  # one page's failure is that page's
            line["unread_count"] += 1
    return {**line, "outcome": "shown"}


def check_file(plan: dict) -> dict:
    line = {"sha256": plan["sha256"], "media_format": plan["media_format"]}
    with tempfile.TemporaryDirectory(prefix="paper-") as scratch:
        source = Path(scratch) / f"paper.{plan['media_format']}"
        try:
            download(plan["url"], source)
            return {**line, **check(source, plan["media_format"], Path(scratch))}
        except Unreachable as error:
            return {**line, "outcome": "unreachable", "because": str(error)}
        except FileNotFoundError:
            raise
        except Exception as error:  # a file nothing opens; not its text: it may hold the address
            return {**line, "outcome": "shown", "page_count": 0, "scan_count": 0, "unread_count": 1, "because": type(error).__name__}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=8)
    args = parser.parse_args(argv)
    plans = [json.loads(line) for line in args.plan.read_text(encoding="utf-8").splitlines()]
    counts: Counter = Counter()
    with ProcessPoolExecutor(args.jobs, max_tasks_per_child=20) as pool, args.out.open("w", encoding="utf-8") as out:
        for finished in as_completed([pool.submit(check_file, plan) for plan in plans]):
            line = finished.result()
            out.write(json.dumps(line, ensure_ascii=False) + "\n")
            counts[line["outcome"]] += 1
    print(json.dumps({"papers": len(plans), **counts}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
