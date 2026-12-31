"""Whether a page tells who a person is by their birth date: the one rule every document a reader opens is held to."""

from __future__ import annotations

import re
from collections.abc import Collection, Iterator

DASH, MASK = "‐‑–—―−－~-", "*xX●○◯〇＊•·#"
NUMBER = re.compile(rf"(?<![\d{DASH}])(\d\d)(\d\d)(\d\d)\s?[{DASH}]\s?(\d{{7}}(?!\d)|[1-8]?\s?[{MASK}])")
BORN = re.compile(
    r"(?:19[2-9]\d|20[01]\d)\s?[.\-/년]\s?\d{1,2}\s?[.\-/월]\s?\d{1,2}\s?[.일]?\s?생(?![가-힣])"
    r"|(?<!\d)\d{6}\s?생(?![가-힣])"
    r"|생\s?년\s?월\s?일\s?[:：)]?\s*\(?(?:\d{6}|(?:19|20)?\d\d\s?[.\-/년])"
)
# The figures of a birth date set before its words, as letters over them are told apart in some files.
BORN_APART = re.compile(r"(?:19|20)\d\d\s+\d\d?\s+\d\d?\s*[^\n\d]{0,20}년\s*월\s*일\s*생")
WEIGHTS = (1, 2) * 6
KINDS_OF_A_COMPANY = ("11", "12", "13", "14", "15", "21", "22", "31")
# What is asked of a page is whether a birth date may stand beside a person, not in which words, so any day's shape counts.
# Not inside a longer number, and not a year cut short ('99), which no birth date is.
_START = rf"(?<![\dA-Za-z'‘’`´])(?<![\dA-Za-z][.,/{DASH}])"
WRITTEN = re.compile(
    _START + rf"(19[2-9]\d|20[01]\d|\d\d)\s?[.,/년{DASH}]\s?(\d\d?)\s?[.,/월{DASH}]\s?(\d\d?)"
    rf"(?!\d|%|\s?[./{DASH}]\s?\d|\s?일?\s?(?:부터|까지))"
)
SIX = re.compile(_START + rf"(\d\d)\s?(\d\d)\s?(\d\d)(?![\dA-Za-z]|[.,]\d)(?:\s?[{DASH}]\s?(\d*))?")


def _spaced(*words: str) -> str:
    return "|".join(r"\s?".join(word) for word in words)


