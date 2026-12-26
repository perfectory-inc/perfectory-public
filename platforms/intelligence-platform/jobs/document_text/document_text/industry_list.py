"""The 유치업종 of one notice: the whole list it prints, or none.

A list is read from the lines under its heading (주요 유치업종, 입주대상업종) to the next heading; a notice that
prints none may have the 업종별 배치계획, which names the same industries by lot. An industry is a KSIC division:
its code beside words of its official name, or its code after the section letter it belongs to.

A list is given only when it is known to be whole and in force:
- every code printed in it was read, for one that was not is an industry a reader would miss;
- it says neither a range (C10~C34) nor that any manufacture may come, which no list of divisions says;
- it says no industry in words alone, nor one the change takes away, nor a part of a division;
- the lists the notice prints agree, else one is the plan it replaced or another complex's;
- the notice names no other industry anywhere.
Of 30 complexes the rule was not made with, 27 lists were right (2026-12-27): a person looks at each before it is shown.
"""

from __future__ import annotations

import re
from collections import Counter
from dataclasses import dataclass, field

from .facts import bigrams, normalized

ENUMERATED = r"(?:\d{1,2}(?:-\d)?[.)]|[가나다라마바사아자차카타파하][.)]|\((?:\d{1,2}|[가나다라마바사아자차카타파하])\)|[①-⒇]|[IVXⅠ-Ⅻ]+\.)"
BULLET = r"[○◯◦❍□■◆◇▪•∙●ㅇㆍ․·*<〈\[-]"
NAMES = r"(?:주요)?(?:유치(?:대상)?업종|입주(?:대상|허용|가능)?업종)"
# A line that begins a section: what it lists, alone or before a colon, 변경 and the like.
LIST = re.compile(rf"^(?:{ENUMERATED})?{BULLET}?(?:산업(?:시설)?(?:용지|구역)의?)?{NAMES}(?:및입주기업체의?자격|및제한업종)?(?P<rest>[(:：\[<].*)?$")
PLAN = re.compile(rf"^(?:{ENUMERATED})*{BULLET}?(?:주요)?(?:유치업종(?:및|별)?)*(?:유치)?업종(?:의|별|에)?(?:공장)?(?:의)?배치계획(?!도|에|을|서|의)")
BOTH = re.compile(rf"^(?:{ENUMERATED})?{BULLET}?{NAMES}(?:및|과|ㆍ|·|,)(?:유치)?업종(?:의|별)?(?:공장)?배치계획")
# The head of the list's own table, printed again on each page the table runs to.
TABLE_HEAD = re.compile(rf"^(?:구분)?(?:{NAMES}|업종별?|대분류|중분류)?(?:구분)?(?:한국)?표준산업분류|^구분{NAMES}$|^{NAMES}(?:비고|업종명|코드)")
ALLOTTED = re.compile(r"면적|구성비|업체수|㎡|비율")
NUMBERED = re.compile(rf"^\s*(?:{ENUMERATED}|{BULLET}\s|[○◯◦❍□■◆◇▪•∙●ㅇㆍ])")
STOP = re.compile(r"제한|자격|기반시설|시행자|시행방법|시행기간|재원|수용|토지이용|처분|배치기준|배치도|배치계획도|주요시설|관리기관|관리방법|관리업무|도시관리|지형도면|유치업종별|지원시설|공공시설|건축|인구|용적률")
NOTE = re.compile(r"^(?:\([^)]{0,6}\))?(?:※|주\)|주\d*[.)]|\*|-?단[,.)]|비고[:：])")
PRIOR = re.compile(r"^(?:[(<\[「]?(?:기정|당초|변경전)[)>\]」]?)(?!변경)(?=[:：]|$|[가-힣(A-U0-9])")
CURRENT = re.compile(r"^(?:[(<\[「]?(?:금회)?변경후?[)>\]」]?)(?=[:：]|$|[가-힣(A-U0-9])")
RANGE = re.compile(r"(?<!\d)[A-U]?\(?(\d{2})\)?(?:\([^()]{2,40}\)|[.:]?[가-힣,ㆍ·;:]{3,40})?\)?[~∼～〜][가-힣,ㆍ·;:]{0,40}\(?[A-U]?\(?(\d{2})\)?(?!\d)")
EVERY = re.compile(r"네거티브|제한업종(?:이?외|을제외)|전체?제조업|제조업전체|모든제조업|분류표?상의?제조업(?:으로|에한|을|이면|[(]|$)|(?<!발)전업종")
CODE = re.compile(
    r"(?<![A-Za-z0-9])(?P<letter>[A-U])[\s-]?(?P<lettered>\d{2})(?!\d)"
    r"|\(\s*(?P<bracketed>\d{2})\s*\)"
    r"|(?<![\d.,A-Za-z~∼-])(?P<bare>\d{2})(?![\d,%~∼-]|\.\d)(?=\s*[.)]?\s*(?:1차|제1차|[가-힣]))"
)
# "1차 철강 제조업(C241)": a part of a division, which the division's name would say more than.
PART = re.compile(r"(?:(?<![A-Za-z0-9])[A-U]\s?|\(\s*|(?<=\n))(\d{2})\d{1,3}(?![\d,.년~-])")
# The power made on a factory's roof (35114) and a factory let (68112), which most notices admit beside the list and
# some print as the whole division: neither tells a reader that the division may come, so neither is given.
BESIDE = {"35": r"3511|태양|옥상|지붕", "68": r"681|임대"}
PRIOR_TITLE = re.compile(r"[(<\[](?:기정|당초|변경전)[)>\]]")
MAKER = re.compile(r"^[^\n\d]{0,40}?(?:제조업|서비스업|공급업|개발업|재생업|수리업|통신업)")
MANUFACTURE = re.compile(r"제\s*조\s*업|[가-힣]\s*공\s*업(?!\s*(?:지역|단지|용지))")
# A code that begins its line, and a word after it that is no unit.
LISTED = re.compile(r"\n\s*$")
WORD = re.compile(r"^[\s.)]*(?!년|월|일|개|호|필지|블록|명|차|조|항|인|층|부|만|억)[가-힣]{2,}")
# "제한업종 C12, C15": the row of a table that says what does not come.
BARRED = re.compile(r"(?:제한|제외|불허|금지)(?:대상)?업종")
# "폐기물(38)을 제외한", "C31 삭제": what the list says does not come.
LEFT_OUT = re.compile(r"^[\s,]*제외|^[\s)\]]*(?:[을를은는]\s*제외|삭\s*제)|^[^\n]*(?:제척|삭제)")
# A row that loses all its area, or keeps no area and no share after 변경: what the plan in force no longer takes.
EMPTIED = re.compile(r"(?<![\d,.])(\d[\d,.]*)\s.*(?:[△▽▲]|감\s?\)?)\s?\1(?![\d,.])|\d[\d,.]{4,}\s+\d{1,2}\.\d+\s+-\s+-\s*$|\d\s+-\s+[\d.,]+\s+-\s*$")
# "10, 11 식료품 및 음료 제조업": several divisions in one cell.
TOGETHER = re.compile(r"(?m)^\W*[A-U]?\s?(\d{2}(?:\s*[,·ㆍ./]\s*[A-U]?\d{2})+)(?=\s*[가-힣])")
COUNTED = re.compile(r"(?<![\d.,])(\d{1,2})개(?:의)?(?:업종|분야|중분류|산업분류)")
# The words an industry goes by, and the divisions one of which a list that says the word has.
WORDS = {
    "식료품|식품": {"10", "11"}, "음료": {"11"}, "담배": {"12"}, "섬유": {"13", "14"}, "의복|의류": {"14"}, "가죽": {"15"},
    "목재": {"16"}, "펄프|종이|제지": {"17"}, "인쇄": {"18"}, "코크스|연탄|석유": {"19", "20"}, "화학": {"20", "21"},
    "의약|의료용": {"21"}, "고무|플라스틱": {"22"}, "비금속|광물": {"23"}, "1차금속|철강": {"24"}, "금속가공|조립금속": {"25"},
    "전자|컴퓨터": {"26", "62"}, "정밀|광학": {"27"}, "전기장비|전기기계": {"28"}, "기타기계|기계및장비": {"29"},
    "자동차|트레일러": {"30", "45", "95"}, "운송장비": {"31"}, "가구": {"32"}, "기타제품": {"33"},
    "폐기물|재활용|재생업": {"37", "38", "39"}, "창고업|물류업|운수업|도매": {"46", "49", "52"}, "연구개발업": {"70"}, "출판": {"58"},
    "지식산업(?!센터)|정보통신산업": {"58", "59", "60", "61", "62", "63", "70", "71", "72", "73"},
}
EXCEPTED = re.compile(r"[^\s,;:()]*(?:및|,|·)?\s*[^\s,;:()]*\s*(?:은|는|을|를)?\s*제외")
# "C17은 골판지 상자 제조업(C17212)에 한함": a part of a division again. A lot it is limited to is no part of it.
LIMITED = re.compile(r"([^\n]{0,50})(?:에\s*한(?:함|정|하여|해)|한정\s*입주)")
ELSEWISE = re.compile(r"태양|발전|임대|부동산|351|68\d|번지|블[록럭]|필지|구역|용지|옥상|지붕|경우|업체|공장|시설|기관|입주|폐수|서비스업\\s*\\([A-U]?\\d\\d\\)$")
LINES = 90
NEAR = 46


