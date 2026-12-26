"""Each complex's 용지별 면적 from its notices: newest first, stopping at the first proven table; and
the 유치업종 of the first of those documents that lists any.

    python -m document_text.area_run --plan plan.jsonl --out area.jsonl [--jobs N]

A plan line is one complex: its code, its official area and its attachments, newest notice first,
each with the address its bytes are fetched from. An output line is one complex: `read` with the
table and where it stands, `unread` with what its documents were, or `unreachable` when one of them
did not download, which says nothing of the complex. Its `industries` are read by the rule of facts.py
from the text the table is searched in, before the search, so neither takes the other with it; no
document is opened for them alone, and `older_unopened` says that one was left. A complex already in the
output is not read again, so a stopped run goes on where it was.

A notice that holds the complex's plan without giving it ends the search at that notice: its table
says the official area and does not add up, or a later one that does not add up contradicts it
(`newer_plan_unread`), or it adds up to another area (`newer_plan_other_area`, kept with its rows
and the 기정 합계 beside its own: the official area there says the notice changes the very plan the official register still holds). What an older
notice says is the plan it replaced.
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
from concurrent.futures import ProcessPoolExecutor, as_completed
from dataclasses import asdict
from pathlib import Path

from .area_table import AreaTable, Grid, page_grids, says_the_whole, standing_tables, whole_complex
from .extract import convert_to_pdf, pdf_page_texts, visible_chars
from .facts import invited_industry_facts, load_ksic
from .pages import assemble

DOCUMENT_SECONDS = 240
# A page of a drawing holds tens of thousands of lines and no table worth their search.
DRAWING_OBJECTS = 20_000
# A plan of nearly the complex's area is its newer plan; one further off is a 단계's, or that of
# another code of the same complex (their notices are shared), and says nothing of this one.
NEARLY = 0.2
NEWER_PLAN = ("newer_plan_unread", "newer_plan_other_area")
KSIC = load_ksic()


class TooSlow(Exception):
    pass


class Unreachable(Exception):
    pass


def _expired(*_: object) -> None:
    raise TooSlow


def page_tables(pdf: Path, texts: list[str]) -> list[list[tuple[int, list[Grid]]]]:
    """The grids of the pages that speak of 토지이용 (and of the page after each), by each reading of
    the rules."""
    import pdfplumber  # the image's pinned dependency; unit tests never reach here

    speaks = ["토지이용" in text and sum(char.isdigit() for char in text) > 40 for text in (re.sub(r"\s", "", text) for text in texts)]
    read: list[tuple[int, tuple[list[Grid], ...]]] = []
    with pdfplumber.open(pdf) as document:
        for number, page in enumerate(document.pages, start=1):
            if not (speaks[number - 1] or (number > 1 and speaks[number - 2])):
                continue
            if len(page.objects.get("line", [])) + len(page.rects) + len(page.curves) <= DRAWING_OBJECTS:
                read.append((number, page_grids(page)))
            page.flush_cache()
    return [[(number, grids[way]) for number, grids in read] for way in range(3)]


def changes(table: AreaTable, official: float) -> bool:
    """Whether the table is of a plan that changes the one of the official area."""
    return any(abs(total - official) <= 1.0 for total in table.replaced)


def read_industries(texts: list[str]) -> dict:
    """The 유치업종 one document lists, each with its page and words; `scan` or `not_stated` for none."""
    try:
        seen: set[str] = set()
        facts = [fact for page in assemble([("text_layer", text) for text in texts]) for fact in invited_industry_facts(page, KSIC, seen)]
    except TooSlow:
        raise
    except Exception as error:  # the table is still searched
        return {"outcome": "failed", "error": type(error).__name__}
    if facts:
        return {"outcome": "read", "facts": [{"value": fact.value, "page_number": fact.page_number, "quote": fact.quote, "check": fact.check} for fact in facts]}
    return {"outcome": "scan" if mostly_pictures(texts) else "not_stated"}


def mostly_pictures(texts: list[str]) -> bool:
    return sum(visible_chars(text) < 20 for text in texts) * 2 > len(texts)


def read_table(pdf: Path, texts: list[str], official: float) -> dict:
    """What one document's tables say of the complex: `read`, one of NEWER_PLAN, or why neither."""
    readings = page_tables(pdf, texts)
    found, fallen = standing_tables(readings)
    printed = any(says_the_whole(reading, official) for reading in readings) or any(abs(table.total - official) <= 1.0 for table in fallen)
    found.sort(key=lambda entry: (not changes(entry[1], official), abs(entry[1].total - official)))
    nearest = found[0][1].total if found else 0.0
    for outcome, total in (("read", official), ("newer_plan_other_area", nearest)):
        whole = whole_complex(found, total)
        if whole and abs(total - official) <= official * NEARLY:
            page, table = whole
            rows = [asdict(row) for row in table.rows]
            return {"outcome": outcome, "page_number": page, "total_m2": table.total, "replaced_m2": table.replaced, "rows": rows}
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


