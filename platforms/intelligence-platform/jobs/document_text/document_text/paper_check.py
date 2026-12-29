"""Whether each paper of a sale may be opened on a screen: every page held to `person.py` and `household.py`, and shown only where its letters are known.

    python -m document_text.paper_check --plan plan.jsonl --out checked.jsonl --cut folder [--jobs N]

A plan line is one file: its hash, its format, whether its sale calls it an appraisal and the address its bytes are fetched
from. A page that is a scan, handwriting or a photograph cannot be answered for, so the pages that may be shown
(`appraisal.py`) are cut into `folder` as a file of their own where they are not all of them. An appraisal is bound with the
debtor's papers and loses the pages that tell who a person is; any other paper with one is not shown. An output line says
`shown` with the file that is, `withheld`, `unread` (a page could not be read, so nothing is
known of it) or `unreachable` (it did not download, which says nothing of the file).
"""

from __future__ import annotations

import argparse
import json
import re
import tempfile
from collections import Counter
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

from . import household, person
from .appraisal import FRONT, MOBILE, is_table, shown_pages
from .area_run import Unreachable, download
from .excerpt import cut_out
from .extract import pages_needing_ocr, pdf_page_words

IMAGES = ("jpg", "png", "gif")
# A page whose own text is a number or a stamp is a scan under it.
SCAN_CHARS = 30


def named(text: str) -> bool:
    return person.named(text) or person.beside_a_name(text) or person.at_home(text) or household.names_a_resident(text) or _own_telephone(text)


def _own_telephone(text: str) -> bool:
    """A number that is a person's own. A form's blank and the tax office's code have zeros where its first figures stand."""
    return any(re.sub(r"\D", "", found.group())[3:6] != "000" for found in MOBILE.finditer(text))


def check(source: Path, media_format: str, appraisal: bool, cut: Path) -> dict:
    """The file's outcome, its pages and how many of them are scans; of a file shown in part the file its shown pages are."""
    if media_format in IMAGES:
        return {"outcome": "withheld", "page_count": 1, "scan_count": 1}
    if media_format != "pdf":
        return {"outcome": "unread", "page_count": 0, "scan_count": 0}
    texts = pdf_page_words(source)
    counts = {"page_count": len(texts), "scan_count": len(pages_needing_ocr(texts, SCAN_CHARS))}
    if not texts:
        return {"outcome": "unread", **counts}
    if appraisal or any(map(is_table, texts[:FRONT])):
        pages = shown_pages(source)
    elif any(map(named, texts)):
        return {"outcome": "withheld", **counts}
    else:
        pages = shown_pages(source, named)
        if len(pages) == len(texts):
            return {"outcome": "shown", **counts}
    # A title in a font the file does not hold is lost with the page it heads, most often of photographs.
    digest = cut_out(source, pages, cut, some=True) if pages else None
    return {"outcome": "shown", **counts, **file_shown(cut / f"{digest}.pdf", digest)} if digest else {"outcome": "withheld", **counts}


def file_shown(path: Path, sha256: str) -> dict:
    return {"shown_sha256": sha256, "shown_size_bytes": path.stat().st_size}


def check_file(plan: dict, cut: Path) -> dict:
    line = {"sha256": plan["sha256"], "media_format": plan["media_format"]}
    with tempfile.TemporaryDirectory(prefix="paper-") as scratch:
        source = Path(scratch) / f"paper.{plan['media_format']}"
        try:
            download(plan["url"], source)
            found = check(source, plan["media_format"], plan["appraisal"], cut)
            if found["outcome"] == "shown" and "shown_sha256" not in found:
                found |= file_shown(source, plan["sha256"])
            return {**line, **found}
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
