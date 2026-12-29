"""Each complex's 용지별 면적 from its notices: newest first, stopping at the first proven table; and the
pages of the newest notice that prints the 유치업종.

    python -m document_text.area_run --plan plan.jsonl --out area.jsonl --excerpts DIR [--jobs N]

A plan line is one complex: its code, its name, its official area and its attachments, newest notice first,
each with the address its bytes are fetched from and the `others` whose notices hold it too, by name and area
(`kin` when one is a part of the other). An output line is one complex: `read` with the
table and where it stands, `unread` with what its documents were, or `unreachable` when one of them
did not download, which says nothing of the complex. Its `industry_page` is found before the table is
searched, so neither takes the other with it; once the table is settled, older documents are opened until one
prints it: every page that lists the complex's own industries (`industry_page.py`). When none does, it is the newest that
speaks of them, or prints them where they are not known to be this complex's, with no page (`excerpt` null). Each of these
lists in `newer_unread` the notices numbered after its own that it may have changed in (whether one is dated later is for
who knows its date), and why it is not the one read: it gave no words, a picture, letters that come out as others or a file
that failed, or speaks of the industries where no page of them was found (`unread`), or its table is of another area
(`other_area`, of a table alone). The pages of each are cut out into DIR, a small PDF its `excerpt` names (`excerpt.py`). A complex already in the
output is not read again, so a stopped run goes on where it was.

A notice that holds the complex's plan without giving it ends the search at that notice: its table
says the official area and does not add up, or a later one that does not add up contradicts it
(`newer_plan_unread`), or it adds up to another area (`newer_plan_other_area`, kept with its rows
and the 기정 합계 beside its own: the official area there says the notice changes the very plan the official register still holds). What an older
notice says is the plan it replaced.

The 용도별 구역 of a 관리기본계획 count something else than the 용지 of a 토지이용계획, so they are a table of their own,
`zones`, with its own notice: the first that adds up to the official area, by the same rules, of the documents opened
before the 토지이용계획 was found. An older one's is not looked for. `plan` says which of the two a table is.
"""

from __future__ import annotations

import argparse
import json
import re
import signal
import tempfile
import time
import urllib.request
from collections import Counter
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor, as_completed
from contextlib import contextmanager
from dataclasses import asdict
from pathlib import Path

from .area_table import LAND_USE, ZONES, ZONES_TITLE, AreaTable, Grid, compact, page_grids, says_the_whole, standing_tables, upright, whole_complex
from .excerpt import excerpt, excerpt_of, of_table
from .extract import convert_to_pdf, pdf_page_texts, pdf_page_words, visible_chars
from .industry_page import NEARLY, industry_pages, own_pages, sections, silent_of_industries

DOCUMENT_SECONDS = 240
# A page of a drawing holds tens of thousands of lines and no table worth their search.
DRAWING_OBJECTS = 20_000
# A plan of nearly the complex's area is its newer plan; one further off is a 단계's, or that of
# another code of the same complex (their notices are shared), and says nothing of this one: `NEARLY`.
NEWER_PLAN = ("newer_plan_unread", "newer_plan_other_area")
# The pages each plan's table is searched on.
SPEAKS_OF = {LAND_USE: re.compile(r"토지이용"), ZONES: re.compile(r"(?:산업|지원|공공)(?:시설|용지|시설용지)?구역|관리할.{0,12}면적|용도별구[역획]")}
PLAN = {LAND_USE: "land_use_plan", ZONES: "management_plan"}
TITLE = re.compile(r"토지이용계획(?:및용도별구[역획])?|" + ZONES_TITLE.pattern)
# A page of a notice this long has one of these on it: of 2,610 notices 243 have them on none, whose letters come out as
# others, and 2,339 on every page or all but a few of lots or coordinates (2026-12-27).
FULL_PAGE = 100
NOTICE_WORDS = re.compile(r"고시|산업|단지|계획|면적|시설|구역|사업")
SECONDS: Counter = Counter()  # this process's, on the complex it is reading