@dataclass
class Industry:
    division: str
    page: int
    name: str
    quote: str


@dataclass
class Section:
    kind: str
    lines: list[tuple[int, str]]
    industries: dict[str, Industry] = field(default_factory=dict)
    unread: list[str] = field(default_factory=list)
    left_out: set[str] = field(default_factory=set)
    every: bool = False
    count: int = 0
    said: str = ""
    printed: str = ""


def compact(text: str) -> str:
    return re.sub(r"\s", "", text)


def named(words: str, official: str) -> bool:
    """Whether the words beside a code are those of its division."""
    want = bigrams(normalized(official))
    # 통신업 for 우편 및 통신업: the end of the name, printed next to the code.
    part = re.match(r"^[\s.)]*([가-힣]{2,}업)(?![가-힣])", words) or re.search(r"(?<![가-힣])([가-힣]{2,}업)[\s:;(]*$", words)
    if part and not part.group(1).endswith("제조업") and compact(official).endswith(part.group(1)):
        return True
    # 식료품 for 식료품 제조업: the beginning of it.
    part = re.match(r"^[\s.)]*([가-힣]{2,})(?![가-힣])", words)
    if part and compact(official).startswith(part.group(1)):
        return True
    return bool(want) and len(want & bigrams(normalized(words))) / len(want) >= 0.5


