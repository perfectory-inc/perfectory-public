"""The pages of a notice that print which industries the complex takes (유치업종, 입주대상업종), every section of them from its
title to the next one, every other page with a list of them, and the sections titled with what may not come in (입주제한); which part of a file is the complex's own when others hold it too; and whether a notice that prints
none is silent of them.

It names no industry: a list read without one of them says that one may not come, and of 30 complexes the rules were
not made with, 3 lists were read wrong (2026-12-27).
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field

LETTER = "가나다라마바사아자차카타파하"
MARKS = rf"(?:\d{{1,2}}(?:-\d)?[.)]|\(?[{LETTER}][.)]|\(\d{{1,2}}\)|[①-⒇]|[IVXⅠ-Ⅻ]+\.|[^가-힣\w\s(])*"
# A letter may have lost its point, and 유치 its second syllable.
HEADING = re.compile(
    rf"^{MARKS}[{LETTER}]?(?:(?:별표|별첨|별지|붙임|첨부)(?:제?\d+(?:호|-\d+)?)?[^가-힣\w]*)?(?:산업(?:시설|단지)?(?:용지|구역)?의?)?(?:주요|공통)?"
    r"(?:(?P<list>(?:유치|입주)(?:대상|허용|가능)?(?:세부|주요)?업종|(?<=주요)업종)|(?:유치?)?업종(?:의|별)?(?:공장)?(?:의)?배치계획|업종(?:유치|특화)계획)"
    r"(?=$|[^가-힣\d]|및|또는|의?자격|계획|변경[있없]음)(?!.*현행화)"
)
# The title a plan goes on with after its industries; a line of theirs may hold the same words.
NEXT = re.compile(
    rf"^(?:\d{{1,2}}[.)]|\(?[{LETTER}][.)]|\(\d{{1,2}}\)|[①-⒇]|[○◦❍□■●ㅇ])"
    r"(?:토지이용|토지|사업시행|개발기간|개발방법|주요기반시설|기반시설|공공시설|지원시설|재원조달|자금|수용|인구|도시[․·]?군?관리계획|지구단위|환경|교통|지형도|관리기관|보건|의료(?!.?정밀)|관련도서|용도별(?!배치)|건축|그밖)"
    r"(?=$|[^가-힣]|계획|및|의(?!하)|자(?:의|$|\()|기간|방법|용지|구역|도면|처리|배치|설치|면적)"
)
# What may not come in, under a numbered title of its own.
LIMITS = re.compile(rf"^{MARKS}입주제한(?:대상)?(?:업종|업체|시설|기준|사항)?(?=$|[^가-힣]|및|에관한|계획|변경)")
# A section of limits this many pages long has run past its end.
LIMITS_PAGES = 3
INDUSTRY = re.compile(
    r"제조업|서비스업|(?<![A-Za-z0-9])C\d\d(?!\d)|업[(\[][A-U]?\d\d[)\],·~∼～]|제품(?![가-힣])"
    r"|(?<![\d.,])\d{2,3}[.)]?(?![조년월일호개항])[가-힣][가-힣,·ㆍ․]*(?<![사산공])업(?![가-힣])"
)
# A section that says where its industries are printed instead.
ELSEWHERE = re.compile(r"별표.{0,12}같|^\d?과같|참조")
NOT_HERE = re.compile(r"변경없음|생략|참조|붙임|별첨|별도|같")
# A title's number, by which the one after it is known: 2) after 1), 나. after 가.
NUMBER = re.compile(rf"^(\(?)(?:(\d{{1,2}})|([{LETTER}])|([①-⒇]))([.)]?)")
# The list as it was and as it becomes are parts of one section, numbered or not.
TURN = re.compile(rf"^[^가-힣]*[{LETTER}]?[.)]?[^가-힣]*(?:변경|기정|당초)")
# What stands beside another subject's table speaks of a part of the complex.
NOTE = ("※", "*")
# A heading is short, or goes on with what it lists; a longer line is a sentence that mentions it.
HEADING_CHARS = 60
# So many lines with an industry are a list of them.
ENOUGH = 3
# What a page that lists them calls them somewhere, whatever its title is and wherever its words come out.
CALLED = re.compile(r"업종|산업분류")
# A page prints this many lines of its own over every text: the gazette's name, its date, its number.
RUNNING_HEAD = 3
# An area this near the complex's may be its own, before or after a change.
NEARLY = 0.2
KIND = re.compile(r"(?:일반|국가|지방|농공|도시첨단|첨단|산업|공업|전문|특화|특별|단지|지구|지역|복합|테크노빌|테크노밸리)+$")
ORDINAL = re.compile(r"제?\d+(?:차|단계|공구|블록|단지)?$")
# Of a name in brackets, what says which part or why, and names no place.
PART = re.compile(r"구역$|외국인$|^재생사업|제외|편입")
# A notice of one part of a complex names it in its own title, whose number may be lost.
TITLED_PART = re.compile(r"단지[(\[〔]?(?:제?(\d+(?:-\d+)?(?:공구|단계|구역|블록))|제(?:공구|단계))")
AREA = re.compile(r"\d{1,3}(?:,\d{3})+(?:\.\d+)?|\d{5,}(?:\.\d+)?")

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


@dataclass
class Section:
    title: str
    first: int  # the page of its title
    named: set[str] = field(default_factory=set)  # its lines that name an industry, without their figures
    named_on: int = 0  # the last page of one
    lines: dict[int, int] = field(default_factory=dict)  # by page
    elsewhere: bool = False  # it says where its industries are printed instead
    unchanged: bool = False  # its title says there is nothing to print
    ended: bool = False  # by a title that is not of the industries, or with the notice's words

    @property
    def last(self) -> int:
        printed = [page for page, lines in self.lines.items() if lines > RUNNING_HEAD]
        return max([self.named_on or self.first, *(printed if self.ended else [])])

    @property
    def stands(self) -> bool:
        """Whether it is the list itself, and not a word of it beside something else."""
        return not self.elsewhere and not self.title.startswith(NOTE)


def squeezed(text: str) -> str:
    return re.sub(r"\s|\0", "", text)


def industries_on(text: str) -> int:
    """How many of its lines name an industry."""
    return sum(INDUSTRY.search(squeezed(line)) is not None for line in text.split("\n"))


def numbered(line: str) -> tuple[str, int] | None:
    """How a title is numbered, and with what."""
    found = NUMBER.match(line)
    if not found or not (found[4] or found[5]):
        return None
    how = "1" if found[2] else "가" if found[3] else "①"
    return found[1] + how + found[5], int(found[2]) if found[2] else LETTER.index(found[3]) + 1 if found[3] else ord(found[4]) - ord("①") + 1


def sections(texts: list[str]) -> list[Section]:
    """Every section that names industries under titles of them, down to the first title that is not: one it is known by
    (`NEXT`), or the one numbered after its own."""
    found: list[Section] = []
    strays: list[tuple[int, str]] = []  # the lines of industries under no such title
    section: Section | None = None
    own = last = None  # the number of its title, and the last one like it since
    for page, line in ((page, squeezed(line)) for page, text in enumerate(texts, start=1) for line in text.split("\n")):
        if not line:
            continue
        industry = INDUSTRY.search(line) is not None
        heading = HEADING.match(line) if len(line) <= HEADING_CHARS or ":" in line else None
        number = numbered(line)
        if heading:
            if section is None:
                section = Section(line, page)
                found.append(section)
            not_here = NOT_HERE.search(line, heading.end()) is not None
            section.unchanged |= not_here
            own, last = number, None
            if heading["list"] and len(line.partition(":")[2]) > 3 and not not_here:
                section.named_on = page
        elif section:
            after = False
            if own and number and number[0] == own[0]:
                # A list numbered like its title may itself reach the next number.
                after = number[1] == own[1] + 1 and last != own[1] and not industry and not TURN.match(line)
                last = number[1]
            if after or NEXT.match(line):
                section.ended = True
                section = None
        if section:
            section.lines[page] = section.lines.get(page, 0) + 1
            sent = ELSEWHERE.search(line)
            section.elsewhere |= sent is not None and len(section.named) < (ENOUGH if sent[0].endswith("같") else 1)
        if section and industry:
            section.named.add(re.sub(r"[\d,.%-]", "", line))
            section.named_on = page
        elif industry:
            strays.append((page, line))
    if section:
        section.ended = all(len(squeezed(text)) < 20 for text in texts[section.named_on :])
    return [section for section in found if section.named_on] or out_of_order(found, strays)


def out_of_order(empty: list[Section], strays: list[tuple[int, str]]) -> list[Section]:
    """A table whose words come after the page's other titles: its own has nothing under it, and does not say why."""
    for section in empty:
        named = {line for page, line in strays if page == section.first}
        if named and not section.unchanged and not section.elsewhere:
            return [Section(section.title, section.first, named, section.first)]
    return []