class TooSlow(Exception):
    pass


class Unreachable(Exception):
    pass


def _expired(*_: object) -> None:
    raise TooSlow


def page_tables(pdf: Path, texts: list[str], rows: re.Pattern[str] = LAND_USE) -> list[list[tuple[int, list[Grid]]]]:
    """The grids of the pages that speak of the plan (and of the page after each), by each reading of
    the rules."""
    import pdfplumber  # the image's pinned dependency; unit tests never reach here

    speaks = [SPEAKS_OF[rows].search(text) is not None and sum(char.isdigit() for char in text) > 40 for text in (re.sub(r"\s", "", text) for text in texts)]
    read: list[tuple[int, tuple[list[Grid], ...]]] = []
    with pdfplumber.open(pdf) as document:
        for number, page in enumerate(document.pages, start=1):
            if not (speaks[number - 1] or (number > 1 and speaks[number - 2])):
                continue
            if len(page.objects.get("line", [])) + len(page.rects) + len(page.curves) <= DRAWING_OBJECTS:
                read.append((number, page_grids(page, rows)))
            page.flush_cache()
    return [[(number, grids[way]) for number, grids in read] for way in range(3)]


def changes(table: AreaTable, official: float) -> bool:
    """Whether the table is of a plan that changes the one of the official area."""
    return any(abs(total - official) <= 1.0 for total in table.replaced)


def anothers(table: AreaTable, official: float, others: list[dict]) -> bool:
    """Whether the table is of a complex whose notices hold this file too: its total is nearer that one's official area."""
    off = abs(table.total - official)
    return off > 1.0 and not changes(table, official) and any(abs(table.total - other["official_area_m2"]) < off for other in others)


def wordless(texts: list[str]) -> bool:
    """Whether most pages gave no words: they are pictures, or their letters come out as others."""

    def lost(text: str) -> bool:
        return visible_chars(text) < 20 or (visible_chars(text) >= FULL_PAGE and NOTICE_WORDS.search(compact(text)) is None)

    return sum(map(lost, texts)) * 2 > len(texts)


def plan_of(texts: list[str], table: AreaTable, rows: re.Pattern[str]) -> str:
    """Which plan the table on the last of these pages is of: its header says, or the last title printed over it."""
    if any("토지이용계획" in cell for cell in table.header):
        return PLAN[LAND_USE]  # with the 관리기본계획 beside it, whose total is less what it leaves out
    *before, page = map(compact, texts)
    figures = (f"{table.rows[-1].area_m2:,.{digits}f}" for digits in (4, 3, 2, 1, 0))
    at = next((at for figure in figures if (at := page.find(figure)) >= 0), len(page))
    titles = TITLE.findall("".join(before) + page[:at])
    heads = [title for cell in table.header for title in TITLE.findall(cell)]
    while titles and titles[-1] in heads:  # a column's name (용도별구역), not a title
        heads.remove(titles.pop())
    return PLAN[rows if not titles else LAND_USE if titles[-1].startswith("토지이용계획") else ZONES]


def read_table(pdf: Path, texts: list[str], official: float, others: list[dict], rows: re.Pattern[str] = LAND_USE) -> dict:
    """What one document's tables say of the complex: `read`, one of NEWER_PLAN, or why neither."""
    readings = page_tables(pdf, texts, rows)
    if rows is ZONES:
        readings = [[(page, list(map(upright, grids))) for page, grids in reading] for reading in readings]
    found, fallen = standing_tables(readings, rows)
    printed = any(says_the_whole(reading, official, rows) for reading in readings) or any(abs(table.total - official) <= 1.0 for table in fallen)
    own = [entry for entry in found if not anothers(entry[1], official, others)]
    own.sort(key=lambda entry: (not changes(entry[1], official), abs(entry[1].total - official)))
    nearest = own[0][1].total if own else 0.0
    for outcome, total in (("read", official), ("newer_plan_other_area", nearest)):
        whole = whole_complex(own, total)
        if whole and abs(total - official) <= official * NEARLY:
            page, table = whole
            listed = [asdict(row) for row in table.rows]
            # The titles in the order they stand over the table, which the file's own order is not. A bold one may be
            # printed twice over, each letter doubled in its line.
            titled = {number for number, text in enumerate(texts[:page], start=1) if TITLE.search(compact(text))}
            lined = zip(pdf_page_texts(pdf, titled | {page}), texts[:page], strict=False)
            lines = [line if TITLE.search(compact(line)) else text for line, text in lined]
            stands = {"plan": plan_of(lines, table, rows), "page_number": page, "total_m2": table.total, "replaced_m2": table.replaced}
            return {"outcome": outcome, **stands, "rows": listed}
    if printed:
        return {"outcome": "newer_plan_unread"}
    if found:
        return {"outcome": "other_area", "totals": sorted({table.total for _, table in found})}
    return {"outcome": "scan" if wordless(texts) else "no_table"}


