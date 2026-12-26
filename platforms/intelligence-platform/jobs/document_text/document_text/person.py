"""Whether a page tells who a person is by their birth date: the one rule every document a reader opens is held to."""

from __future__ import annotations

import re

DASH, MASK = "‐‑–—―−－~-", "*xX●○◯〇＊•·#"
NUMBER = re.compile(rf"(?<![\d{DASH}])(\d\d)(\d\d)(\d\d)\s?[{DASH}]\s?(\d{{7}}(?!\d)|[1-8]?\s?[{MASK}])")
BORN = re.compile(
    r"(?:19[2-9]\d|20[01]\d)\s?[.\-/년]\s?\d{1,2}\s?[.\-/월]\s?\d{1,2}\s?[.일]?\s?생(?![가-힣])"
    r"|(?<!\d)\d{6}\s?생(?![가-힣])"
    r"|생\s?년\s?월\s?일\s?[:：)]?\s*\(?(?:\d{6}|(?:19|20)?\d\d\s?[.\-/년])"
)
WEIGHTS = (1, 2) * 6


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
        if 1 <= int(month) <= 12 and 1 <= int(day) <= 31 and not of_company(year + month + day, re.sub(r"\s", "", rest)):
            return True
    return BORN.search(text) is not None