def another(before: str, after: str, known: set[str], ksic: dict[str, tuple[str, str]]) -> bool:
    """Whether the words next to a code are the whole name of a division other than its own and that of the code
    before it: the code is of an older classification."""
    beside = re.sub(r"[\s([<:]+$", "", before), re.sub(r"^[\s)\]>:.]+", "", after)
    names = {other: compact(name) for other, (_, name) in ksic.items() if other not in known}
    return any(compact(beside[0]).endswith(name) or compact(beside[1]).startswith(name) for name in names.values())


def printed(before: str, after: str, code: str, follows: bool) -> tuple[str, str]:
    """The name beside a code as it is printed, and the two together."""
    if follows:
        name = re.match(r"[\s.):]*([^\d]*?업(?![가-힣])|[^\n\d]*)", after).group(1)
    else:
        lines = before.rstrip(" ([<").split("\n")
        name = lines[-1] if re.search(r"[가-힣]{3}", lines[-1]) or len(lines) == 1 else " ".join(lines[-2:])
    name = re.sub(rf"^(?:{ENUMERATED}|{BULLET}|[],;:)>\s])+", "", " ".join(name.split())).strip(" ([<")
    opening = before[len(before.rstrip(" ([<")) :]
    return name, f"{code} {name}" if follows else f"{name}{opening}{code}{')' if '(' in opening and after.startswith(')') else ''}"


def heading(line: str) -> str:
    """What section the line begins: `list`, `both` (its parts follow), `plan`, `stop`; `` within one."""
    text = compact(line)
    if len(text) <= 60:
        if BOTH.match(text):
            return "both"
        if PLAN.match(text):
            return "plan"
        if TABLE_HEAD.match(text) and not CODE.search(line):
            return "plan head" if ALLOTTED.search(text) else "list head"
    match = LIST.match(text)
    if match and not ALLOTTED.search(text):
        return "list"
    if match or (len(text) <= 40 and re.search(NAMES, text) and ALLOTTED.search(text)):
        return "plan"
    if re.match(rf"^(?:{ENUMERATED}|{BULLET})*(?:입주)?{BARRED.pattern}(?!이?외|을제외)", text):
        return "stop"
    if len(text) <= 50 and NUMBERED.match(line) and STOP.search(text) and not CODE.search(line) and not EVERY.search(text):
        return "stop"
    return ""


