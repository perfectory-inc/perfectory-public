"""The page of a notice that prints which industries the complex takes (유치업종, 입주대상업종), so that a reader opens it there;
and whether a notice that prints none is silent of them.

It names no industry: a list read without one of them says that one may not come, and of 30 complexes the rules were
not made with, 3 lists were read wrong (2026-12-27).
"""

from __future__ import annotations

import re
from collections.abc import Iterator
from typing import NamedTuple

LETTER = "가나다라마바사아자차카타파하"
MARKS = rf"(?:\d{{1,2}}(?:-\d)?[.)]|\(?[{LETTER}][.)]|\(\d{{1,2}}\)|[①-⒇]|[IVXⅠ-Ⅻ]+\.|[^가-힣\w\s(])*"
# A letter may have lost its point, and 유치 its second syllable.
HEADING = re.compile(
    rf"^{MARKS}[{LETTER}]?(?:별표\d*)?(?:산업(?:시설|단지)?(?:용지|구역)?의?)?(?:주요|공통)?"
    r"(?:(?P<list>(?:유치|입주)(?:대상|허용|가능)?업종|(?<=주요)업종)|(?:유치?)?업종(?:의|별)?(?:공장)?(?:의)?배치계획|업종(?:유치|특화)계획)"
    r"(?=$|[^가-힣\d]|및|또는|의?자격|계획|변경[있없]음)(?!.*현행화)"
)
# The title a plan goes on with after its industries; a line of theirs may hold the same words.
NEXT = re.compile(
    rf"^(?:\d{{1,2}}[.)]|\(?[{LETTER}][.)]|\(\d{{1,2}}\)|[①-⒇]|[○◦❍□■●ㅇ])"
    r"(?:토지이용|토지|사업시행|개발기간|개발방법|주요기반시설|기반시설|공공시설|지원시설|재원조달|자금|수용|인구|도시[․·]?군?관리계획|지구단위|환경|교통|지형도|관리기관|보건|의료|관련도서|용도별|건축|그밖)"
    r"(?=$|[^가-힣]|계획|및|의(?!하)|자(?:의|$|\()|기간|방법|용지|구역|도면|처리|배치|설치|면적)"
)
INDUSTRY = re.compile(r"제조업|(?<![A-Za-z0-9])C\d\d(?!\d)|업\([A-U]?\d\d[),·~∼～]|제품(?![가-힣])")
# A section that says where its industries are printed instead.
ELSEWHERE = re.compile(r"별표.{0,12}같|^\d?과같음|참조")
NOT_HERE = re.compile(r"변경없음|생략|참조|붙임|별첨|별도|같")
# A heading is short, or goes on with what it lists; a longer line is a sentence that mentions it.
HEADING_CHARS = 60
# More industries than this do not make a section the likelier one.
ENOUGH = 3

# 업종, and not the end of 사업 or 공업 before 종류, 종료, 종합.
MENTION = re.compile(r"업종(?![료류합사점교전])")
UNCHANGED = re.compile(
    r"[가-힣]{0,6}업종[가-힣및·,․]{0,24}(?:\([가-힣\d]{1,8}\))?[\[(:【]*(?:계획)?[)\]]?[\[(:【]*(?:변경(?:사항)?없음|(?:게재|개제)?생략|해당(?:사항)?없음)"
)
# A sentence that only leans on the industries as they stand, and says no change of them close after; or that wishes them well.
LEANS = re.compile(
    r"(?:(?:정한|부합하는|해당|조업중인|동종|동일)[가-힣]{0,6}업종|업종(?:배치|유치)?(?:계획)?등?"
    r"(?:을|를|의|이(?!외)|은|는|으로|로|과|에|상|간|구조|집적|유치를|유치[,로]|건폐율|별(?:로|계열|특화구역|공장의)))"
    r"(?!.{0,30}(?:변경(?!없음)|추가|삭제|신설|제외|확대|→))"
    r"|업종의?(?:고도화|첨단화|고부가)|첨단업종유치"
)


class Section(NamedTuple):
    is_list: bool
    named: list[int]  # the pages of its lines that name an industry


def squeezed(text: str) -> str:
    return re.sub(r"\s|\0", "", text)


def sections(texts: list[str]) -> Iterator[Section]:
    """What stands under each heading of the industries, down to the next title."""
    section, itself, elsewhere = None, None, False
    for number, line in ((number, squeezed(line)) for number, text in enumerate(texts, start=1) for line in text.split("\n")):
        if not line:
            continue
        heading = HEADING.match(line) if len(line) <= HEADING_CHARS or ":" in line else None
        if heading or NEXT.match(line):
            if section:
                yield closed(section, itself, elsewhere)
            section = Section(heading["list"] is not None, []) if heading else None
            _, _, after = line.partition(":")
            itself, elsewhere = number if len(after) > 3 and not NOT_HERE.search(line) else None, False
        if section is None:
            continue
        elsewhere |= not section.named and ELSEWHERE.search(line) is not None
        if INDUSTRY.search(line):
            section.named.append(number)
    if section:
        yield closed(section, itself, elsewhere)


def closed(section: Section, itself: int | None, elsewhere: bool) -> Section:
    named = section.named or ([itself] if itself and section.is_list else [])
    return section._replace(named=named[:1] if elsewhere else named)


def industry_page(texts: list[str]) -> int | None:
    """The page (from 1) of the first industry under the heading that lists most: of the industries themselves,
    else of their 배치계획."""
    best, found = (False, 0), None
    for section in sections(texts):
        rank = (section.is_list, min(len(section.named), ENOUGH))
        if section.named and rank > best:
            best, found = rank, section.named[0]
    return found


def silent_of_industries(texts: list[str]) -> bool:
    """Whether the words say nothing of the industries, or that they stand as they were: what is not known to be so is not."""
    words = UNCHANGED.sub("#", squeezed("".join(texts)))
    return MENTION.search(LEANS.sub("#", words)) is None
