"""Whether each paper of a sale may be opened on a screen, and as which file.

    python -m document_text.paper_check --plan plan.jsonl --out checked.jsonl --cut folder [--jobs N]

A plan line is one file: its hash, its format and the address its bytes are fetched from. Whatever its sale calls it, it is
held to one rule: the pages known to be ones that may be shown (`appraisal.py`), and on which a second reader finds no
one's rent, home or family (`second_look.py`), are cut into `folder` as a file of their own. An output line says `shown` with that file,
`withheld`, `unread` (a page could not be read, so nothing is known of it) or `unreachable` (it did not download, which says
nothing of the file).
"""

from __future__ import annotations

import argparse
import json
import tempfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

from .appraisal import pages_of_doors, shown_pages
from .area_run import Unreachable, download
from .excerpt import cut_out
from .extract import pages_needing_ocr, pdf_page_words
from .page_kind import NOTICE, kinds
from .second_look import tells_of_a_life

IMAGES = ("jpg", "png", "gif")
# A page whose own text is a number or a stamp is a scan under it.
SCAN_CHARS = 30


def check(source: Path, media_format: str, cut: Path) -> dict:
    """The file's outcome, its pages and how many of them are scans, and the file its shown pages are."""
    if media_format in IMAGES:
        return {"outcome": "withheld", "page_count": 1, "scan_count": 1}
    if media_format != "pdf":
        return {"outcome": "unread", "page_count": 0, "scan_count": 0}
    texts = pdf_page_words(source)
    counts = {"page_count": len(texts), "scan_count": len(pages_needing_ocr(texts, SCAN_CHARS))}
    if not texts:
        return {"outcome": "unread", **counts}
    of = kinds(texts)
    pages = [page for page in shown_pages(source, texts) if not tells_of_a_life(texts[page - 1], of[page - 1] == NOTICE)]
    # A title in a font the file does not hold is lost with the page it heads, most often of photographs.
    digest = cut_out(source, pages, cut, some=True, coarse=pages_of_doors(texts)) if pages else None
    if digest is None:
        return {"outcome": "withheld", **counts}
    return {"outcome": "shown", **counts, "shown_sha256": digest, "shown_size_bytes": (cut / f"{digest}.pdf").stat().st_size}


def check_file(plan: dict, cut: Path) -> dict:
    line = {"sha256": plan["sha256"], "media_format": plan["media_format"]}
    with tempfile.TemporaryDirectory(prefix="paper-") as scratch:
        source = Path(scratch) / f"paper.{plan['media_format']}"
        try:
            download(plan["url"], source)
            return {**line, **check(source, plan["media_format"], cut)}
        except Unreachable as error:
            return {**line, "outcome": "unreachable", "because": str(error)}
        except Exception as error:  # one file's failure is that file's outcome; not its text: it may hold the address
            return {**line, "outcome": "unread", "page_count": 0, "scan_count": 0, "because": type(error).__name__}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--cut", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=8)
    args = parser.parse_args(argv)
    plans = [json.loads(line) for line in args.plan.read_text(encoding="utf-8").splitlines()]
    counts: Counter = Counter()
    with ProcessPoolExecutor(args.jobs, max_tasks_per_child=20) as pool, args.out.open("w", encoding="utf-8") as out:
        for finished in as_completed([pool.submit(check_file, plan, args.cut) for plan in plans]):
            line = finished.result()
            out.write(json.dumps(line, ensure_ascii=False) + "\n")
            counts[line["outcome"]] += 1
    print(json.dumps({"papers": len(plans), **counts}))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