def sections(texts: list[str]) -> list[Section]:
    out: list[Section] = []
    open_: Section | None = None
    for page, text in enumerate(texts, start=1):
        for line in text.replace("\0", " ").split("\n"):  # what some PDFs hold for a space
            if not line.strip():
                continue
            kind = heading(line)
            if kind.endswith(" head"):  # the open section's table, or the section itself where no title is printed
                if open_ is None and not re.search(NAMES, compact(line)):
                    continue
                if open_ is None:
                    out.append(open_ := Section(kind.split()[0], []))
                kind = ""
            if kind == "stop":
                open_ = None
            elif kind:
                out.append(open_ := Section(kind, [(page, line)]))
            elif open_ is not None:
                if len(open_.lines) >= LINES or (open_.lines and page > open_.lines[-1][0] + 1):
                    open_ = None
                else:
                    open_.lines.append((page, line))
    return out


def in_force(lines: list[tuple[int, str]]) -> tuple[list[tuple[int, str]], list[tuple[int, str]]]:
    """The lines without notes and without the 기정 list a 변경 list replaces, and the lines of that list."""
    kept, noting, going_on = [], False, False
    for page, line in lines:
        text = compact(line)
        noting = NOTE.match(text) is not None or (noting and not NUMBERED.match(line) and (going_on or not CODE.match(line.strip())))
        going_on = text.endswith((",", "·", "~"))
        if not noting:
            kept.append((page, line))
    plain = [re.sub(rf"^(?:{ENUMERATED}|{BULLET}|m(?=[가-힣]))", "", compact(line)) for _, line in kept]
    # 기정 before an industry and its area is the state of that row, not the title of a list.
    prior = next((at for at, text in enumerate(plain) if PRIOR.match(text) and not re.search(r"\d,\d{3}", text)), None)
    current = next((at for at, text in enumerate(plain) if prior is not None and at > prior and CURRENT.match(text)), None)
    return (kept, []) if current is None else (kept[:prior] + kept[current:], kept[prior:current])


def read(section: Section, ksic: dict[str, tuple[str, str]]) -> Section:
    text, starts = "", []
    for page, line in in_force(section.lines)[0]:
        starts.append((len(text), page))
        text += line.strip() + "\n"
    codes = list(CODE.finditer(text))
    barred = BARRED.search(text, text.find("\n"))  # a title may name both
    if barred and any(0 < match.start() - barred.end() < NEAR or 0 <= barred.start() - match.end() < 8 for match in codes):
        section.left_out.add(barred.group(0))
    for at, match in enumerate(codes):
        code = match.group("lettered") or match.group("bracketed") or match.group("bare")
        letter, bare = match.group("letter"), match.group("bare")
        before = text[max(codes[at - 1].end() if at else 0, match.start() - NEAR) : match.start()]
        after = text[match.end() : min(codes[at + 1].start() if at + 1 < len(codes) else len(text), match.end() + NEAR)]
        section_letter, official = ksic.get(code, ("", ""))
        last = next((code for code in codes[at - 1].group("lettered", "bracketed", "bare") if code), "") if at else ""
        # 태양광 발전업(35): the name a notice gives the division it lies in.
        solar = code == "35" and re.search(r"(?:발\s*전\s*(?:사\s*)?|전\s*기\s*)업[^가-힣]*$", before)
        follows = bool(official) and named(after, official)
        if official and (follows or (not bare and named(before, official)) or solar or (letter == section_letter and not another(before, after, {code, last}, ksic))):
            if LEFT_OUT.match(after):
                section.left_out.add(code)
                continue
            page = [page for start, page in starts if start <= match.start()][-1]
            section.industries.setdefault(code, Industry(code, page, *printed(before, after, match.group(0).strip(), follows)))
        elif (letter and letter not in "AB") or (bare and (MAKER.match(after) or (section.kind == "list" and LISTED.search(before) and WORD.match(after)))) or (match.group("bracketed") and re.search(r"업\s*[;:]?[^()\n]{0,16}$", before)):
            section.unread.append(code)
    section.unread += [code for cell in TOGETHER.findall(text) for code in re.findall(r"\d{2}", cell) if code in ksic]
    section.unread = [code for code in section.unread if code not in section.industries] + sorted(section.left_out)
    section.unread += [code for code in PART.findall(text) if code in ksic and code not in BESIDE]
    # The 기정 list beside or around the 변경 one: what stands once is in one of the two alone.
    body = compact(text[text.find("\n") :])
    if "기정" in body and not ALLOTTED.search(body):
        times = Counter(match.group("lettered") or match.group("bracketed") or match.group("bare") for match in codes)
        section.unread += [code for code in section.industries if times[code] < 2]
    section.said = compact(EXCEPTED.sub("", text))
    section.unread += [line[:9] for line in text.split("\n") if EMPTIED.search(line) and CODE.search(line)]
    section.count = max((int(count) for count in COUNTED.findall(section.said)), default=0)
    replaced = set(in_force(section.lines)[1])
    section.printed = "\n".join(line.strip() for at, line in section.lines if (at, line) not in replaced)  # its notes too
    section.unread += [part[-20:] for part in LIMITED.findall(section.printed) if re.search(r"업|제조|\d{3}", part) and not ELSEWISE.search(part)]
    whole = compact("\n".join(line for line in section.printed.split("\n") if not re.search(r"제한|불허|제외\s*업종", line)))
    spans = [{code for code in ksic if first <= code <= last} for first, last in RANGE.findall(whole)]
    section.every = any(EVERY.search(compact(line)) for line in text.split("\n")) or EVERY.search(compact(text)) is not None or any(not span <= section.industries.keys() for span in spans)
    return section