def read_complex(plan: dict) -> dict:
    line = {"official_complex_code": plan["official_complex_code"], "official_area_m2": plan["official_area_m2"], "outcome": "unread"}
    seen: list[dict] = []
    industries = {"outcome": "not_stated"}  # the first document's that lists any, else the first other reason

    def said(table: dict, opened: int) -> dict:
        unopened = industries["outcome"] != "read" and opened < len(plan["attachments"])
        return {**line, **table, "industries": {"outcome": "older_unopened"} if unopened else industries}

    signal.signal(signal.SIGALRM, _expired)
    replaced_by = None
    for opened, attachment in enumerate(plan["attachments"]):
        if replaced_by not in (None, attachment["notice_sequence"]):
            return said({"before": seen}, opened)
        note = {key: attachment[key] for key in ("sha256", "media_format", "notice_sequence")}
        listed = None
        with tempfile.TemporaryDirectory(prefix="area-") as scratch:
            source = Path(scratch) / f"document.{attachment['media_format']}"
            try:
                download(attachment["url"], source)
                signal.alarm(DOCUMENT_SECONDS)
                pdf = source if attachment["media_format"] == "pdf" else convert_to_pdf(source, Path(scratch), DOCUMENT_SECONDS // 2)
                texts = pdf_page_texts(pdf)
                listed = {**note, **read_industries(texts)}
                found = read_table(pdf, texts, plan["official_area_m2"])
            except TooSlow:
                found = {"outcome": "too_slow"}
            except Unreachable as error:
                return {**line, "outcome": "unreachable", "because": str(error), "before": seen}
            except Exception as error:  # one file's failure is that file's outcome
                found = {"outcome": "failed", "error": type(error).__name__}  # not its text: it may hold the address
            finally:
                signal.alarm(0)
        listed = listed or {"outcome": found["outcome"]}  # its text was not read
        if industries["outcome"] == "not_stated" or (listed["outcome"] == "read" and industries["outcome"] != "read"):
            industries = listed
        if found["outcome"] == "read":
            return said({**note, **found, "before": seen}, opened + 1)
        seen.append({**note, **found})
        if found["outcome"] in NEWER_PLAN:
            replaced_by = attachment["notice_sequence"]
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
    counts: Counter = Counter()
    with ProcessPoolExecutor(args.jobs, max_tasks_per_child=20) as pool, args.out.open("a", encoding="utf-8") as out:
        for finished in as_completed([pool.submit(read_complex, plan) for plan in plans]):
            line = finished.result()
            out.write(json.dumps(line, ensure_ascii=False) + "\n")
            out.flush()
            counts[line["outcome"]] += 1
            counts[f"industries_{line.get('industries', line)['outcome']}"] += 1
    print(json.dumps({"complexes": len(plans), **counts}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