BIRTH = re.compile(_spaced("생년월", "주민등록번호", "주민번호"))
NAMES = re.compile(
    _spaced(
        *("성명", "이름", "소유자", "공유자", "채무자", "체납자", "임차인", "임대인", "대표자", "대표이사", "위탁자", "권리자", "의무자"),
        *("점유자", "신청인", "상속인", "보증인", "배우자", "매도인", "매수인"),
    )
)
# A register's column of who holds a right. In it a person's name stands after what they are, or ends its line; the home
# they live in follows, a company's address follows a longer name or one that says what it is.
HOLDERS = re.compile(r"권\s?리\s?자\s?및\s?기\s?타\s?사\s?항|등\s?기\s?명\s?의\s?인|【\s*[갑을]\s*구\s*】")
_SURNAMES = "강고곽구권길김나남노도류마문민박방배백변봉서석선설성손송신심안양엄여염오옥우원위유육윤이인임장전정제조주지진차채천최추탁태하한함허현형홍황"
_HOME = (
    r"(?:(?:서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충청|충북|충남|전라|전북|전남|경상|경북|경남|제주)[가-힣]{0,6}|[가-힣]{1,4}[시군])"
    r"[ \t]+[가-힣\d]+[시군구읍면동로길](?![가-힣])"
)
_NUMBER = rf"(?:[ \t]+\d{{6}}\s?[{DASH}]\s?[\d{MASK}]+)?[ \t]*"
_NEXT_LINE = r"\n(?:[^\n]{0,24}[^\n가-힣])?"
AT_HOME = re.compile(
    rf"(?:채\s?무\s?자|소\s?유\s?자|공\s?유\s?자|권\s?리\s?자|채\s?권\s?자|[가-힣]*권자|수익자|위탁자)[ \t]+[가-힣]{{2,4}}(?<!은행|회사|조합|금고|신탁|공사|공단|보험|.시|.군)"
    # A name that ends the page has its home on the next.
    rf"{_NUMBER}(?:(?:{_NEXT_LINE}|[ \t]+){_HOME}|\s*\Z)"
    rf"|(?<![가-힣])(?!임야)[{_SURNAMES}][가-힣]{{1,3}}"
    rf"(?<!은행|회사|조합|금고|신탁|공사|공단|보험|지점|설정|이전|계약|보존|소유|지분){_NUMBER}{_NEXT_LINE}{_HOME}"
)
# A notice of a taking lists whose the land is: their home first, and their name after it.
OWNERS = re.compile(
    r"소유자.{0,8}주소|주소.{0,4}성명(?!상호)|성명주소|토지(?:등의)?세목|토지조서|물건조서|소유자(?:명부|조서)|관계인의성명"
)
ADDRESSES = re.compile(r"(?:성명|이름|소유자|공유자|권리자|대상자|점유자|수령인).{0,12}(?<!이메일)(?<!인터넷)주소|주소.{0,4}(?:성명|이름|소유자)(?!상호)")
# A company's head or clerk stands right after it, and the address after them is the company's.
_COMPANY = r"㈜|\(주\)|주식회사|유한회사|법인|대표(?:이사|자)?(?!소유|토지|지번)|회사|상호|공사|공단|조합(?!원)|사무소|[시군구]청"
_PARTY = re.compile("소유자|공유자|권리자|점유자|임차인|임차자|세입자")
HOME_BY_ROAD = re.compile(rf"(?={_HOME})[^\n]*?(?:[로길]\s*\d+|\d\s*호|아파트|빌라)")
_NAME = rf"[ \t\n]+([{_SURNAMES}][가-힣]{{1,3}})(?![가-힣])"
AFTER_A_HOME = re.compile(rf"{_HOME}[^\n]{{0,60}}?[\d)호지]{_NAME}")
AFTER_A_UNIT = re.compile(rf"\d동\s*\d+호[^\n가-힣]{{0,3}}(?:\([^\n)]{{0,40}}\))?{_NAME}")
AN_ADDRESS = re.compile(rf"{_HOME}|[가-힣]{{2,}}[로길]\s?\d")
# The rules above look for the common ones; what a model already takes for a name may start with a rarer one too.
_RARER_SURNAMES = "갈감경공국금기단맹명모목반복빈사소승시어연예왕용은음좌편팽표피"
# A lot, and no day, sum or unit.
_LOT = r"[^\S\n]*(?:산\s*)?\d{1,4}(?:\s?-\s?\d{1,4})?(?![\d,.\-]|\s?[호동층세㎡%])"
# What an office writes over the letters of a name it hides.
_HIDDEN = "*＊ㅇ○◯〇●"
# A name its office hides one letter of, and one it shows any part of.
ALMOST_A_NAME = re.compile(rf"(?<![가-힣{_HIDDEN}])[{_SURNAMES}][ \t]?(?:[{_HIDDEN}][ \t]?[가-힣]|[가-힣][ \t]?[{_HIDDEN}])(?![가-힣{_HIDDEN}])")
_PART_OF_A_NAME = re.compile(rf"(?<![가-힣{_HIDDEN}])[{_SURNAMES}][ \t]?[가-힣]?[{_HIDDEN}]{{1,3}}(?![{_HIDDEN}])[가-힣]?(?![가-힣])")
# A row of a list of land: a lot, what the land is, or was and is, and how much of it.
_KINDS = "(?:전|답|대|임야?|도로?|구거?|목|목장용지|잡|잡종지|장|공장용지|하?천|유지?|제방?|과|과수원|묘지?|종|창|창고용지|주|주차장|체|공원?|수|철|학|사|광|염|양)"
_LAND = re.compile(rf"\d\s*{_KINDS}(?:\s+{_KINDS})?\s+[\d*]")
_IN_A_TOWN = re.compile(rf"{_HOME}(?:[ \t]*(?:[가-힣\d]+[구읍면동리가]|산?\d|\(|$)|$)")
_A_DOOR = re.compile(r"[가-힣][로길]\s?\d|\d\s*동\s*\d+\s*호|\d\s*[가-힣]{2,}(?:아파트|빌라|맨션)|\d\s*\([가-힣]{1,5}[동리가]\d?[,)]")
_A_LOT_IN_A_TOWN = re.compile(rf"{_HOME}[^\n\d*]*(?<=[동리가])\s?산?\s?\d")
# How far above and below its line a day's column of names is looked for.
NEAR_LINES = 3