def named_anywhere(texts: list[str], replaced: set[tuple[int, str]], ksic: dict[str, tuple[str, str]]) -> set[str]:
    """The divisions the document prints by code and name on one line, or as C10 where nothing is barred, in any
    section but a `replaced` list."""
    found = set()
    for line in (line for page, text in enumerate(texts, start=1) for line in text.replace("\0", " ").split("\n") if (page, line) not in replaced):
        for match in CODE.finditer(line):
            code = match.group("lettered") or match.group("bracketed") or match.group("bare")
            if code not in ksic or (match.group("bare") and not re.match(r"\s*\S?\s*$", line[: match.start()])):
                continue
            beside = (line[match.end() : match.end() + NEAR], line[max(0, match.start() - NEAR) : match.start()])
            lettered = re.fullmatch(rf"{ksic[code][0]}\d\d", match.group(0)) and not re.search("제한|불허", line)
            if lettered or any(named(words, ksic[code][1]) for words in beside):
                found.add(code)
    return found


def beside(found: list[Section]) -> set[str]:
    """The divisions of `BESIDE` the lists admit only as the part every factory may add."""
    said = compact("".join(each.printed for each in found))
    return {code for code, part in BESIDE.items() if re.search(part, said)}


def industries(texts: list[str], ksic: dict[str, tuple[str, str]]) -> tuple[str, list[Industry]]:
    """(`read`, the industries), or why none: `not_whole`, `disagree`, `range`, `named_elsewhere`,
    `without_codes`, `not_stated`."""
    every = [read(section, ksic) for section in sections(texts)]
    found = [each for each in every if each.industries or each.unread or each.every]
    lists = [each for each in found if each.kind == "list"]
    prior = [each for each in lists if PRIOR_TITLE.search(compact(each.lines[0][1]))]
    if len(prior) < len(lists):
        found = [each for each in found if not any(each is old for old in prior)]
    if not found:
        uncoded = any(each.kind == "list" and any(MANUFACTURE.search(line) for _, line in each.lines) for each in every)
        return "without_codes" if uncoded else "not_stated", []
    # The heading's list may leave to the plan what only some lots take, and a plan's table names a part of the list.
    whole = max(found, key=lambda each: len(each.industries))
    if any(each.every for each in found if each is whole or each.kind == "list"):
        return "range", []
    if any(each.unread or each.count > len(each.industries) for each in found if each is whole or each.kind == "list"):
        return "not_whole", []
    # What a list says in words alone, or by a code its lines hid.
    said = "".join(each.said for each in every if each is whole or each.kind == "list" and not any(each is old for old in prior))
    if any(re.search(word, said) and not divisions & whole.industries.keys() for word, divisions in WORDS.items()):
        return "not_whole", []
    # Two lists that differ are of two complexes, or of two parts of one.
    if len({frozenset(each.industries) for each in found if each.kind == "list"}) > 1 or any(not each.industries.keys() <= whole.industries.keys() for each in found):
        return "disagree", []
    # An industry named elsewhere may be one the list's own lines hid; the reader would take it for one that may not come.
    replaced = {line for each in every for line in (each.lines if any(each is old for old in prior) else in_force(each.lines)[1])}
    unread = {code for each in found for code in each.unread}
    if (named_anywhere(texts, replaced, ksic) | unread) - whole.industries.keys() - BESIDE.keys():
        return "named_elsewhere", []
    taken = [each for code, each in whole.industries.items() if code not in beside(found)]
    return ("read", taken) if taken else ("without_codes", [])
