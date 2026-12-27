"""Whether each paper of a sale may be opened on a screen: every page read, a scan by Tesseract, and held to `person.py` and `household.py`.

    python -m document_text.paper_check --plan plan.jsonl --out checked.jsonl --cut folder [--jobs N]

A plan line is one file: its hash, its format, whether its sale calls it an appraisal and the address its bytes are fetched
from. An appraisal names its owner and is bound with the debtor's papers, so the pages of it that may be shown
(`appraisal.py`) are cut into `folder` as a file of their own. An output line says `shown` with the file that is, `withheld` (a page tells who a person is; the reading ends there), `unread` (a page could not be read, so nothing is
known of it) or `unreachable` (it did not download, which says nothing of the file).
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import subprocess
import tempfile
from collections import Counter
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor, as_completed
from pathlib import Path

from . import household, person
from .appraisal import FRONT, is_table, shown_pages
from .area_run import Unreachable, download
from .excerpt import cut_out
from .extract import pages_needing_ocr, pdf_page_words

IMAGES = ("jpg", "png", "gif")
# A page whose own text is a number or a stamp is a scan under it.
SCAN_CHARS = 30
DPI = 200
# The longest side a page is drawn at: a drawing of A0 is within it.
MOST_PIXELS = 10_000
PAGE_SECONDS = 120
# A certificate of the register prints the owner beside their birth date, which Tesseract misreads (its mask * as a digit):
# a scanned page with this many of its words is one.
REGISTER_WORDS = 4
REGISTER = [
    re.compile(word)
    for word in (
        r"순위\s?번호",
        r"등\s?기\s?목\s?적",
        r"접\s?수",
        r"등\s?기\s?원\s?인",
        r"권리자\s?및\s?기타",
        r"소유권\s?이전|소유권\s?보존|근저당권\s?설정",
        r"갑\s?구|을\s?구",
        r"고유\s?번호",
        r"등기명의인",
        r"최종\s?지분",
        r"열람\s?일시|발행번호|발급확인번호",
        r"표\s?제\s?부",
        r"거래가액|채권최고액",
        r"소유자|공유자|채무자",
    )
]

# A tax office's survey of what it sells (공매대상 재산 현황조사서) prints the debtor's name, birth date and home on one sheet.
SURVEY_WORDS = 2
SURVEY = [
    re.compile(word)
    for word in (
        r"현\s?황\s?조\s?사\s?서",
        r"공\s?매\s?대\s?상\s?재\s?산",
        r"압\s?류\s?일\s?자",
        r"처\s?분\s?청",
        r"점\s?유\s?관\s?계",
        r"[체제]\s?[납남]\s?자",
    )
]
# The words themselves, one letter misread: what stands beside them on a scan may be a birth date that was not read.
SPEAKS_OF_BIRTH = re.compile(r"생\s?년\s?\S\s?일|주\s?민\s?(?:\S\s?법\s?인\s?\S\s?)?등\s?\S\s?번\s?\S")


def named(text: str) -> bool:
    return person.named(text) or household.names_a_resident(text)


def scan_named(text: str) -> bool:
    return (
        named(text)
        or SPEAKS_OF_BIRTH.search(text) is not None
        or _holds(REGISTER, text) >= REGISTER_WORDS
        or _holds(SURVEY, text) >= SURVEY_WORDS
    )


def _holds(words: list[re.Pattern[str]], text: str) -> int:
    return sum(word.search(text) is not None for word in words)


def drawn(pdf: Path, pages: list[int], to: Path) -> Iterator[Path]:
    """Each of `pages` drawn into `to` by PDFium, which is what a browser shows of it."""
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

    with pypdfium2.PdfDocument(pdf) as document:
        for number in pages:
            with contextlib.closing(document[number - 1]) as page:
                scale = min(DPI / 72, MOST_PIXELS / max(page.get_size()))
                page.render(scale=scale, grayscale=True).to_pil().convert("L").save(to)
            yield to


def read_scan(image: Path) -> str:
    # One thread each: the files are what is read at once.
    done = subprocess.run(
        ["tesseract", str(image), "-", "-l", "kor+eng", "--psm", "6"],
        check=True,
        timeout=PAGE_SECONDS,
        capture_output=True,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return done.stdout.decode("utf-8", "replace")


def check(source: Path, media_format: str, appraisal: bool, cut: Path) -> dict:
    """The file's outcome, its pages and how many of them are scans; of an appraisal the file its shown pages are."""
    if media_format in IMAGES:
        withheld = appraisal or scan_named(read_scan(source))
        return {"outcome": "withheld" if withheld else "shown", "page_count": 1, "scan_count": 1}
    if media_format != "pdf":
        return {"outcome": "unread", "page_count": 0, "scan_count": 0}
    texts = pdf_page_words(source)
    scans = pages_needing_ocr(texts, SCAN_CHARS)
    counts = {"page_count": len(texts), "scan_count": len(scans)}
    if not texts:
        return {"outcome": "unread", **counts}
    if appraisal or any(map(is_table, texts[:FRONT])):
        pages = shown_pages(source)
        # A title in a font the file does not hold is lost with the page it heads, most often of photographs.
        digest = cut_out(source, pages, cut, some=True) if pages else None
        return {"outcome": "shown", **counts, **file_shown(cut / f"{digest}.pdf", digest)} if digest else {"outcome": "withheld", **counts}
    if any(map(named, texts)):
        return {"outcome": "withheld", **counts}
    if any(scan_named(read_scan(image)) for image in drawn(source, scans, source.with_suffix(".pgm"))):
        return {"outcome": "withheld", **counts}
    return {"outcome": "shown", **counts}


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
