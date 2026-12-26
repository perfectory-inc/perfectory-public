"""Each complex's 용지별 면적 from its notices: newest first, stopping at the first proven table; and
the 유치업종 of the first of those documents that lists any.

    python -m document_text.area_run --plan plan.jsonl --out area.jsonl [--jobs N]

A plan line is one complex: its code, its official area and its attachments, newest notice first,
each with the address its bytes are fetched from. An output line is one complex: `read` with the
table and where it stands, `unread` with what its documents were, or `unreachable` when one of them
did not download, which says nothing of the complex. Its `industries` are read by industry_list.py
from its lines, before the table is searched, so neither takes the other with it; no
document is opened for them alone, and `older_unopened` says that one was left. A complex already in the
output is not read again, so a stopped run goes on where it was.

A notice that holds the complex's plan without giving it ends the search at that notice: its table
says the official area and does not add up, or a later one that does not add up contradicts it
(`newer_plan_unread`), or it adds up to another area (`newer_plan_other_area`, kept with its rows
and the 기정 합계 beside its own: the official area there says the notice changes the very plan the official register still holds). What an older
notice says is the plan it replaced.

A complex none of whose notices prints a 토지이용계획 of the whole may have the 용도별 구역 of its 관리기본계획:
the newest notice's that adds up to the official area is read then, by the same rules. `plan` says which of
the two a table is.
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

from . import industry_list
from .area_table import LAND_USE, ZONES, ZONES_TITLE, AreaTable, Grid, compact, page_grids, says_the_whole, standing_tables, upright, whole_complex
from .extract import convert_to_pdf, pdf_page_texts, pdf_page_words, visible_chars
from .facts import load_ksic

DOCUMENT_SECONDS = 240
# A page of a drawing holds tens of thousands of lines and no table worth their search.
DRAWING_OBJECTS = 20_000
# A plan of nearly the complex's area is its newer plan; one further off is a 단계's, or that of
# another code of the same complex (their notices are shared), and says nothing of this one.
NEARLY = 0.2
NEWER_PLAN = ("newer_plan_unread", "newer_plan_other_area")
# The pages each plan's table is searched on.
SPEAKS_OF = {LAND_USE: re.compile(r"토지이용"), ZONES: re.compile(r"(?:산업|지원|공공)(?:시설|용지|시설용지)?구역|관리할.{0,12}면적|용도별구[역획]")}
PLAN = {LAND_USE: "land_use_plan", ZONES: "management_plan"}
TITLE = re.compile(r"토지이용계획(?:및용도별구[역획])?|" + ZONES_TITLE.pattern)
# The pages whose lines are read for the 유치업종, each with the page after it.
INDUSTRIES = re.compile(r"업종|표준산업분류|제조업")
# A document that prints a list, read or not: an older one says what it replaced.
LISTS = ("read", "not_whole", "disagree", "range", "named_elsewhere", "without_codes")
KSIC = load_ksic()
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


def industry_texts(pdf: Path, words: list[str]) -> list[str]:
    """The pages with the lines of those that speak of industries; most of a notice is its drawings and lots."""
    speaks = [number for number, page in enumerate(words, start=1) if INDUSTRIES.search(re.sub(r"\s", "", page))]
    lines = pdf_page_texts(pdf, {page for number in speaks for page in (number, number + 1)}) if speaks else words
    return [line or page for line, page in zip(lines, words, strict=True)]


def read_industries(texts: list[str]) -> dict:
    """The 유치업종 one document lists, each with its page and words, or why none (`industry_list.py`; `scan`)."""
    try:
        outcome, listed = industry_list.industries(texts, KSIC)
    except TooSlow:
        raise
    except Exception as error:  # the table is still searched
        return {"outcome": "failed", "error": type(error).__name__}
    if outcome == "read":
        facts = []
        for each in listed:
            section, official = KSIC[each.division]
            value = {"ksic_division": each.division, "ksic_section": section, "name_as_written": each.name or official, "ksic_name": official}
            facts.append({"value": value, "page_number": each.page, "quote": each.quote, "check": "ksic_name"})
        return {"outcome": "read", "facts": facts}
    return {"outcome": "scan" if outcome == "not_stated" and mostly_pictures(texts) else outcome}


def mostly_pictures(texts: list[str]) -> bool:
    return sum(visible_chars(text) < 20 for text in texts) * 2 > len(texts)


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


def read_table(pdf: Path, texts: list[str], official: float, rows: re.Pattern[str] = LAND_USE) -> dict:
    """What one document's tables say of the complex: `read`, one of NEWER_PLAN, or why neither."""
    readings = page_tables(pdf, texts, rows)
    if rows is ZONES:
        readings = [[(page, list(map(upright, grids))) for page, grids in reading] for reading in readings]
    found, fallen = standing_tables(readings, rows)
    printed = any(says_the_whole(reading, official, rows) for reading in readings) or any(abs(table.total - official) <= 1.0 for table in fallen)
    found.sort(key=lambda entry: (not changes(entry[1], official), abs(entry[1].total - official)))
    nearest = found[0][1].total if found else 0.0
    for outcome, total in (("read", official), ("newer_plan_other_area", nearest)):
        whole = whole_complex(found, total)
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
    return {"outcome": "scan" if mostly_pictures(texts) else "no_table"}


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