def of_company(first: str, rest: str) -> bool:
    """A company's registration number has the shape of a person's. Its last digit checks the others; masked, it still
    starts with its registry office, 11 to 22, where a person's would say born before 1923, and ends with what kind it is."""
    if len(rest) == 7 and rest.isdigit():
        digits = [int(digit) for digit in first + rest]
        return rest[0] in "09" or (10 - sum(digit * weight for digit, weight in zip(digits[:12], WEIGHTS, strict=True)) % 10) % 10 == digits[12]
    return rest[0] in "1256" and int(first[:2]) <= 22 and first[4:] in KINDS_OF_A_COMPANY


def named(text: str) -> bool:
    """A resident number, masked or whole, or a birth date: a register prints it beside the name and the home."""
    for found in NUMBER.finditer(text):
        year, month, day, rest = found.groups()
        if _is_day(month, day) and not of_company(year + month + day, re.sub(r"\s", "", rest)):
            return True
    # Where a page speaks of birth dates, any day's shape may be one.
    return BORN.search(text) is not None or BORN_APART.search(text) is not None or BIRTH.search(text) is not None and any(list(_days(line)) for line in text.split("\n"))


def beside_a_name(text: str) -> bool:
    """A day's shape near a column of names, which a sale's papers hold birth dates in. A notice is not asked this: beside
    its developer's name stands the period it builds in."""
    lines = text.split("\n")
    for at, line in enumerate(lines):
        for year in _days(line):
            # Under a name alone, a day of the last years is a sale's or a register's.
            grown = not 11 <= year % 100 <= 26 or year < 2000 and year > 99
            if grown and NAMES.search("\n".join(lines[max(0, at - NEAR_LINES) : at + NEAR_LINES + 1])):
                return True
    return False


def may_be_called(word: str) -> bool:
    """Whether a word is one that a Korean name may be: a surname and as much again, or two of them."""
    name = re.sub(r"\s+", "", word)
    return re.fullmatch("[가-힣]{2,5}", name) is not None and name[0] in _SURNAMES + _RARER_SURNAMES


def is_a_place(name: str, text: str) -> bool:
    """Whether a name is one of a place: no one's ends as a town's does, and a village's has a lot after it wherever it stands,
    one of them such as no other number is. A city's stands before the word for one."""
    said = r"\s*".join(map(re.escape, name))
    is_a_citys = re.search(rf"(?<![가-힣]){said}[ \t]*[시군][ \t]*(?:고\s?시|공\s?고|공\s?보)", text) is not None and re.search(
        rf"(?:성\s*명|이\s*름|{_PARTY.pattern})[\s:]*{said}", text
    ) is None
    return name[-1] in "읍면" or is_a_citys or (
        name[-1] in "동리로길" and re.search(rf"{said}[^\S\n]*(?:산\s*\d|\d+\s?-\s?\d)", text) is not None and re.search(rf"{said}(?!{_LOT})", text) is None
    )


def in_a_register(text: str) -> bool:
    """A register writes a person's home under who holds a right."""
    return HOLDERS.search(text) is not None and AT_HOME.search(text) is not None


def at_home(text: str) -> bool:
    """Whether a text that is not read surely may tell a person's home: under their name, as a register writes who holds a
    right, or before it, as a notice lists whose the land is. A company's address and the property's own are not a home, and
    one word after the property's own is no name: two are."""
    return (
        in_a_register(text)
        or OWNERS.search(re.sub(r"[^가-힣]", "", text)) is not None
        or AFTER_A_UNIT.search(text) is not None
        or len(set(AFTER_A_HOME.findall(text))) > 1
    )


def may_have_an_address(text: str) -> bool:
    return re.search(_HOME, text) is not None or ADDRESSES.search(re.sub(r"[^가-힣]", "", text)) is not None