def limit_pages(texts: list[str]) -> set[int]:
    """The pages of every section of what may not come in, from its title to the next of its own level or of the one above:
    its title's page alone when where it ends is not known."""
    pages: set[int] = set()
    outline: list[tuple[str, int]] = []  # the titles the line stands under, by their numbers
    lines = [(page, line) for page, text in enumerate(texts, start=1) for line in map(squeezed, text.split("\n")) if line]
    for at, (first, title) in enumerate(lines):
        own = numbered(title)
        if not own:
            continue
        level = next((level for level, (how, _) in enumerate(outline) if how == own[0]), len(outline))
        # A list that starts over stands under the title before it; one that goes on closes those under it.
        outline[level:] = outline[level + 1 :] + [own] if own[1] == 1 else [own]
        if len(title) > HEADING_CHARS or not LIMITS.match(title):
            continue
        under: dict[int, int] = {}
        levels = dict(outline[-2:])
        for page, line in lines[at + 1 :]:
            number = numbered(line)
            goes_on = number and (number == (own[0], own[1] + 1) or number[1] > levels.get(number[0], number[1]))
            if NEXT.match(line) or HEADING.match(line) or goes_on:
                break
            # A list that starts over is the section's own.
            if number and number[1] == 1:
                levels.pop(number[0], None)
            under[page] = under.get(page, 0) + 1
        else:
            under = {first: under.get(first, 0)}
        if not under.get(first) and (not under or title.endswith("변경없음)")):
            continue
        printed = {page for page, count in under.items() if count > RUNNING_HEAD}
        pages |= {first} | (printed if len(under) <= LIMITS_PAGES else set())
    return pages


