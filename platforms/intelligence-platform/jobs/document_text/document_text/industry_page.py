"""The page of a notice that prints which industries the complex takes (유치업종, 입주대상업종), so that a reader opens it there.

It names no industry: a list read without one of them says that one may not come, and of 30 complexes the rules were
not made with, 3 lists were read wrong (2026-12-27). Of 40 pages it named, picked anew, all 40 printed the industries.
"""

from __future__ import annotations

import re

MARKS = r"(?:\d{1,2}(?:-\d)?[.)]|\(?[가나다라마바사아자차카타파하][.)]|\(\d{1,2}\)|[①-⒇]|[IVXⅠ-Ⅻ]+\.|[^가-힣\w\s(])*"
HEADING = re.compile(
    rf"^{MARKS}(?:별표\d*)?(?:산업(?:시설|단지)?(?:용지|구역)?의?)?(?:주요|공통)?"
    r"(?:(?P<list>(?:유치|입주)(?:대상|허용|가능)?업종)|(?:유치)?업종(?:의|별)?(?:공장)?(?:의)?배치계획)(?=$|[^가-힣\d]|및|또는|의?자격|계획)"
)
INDUSTRY = re.compile(r"제조업|(?<![A-Za-z0-9])C\d\d(?!\d)|업\([A-U]?\d\d\)")
# A heading is short, or goes on with what it lists; a longer line is a sentence that mentions it.
HEADING_CHARS = 60
# How many lines from a heading its industries are looked for.
LINES = 30


def industry_page(texts: list[str]) -> int | None:
    """The page (from 1) of the first industry under the heading that lists most: of the industries themselves,
    else of their 배치계획."""
    pages = [(number, re.sub(r"\s|\0", "", line)) for number, text in enumerate(texts, start=1) for line in text.split("\n")]
    lines = [(number, line) for number, line in pages if line]
    best, found = (False, 0), None
    for at, (_, line) in enumerate(lines):
        heading = HEADING.match(line) if len(line) <= HEADING_CHARS or ":" in line else None
        if heading is None:
            continue
        named = [number for number, below in lines[at : at + LINES] if INDUSTRY.search(below)]
        rank = (heading["list"] is not None, min(len(named), 3))
        if named and rank > best:
            best, found = rank, named[0]
    return found