def lists_homes(text: str) -> bool:
    """A list with a column of names and one of addresses, and two of them that are of a road or a unit."""
    return ADDRESSES.search(re.sub(r"[^가-힣]", "", text)) is not None and len(HOME_BY_ROAD.findall(text)) > 1


def lives_at(names: Collection[str], text: str) -> bool:
    """Whether one of the people the page names stands with their home: after them on their line or the next, or, by its road
    or its unit, before them. Land is told by its lot, and whose it is may be shown. A list of names with a column of addresses
    is of homes, and one name's is on a line near it, as a narrow column breaks both."""
    lines = text.split("\n")
    theirs = [(at, found) for name in names for at, line in enumerate(lines) for found in re.finditer(r"\s*".join(map(re.escape, name)), line)]
    theirs = [(at, found) for at, found in theirs if not is_of_a_company(lines[at], found.start())]
    if theirs and ADDRESSES.search(re.sub(r"[^가-힣]", "", text)) and (
        len(names) > 1 or HOME_BY_ROAD.search(text) or any(AN_ADDRESS.search("\n".join(lines[max(0, at - NEAR_LINES) : at + NEAR_LINES + 1])) for at, _ in theirs)
    ):
        return True
    return any(
        re.search(_HOME, lines[at][found.end() :])
        or HOME_BY_ROAD.search(lines[at][: found.start()])
        or not lines[at][found.end() :].strip()
        and HOME_BY_ROAD.match("".join(lines[at + 1 : at + 2]).strip())
        for at, found in theirs
    )


def lives_beside_land(names: Collection[str], text: str) -> bool:
    """Whether a list of land shows an address, not the land's own, on a line near one of the people: its columns are narrow
    and a page that goes on has no head, so nothing says whose the address is."""
    if not _is_of_land(text):
        return False
    lines = text.split("\n")
    said = re.compile("|".join(r"\s*".join(map(re.escape, name)) for name in names))
    addresses = [_A_DOOR.search(line) is not None or _LAND.search(line) is None and _IN_A_TOWN.search(line) is not None for line in lines]
    return any(any(addresses[max(0, at - NEAR_LINES) : at + NEAR_LINES + 1]) for at, line in enumerate(lines) if said.search(line))


def lists_homes_of_the_half_named(text: str) -> bool:
    """Whether a list of names or of land shows a home whole beside a name it shows a part of."""
    if ADDRESSES.search(re.sub(r"[^가-힣]", "", text)) is None and not _is_of_land(text):
        return False
    lines = text.split("\n")
    homes = [_A_DOOR.search(line) is not None or _LAND.search(line) is None and _A_LOT_IN_A_TOWN.search(line) is not None for line in lines]
    return any(any(homes[max(0, at - NEAR_LINES) : at + NEAR_LINES + 1]) for at, line in enumerate(lines) if _PART_OF_A_NAME.search(line))


def _is_of_land(text: str) -> bool:
    return sum(_LAND.search(line) is not None for line in text.split("\n")) > 1


def is_a_company(said: str) -> bool:
    return re.search(r"㈜|\([주유재사]\)|주식회사|유한회사|법인|공사|공단|조합(?!원)|은행|금고|협회|[시군구]청", said) is not None


def is_of_a_company(line: str, at: int) -> bool:
    """Whether what stands at a place on the line stands right after a company."""
    before = re.sub(r"\s", "", line[:at])
    return re.search(rf"(?:{_COMPANY})[^\d]{{0,12}}$", before) is not None and _PARTY.search(before) is None


def _days(line: str) -> Iterator[int]:
    """The year of every day's shape: 1999. 1. 1, 99.01.01 or 990101, which a resident number starts with."""
    for year, month, day in WRITTEN.findall(line):
        if _is_day(month, day):
            yield int(year)
    for year, month, day, rest in SIX.findall(line):
        # An account, a document and a telephone go on with digits; so does a whole number, which `named` reads.
        if _is_day(month, day) and len(rest) <= 1:
            yield int(year)


def _is_day(month: str, day: str) -> bool:
    return 1 <= int(month) <= 12 and 1 <= int(day) <= 31