def names(name: str) -> re.Pattern[str] | None:
    """How a notice may call the complex: by its name less what kind of complex it is, its number, or the city before it."""
    cores = set()
    for part in re.split(r"[\[\]():,/·ㆍ]", squeezed(name)):
        core = KIND.sub("", ORDINAL.sub("", KIND.sub("", ORDINAL.sub("", part))))
        if len(core) >= 2 and not PART.search(core):
            cores |= {core, core[2:]} if len(core) >= 4 else {core}
    called = "|".join(map(re.escape, sorted(cores, key=len, reverse=True)))
    return re.compile(rf"(?:{called})(?:[가-힣\d·ㆍ,-]|\([가-힣\d,·]+\)){{0,14}}?(?:단지|지구|테크노|밸리|클러스터|산단|특구)") if cores else None


def areas(text: str) -> list[float]:
    return [float(area.replace(",", "")) for area in AREA.findall(squeezed(text))]


def named_with_area(texts: list[str], complex_: dict) -> set[int]:
    """The pages that print the complex's name and its official area together."""
    called = names(complex_["name"])
    official = complex_["official_area_m2"]
    return {page for page, text in enumerate(texts, start=1) if called and any(abs(area - official) <= 1.0 for area in areas(text)) and called.search(squeezed(text))}


def own_pages(texts: list[str], complex_: dict, others: list[dict]) -> set[int]:
    """The pages that speak of the complex, of a file `others` hold too.

    A gazette prints the plans of several complexes one after another: its own is from the page that prints its name with
    its official area to the one that prints another's. One of its own `kin` (the whole and its 구역) shares its plan, unless
    the file prints the kin's area and none near its own: then it is of that part alone. So is one titled with a part the
    complex is not named by, that does not print the complex's area."""
    pages = set(range(1, len(texts) + 1))
    strangers = [other for other in others if not other["kin"]]
    if strangers:
        mine = named_with_area(texts, complex_)
        theirs = set().union(*(named_with_area(texts, other) for other in strangers))
        starts = mine | theirs
        pages = {page for page in pages if (at := max((start for start in starts if start <= page), default=None)) and at in mine}
    printed = [area for text in texts for area in areas(text)]
    official = complex_["official_area_m2"]
    of_kin = any(abs(area - other["official_area_m2"]) <= 1.0 for other in others if other["kin"] for area in printed)
    if of_kin and not any(abs(area - official) <= official * NEARLY for area in printed):
        return set()
    titled = TITLED_PART.search(squeezed(texts[0])) if texts else None
    if titled and (titled[1] is None or titled[1] not in squeezed(complex_["name"])) and not any(abs(area - official) <= 1.0 for area in printed):
        return set()
    return pages


def industry_pages(texts: list[str], found: list[Section], own: set[int]) -> list[int]:
    """The pages of every section that prints the industries and starts on one of `own`, and every other page of `own` with a
    list of them or with what may not come in, in the notice's order. None when such a section runs on into what is another's: whose it is is not clear."""
    of_sections = {page for section in found if section.stands and section.first in own for page in range(section.first, section.last + 1)}
    if not of_sections or not of_sections <= own:
        return []
    # Both ways, for counting alone loses a complex that takes one or two industries and a list that runs on without the word.
    return sorted(of_sections | (limit_pages(texts) & own) | {page for page in own if CALLED.search(squeezed(texts[page - 1])) and industries_on(texts[page - 1]) >= ENOUGH})


def silent_of_industries(texts: list[str]) -> bool:
    """Whether the words say nothing of the industries, or that they stand as they were: what is not known to be so is not.
    A page may list them and never call them so."""
    if any(industries_on(text) >= ENOUGH for text in texts):
        return False
    words = UNCHANGED.sub("#", squeezed("".join(texts)))
    return MENTION.search(LEANS.sub("#", words)) is None