def with_excerpt(found: dict, pdf: Path, texts: list[str], excerpts: Path) -> dict:
    if "rows" not in found:
        return found
    page = found["page_number"]
    return {**found, "excerpt": excerpt(pdf, texts, page, of_table(texts, page, found["rows"][-1]["area_m2"]), excerpts)}


def download(url: str, to: Path) -> None:
    for attempt in range(3):
        try:
            with urllib.request.urlopen(url, timeout=60) as reply:
                to.write_bytes(reply.read())
            return
        except OSError as error:
            # Its status or its name, not its text: that may hold the address.
            status = getattr(error, "code", None)
            refused = status is not None and 400 <= status < 500 and status not in (408, 429)
            if attempt == 2 or refused:
                inner = getattr(error, "reason", None)
                raise Unreachable(f"HTTP {status}" if status else type(inner if isinstance(inner, OSError) else error).__name__) from None
            time.sleep(2**attempt)


@contextmanager
def clocked(what: str) -> Iterator[None]:
    began = time.monotonic()
    try:
        yield
    finally:
        SECONDS[what] += time.monotonic() - began


def read_clocked(plan: dict, excerpts: Path) -> tuple[dict, Counter]:
    """A complex's line, and the seconds it took: `complex`, of which `download` waited for its attachments."""
    SECONDS.clear()
    with clocked("complex"):
        line = read_complex(plan, excerpts)
    return line, Counter(SECONDS)


def newer_unread(than: int, worded: dict[int, bool], seen: list[dict]) -> dict:
    """The notices numbered after `than` that may say otherwise, when there are any."""
    because = {notice: "unread" for notice, words in worded.items() if not words}
    because |= {document["notice_sequence"]: "other_area" for document in seen if document["outcome"] == "other_area"}
    newer = [{"notice_sequence": notice, "because": because[notice]} for notice in sorted(because) if notice > than]
    return {"newer_unread": newer} if newer else {}


