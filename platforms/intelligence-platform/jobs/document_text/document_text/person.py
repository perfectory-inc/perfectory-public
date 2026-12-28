"""Whether a page tells who a person is by their birth date: the one rule every document a reader opens is held to."""

from __future__ import annotations

import re
from collections.abc import Iterator

DASH, MASK = "‐‑–—―−－~-", "*xX●○◯〇＊•·#"
NUMBER = re.compile(rf"(?<![\d{DASH}])(\d\d)(\d\d)(\d\d)\s?[{DASH}]\s?(\d{{7}}(?!\d)|[1-8]?\s?[{MASK}])")
BORN = re.compile(
    r"(?:19[2-9]\d|20[01]\d)\s?[.\-/년]\s?\d{1,2}\s?[.\-/월]\s?\d{1,2}\s?[.일]?\s?생(?![가-힣])"
    r"|(?<!\d)\d{6}\s?생(?![가-힣])"
    r"|생\s?년\s?월\s?일\s?[:：)]?\s*\(?(?:\d{6}|(?:19|20)?\d\d\s?[.\-/년])"
)
WEIGHTS = (1, 2) * 6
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
# How far above and below its line a day's column of names is looked for.
NEAR_LINES = 3


def of_company(first: str, rest: str) -> bool:
    """A company's registration number has the shape of a person's. Its last digit checks the others; masked, it still
    starts with its registry office, 11 to 22, where a person's would say born before 1923."""
    if len(rest) == 7 and rest.isdigit():
        digits = [int(digit) for digit in first + rest]
        return rest[0] in "09" or (10 - sum(digit * weight for digit, weight in zip(digits[:12], WEIGHTS, strict=True)) % 10) % 10 == digits[12]
    return rest[0] in "1256" and int(first[:2]) <= 22


def named(text: str) -> bool:
    """A resident number, masked or whole, or a birth date: a register prints it beside the name and the home."""
    for found in NUMBER.finditer(text):
        year, month, day, rest = found.groups()
        if _is_day(month, day) and not of_company(year + month + day, re.sub(r"\s", "", rest)):
            return True
    # Where a page speaks of birth dates, any day's shape may be one.
    return BORN.search(text) is not None or BIRTH.search(text) is not None and any(list(_days(line)) for line in text.split("\n"))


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