def read_clocked(plan: dict) -> tuple[dict, Counter]:
    """A complex's line, and the seconds it took: `complex`, of which `download` waited for its attachments."""
    SECONDS.clear()
    with clocked("complex"):
        line = read_complex(plan)
    return line, Counter(SECONDS)


def read_complex(plan: dict) -> dict:
    line = {"official_complex_code": plan["official_complex_code"], "official_area_m2": plan["official_area_m2"], "outcome": "unread"}
    seen: list[dict] = []
    industries = {"outcome": "not_stated"}  # the first document's that lists any, else the first other reason

    def said(table: dict, opened: int) -> dict:
        unopened = industries["outcome"] not in LISTS and opened < len(plan["attachments"])
        return {**line, **table, "industries": {"outcome": "older_unopened"} if unopened else industries}

    signal.signal(signal.SIGALRM, _expired)
    replaced_by = None
    zones: dict | None = None  # what the newest notice to print its 용도별 구역 says
    for opened, attachment in enumerate(plan["attachments"]):
        if replaced_by not in (None, attachment["notice_sequence"]):
            return said({"before": seen}, opened)
        note = {key: attachment[key] for key in ("sha256", "media_format", "notice_sequence")}
        listed = None
        with tempfile.TemporaryDirectory(prefix="area-") as scratch:
            source = Path(scratch) / f"document.{attachment['media_format']}"
            try:
                with clocked("download"):
                    download(attachment["url"], source)
                signal.alarm(DOCUMENT_SECONDS)
                pdf = source if attachment["media_format"] == "pdf" else convert_to_pdf(source, Path(scratch), DOCUMENT_SECONDS // 2)
                texts = pdf_page_words(pdf)
                listed = {**note, **read_industries(industry_texts(pdf, texts))}
                found = read_table(pdf, texts, plan["official_area_m2"])
                if zones is None and found["outcome"] not in ("read", *NEWER_PLAN):
                    of_zones = read_table(pdf, texts, plan["official_area_m2"], ZONES)
                    if of_zones["outcome"] in ("read", *NEWER_PLAN):
                        zones = {**note, **of_zones}
            except TooSlow:
                found = {"outcome": "too_slow"}
            except Unreachable as error:
                return {**line, "outcome": "unreachable", "because": str(error), "before": seen}
            except Exception as error:  # one file's failure is that file's outcome
                found = {"outcome": "failed", "error": type(error).__name__}  # not its text: it may hold the address
            finally:
                signal.alarm(0)
        listed = listed or {"outcome": found["outcome"]}  # its text was not read
        if industries["outcome"] == "not_stated" or (listed["outcome"] in LISTS and industries["outcome"] not in LISTS):
            industries = listed
        if found["outcome"] == "read":
            return said({**note, **found, "before": seen}, opened + 1)
        seen.append({**note, **found})
        if found["outcome"] in NEWER_PLAN:
            replaced_by = attachment["notice_sequence"]
    if replaced_by is None and zones and zones["outcome"] == "read":
        return said({**zones, "before": seen}, len(plan["attachments"]))
    return said({"before": seen}, len(plan["attachments"]))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plan", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--jobs", type=int, default=8)
    args = parser.parse_args(argv)
    done = set()
    if args.out.exists():
        done = {json.loads(line)["official_complex_code"] for line in args.out.read_text(encoding="utf-8").splitlines()}
    plans = [json.loads(line) for line in args.plan.read_text(encoding="utf-8").splitlines()]
    plans = [plan for plan in plans if plan["official_complex_code"] not in done]
    plans.sort(key=lambda plan: -len(plan["attachments"]))  # one with many, begun last, keeps the other cores waiting
    counts: Counter = Counter()
    seconds: Counter = Counter()
    with ProcessPoolExecutor(args.jobs, max_tasks_per_child=20) as pool, args.out.open("a", encoding="utf-8") as out:
        for finished in as_completed([pool.submit(read_clocked, plan) for plan in plans]):
            line, took = finished.result()
            seconds += took
            out.write(json.dumps(line, ensure_ascii=False) + "\n")
            out.flush()
            counts[line["outcome"]] += 1
            counts[f"industries_{line.get('industries', line)['outcome']}"] += 1
    print(json.dumps({"complexes": len(plans), **counts, "seconds": {what: round(spent) for what, spent in seconds.items()}}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