def read_complex(plan: dict, excerpts: Path) -> dict:
    line = {"official_complex_code": plan["official_complex_code"], "official_area_m2": plan["official_area_m2"], "outcome": "unread"}
    seen: list[dict] = []
    industries: dict | None = None
    listed = False  # whether its pages were found, and not a word of them
    settled: dict | None = None  # what is said of the area; the documents after it are opened for the industries alone
    worded: dict[int, bool] = {}  # by notice, whether any of its documents gave its words
    speaking: set[int] = set()  # the notices whose words say something of the industries

    signal.signal(signal.SIGALRM, _expired)
    replaced_by = None
    zones: dict | None = None  # what the newest notice to print its 용도별 구역 says
    for attachment in plan["attachments"]:
        if settled is None and replaced_by not in (None, attachment["notice_sequence"]):
            settled = {**line, "before": seen}
        if settled is not None and listed:
            break
        note = {key: attachment[key] for key in ("sha256", "media_format", "notice_sequence")}
        found: dict = {}
        worded.setdefault(note["notice_sequence"], False)
        with tempfile.TemporaryDirectory(prefix="area-") as scratch:
            source = Path(scratch) / f"document.{attachment['media_format']}"
            try:
                with clocked("download"):
                    download(attachment["url"], source)
                signal.alarm(DOCUMENT_SECONDS)
                pdf = source if attachment["media_format"] == "pdf" else convert_to_pdf(source, Path(scratch), DOCUMENT_SECONDS // 2)
                texts = pdf_page_words(pdf)
                if not wordless(texts):
                    worded[note["notice_sequence"]] = True
                    if not silent_of_industries(texts):
                        speaking.add(note["notice_sequence"])
                if not listed and (found_in := sections(texts)):
                    speaking.add(note["notice_sequence"])
                    pages = industry_pages(texts, found_in, own_pages(texts, plan, attachment["others"]))
                    if pages or industries is None:
                        listed = bool(pages)
                        industries = {**note, "excerpt": excerpt_of(pdf, texts, pages, excerpts)}
                if settled is None:
                    found = read_table(pdf, texts, plan["official_area_m2"], attachment["others"])
                    of_zones = {"outcome": "no_table"}
                    if found.get("plan") == PLAN[ZONES] and found["outcome"] == "read":  # its 구역 are named as 용지
                        found, of_zones = of_zones, found
                    elif zones is None and found["outcome"] not in ("read", *NEWER_PLAN):
                        of_zones = read_table(pdf, texts, plan["official_area_m2"], attachment["others"], ZONES)
                    if zones is None and of_zones["outcome"] in ("read", *NEWER_PLAN):
                        zones = {**note, **with_excerpt(of_zones, pdf, texts, excerpts)}
                    found = with_excerpt(found, pdf, texts, excerpts)
            except TooSlow:
                found = {"outcome": "too_slow"}
            except Unreachable as error:
                return {**line, "outcome": "unreachable", "because": str(error), "before": seen}
            except Exception as error:  # one file's failure is that file's outcome
                found = {"outcome": "failed", "error": type(error).__name__}  # not its text: it may hold the address
            finally:
                signal.alarm(0)
        if settled is not None:
            continue
        if found["outcome"] == "read":
            settled = {**line, **note, **found, "before": seen}
            continue
        seen.append({**note, **found})
        if found["outcome"] in NEWER_PLAN:
            replaced_by = attachment["notice_sequence"]
    if settled is None:
        settled = {**line, "before": seen}
    if industries:
        told = {notice: words and notice not in speaking for notice, words in worded.items()}
        industries |= newer_unread(industries["notice_sequence"], told, [])
    if zones and zones.pop("outcome") == "read":
        settled["zones"] = zones | newer_unread(zones["notice_sequence"], worded, seen)
    if (told := settled.get("notice_sequence", replaced_by)) is not None:
        settled |= newer_unread(told, worded, seen)
    return {**settled, "industry_page": industries}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--excerpts", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=8)
    args = parser.parse_args(argv)
    args.excerpts.mkdir(parents=True, exist_ok=True)
    done = set()
    if args.out.exists():
        done = {json.loads(line)["official_complex_code"] for line in args.out.read_text(encoding="utf-8").splitlines()}
    plans = [json.loads(line) for line in args.plan.read_text(encoding="utf-8").splitlines()]
    plans = [plan for plan in plans if plan["official_complex_code"] not in done]
    plans.sort(key=lambda plan: -len(plan["attachments"]))  # one with many, begun last, keeps the other cores waiting
    counts: Counter = Counter()
    seconds: Counter = Counter()
    with ProcessPoolExecutor(args.jobs, max_tasks_per_child=20) as pool, args.out.open("a", encoding="utf-8") as out:
        for finished in as_completed([pool.submit(read_clocked, plan, args.excerpts) for plan in plans]):
            line, took = finished.result()
            seconds += took
            out.write(json.dumps(line, ensure_ascii=False) + "\n")
            out.flush()
            counts[line["outcome"]] += 1
            counts["industry_pages"] += line.get("industry_page") is not None
    print(json.dumps({"complexes": len(plans), **counts, "seconds": {what: round(spent) for what, spent in seconds.items()}}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
