"""Whether a page tells who a person is by their birth date: the one rule every document a reader opens is held to."""

from __future__ import annotations

import re
from collections.abc import Iterator

from . import personal

DASH = "‐‑–—―−－~-"
# The figures of a birth date set before its words, as letters over them are told apart in some files.
BORN_APART = re.compile(r"(?:19|20)\d\d\s+\d\d?\s+\d\d?\s*[^\n\d]{0,20}년\s*월\s*일\s*생")
WEIGHTS = (1, 2) * 6
WEIGHTS_OF_A_PERSON = (2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5)
KINDS_OF_A_COMPANY = ("11", "12", "13", "14", "15", "21", "22", "31")
# What is asked of a page is whether a birth date may stand beside a person, not in which words, so any day's shape counts.
# Not inside a longer number, and not a year cut short ('99), which no birth date is.
_START = rf"(?<![\dA-Za-z'‘’`´])(?<![\dA-Za-z][.,/{DASH}])"
WRITTEN = re.compile(
    _START + rf"(19[2-9]\d|20[01]\d|\d\d)\s?[.,/년{DASH}]\s?(\d\d?)\s?[.,/월{DASH}]\s?(\d\d?)"
    rf"(?!\d|%|\s?[./{DASH}]\s?\d|\s?일?\s?(?:부터|까지))"
)
SIX = re.compile(_START + rf"(\d\d)\s?(\d\d)\s?(\d\d)(?![\dA-Za-z]|[.,]\d)(?:\s?[{DASH}]\s?(\d*))?")


BIRTH = re.compile(personal.spaced(personal.DATA["labels"]))
WHOLE = re.compile(personal.DATA["whole"]["shape"])


def of_company(first: str, rest: str) -> bool:
    """A company's registration number has the shape of a person's. Where a person's says the year it says which registry
    office gave it, 11 to 28, and where the day what kind of company it is. Its last digit checks the others; masked, only
    the kind nearly every company is, 11, is taken for one."""
    if not "11" <= first[:2] <= "28":
        return False
    if len(rest) == 7 and rest.isdigit():
        digits = [int(digit) for digit in first + rest]
        check = (10 - sum(digit * weight for digit, weight in zip(digits[:12], WEIGHTS, strict=True)) % 10) % 10
        return first[4:] in KINDS_OF_A_COMPANY and (rest[0] in "09" or check == digits[12])
    return rest[0] in "1256" and first[4:] == "11"


def named(text: str) -> bool:
    """A resident number, masked or whole, or a birth date: a register prints it beside the name and the home."""
    for what, _, piece in personal.found(text):
        if what == "born":
            return True
        if what == "resident":
            # The letter before it may be one that masks a name.
            number = re.sub(rf"^[^0-9]+|[^0-9{personal.DATA['mask']}]", "", piece)
            if _is_day(number[2:4], number[4:6]) and not of_company(number[:6], number[6:13]):
                return True
    # Where a page speaks of birth dates, any day's shape may be one.
    return BORN_APART.search(text) is not None or BIRTH.search(text) is not None and any(list(_days(line)) for line in text.split("\n"))


def whole(text: str, seen: bool = False) -> bool:
    """A resident number that shows all its digits. Of a page `seen` by a machine a digit may be read wrong, so there the
    registry office and the kind tell a company's, unless the last digit checks the rest as a person's does."""
    for number in WHOLE.finditer(personal.folded(text)):
        digits = personal.digits(number[0])
        first, rest = digits[:6], digits[6:]
        if len(rest) != 7:
            continue
        checks = (11 - sum(int(digit) * weight for digit, weight in zip(digits[:12], WEIGHTS_OF_A_PERSON, strict=True)) % 11) % 10 == int(digits[12])
        # Without a hyphen a code may be as long.
        if not checks and not re.search("[~-]", number[0]):
            continue
        # A mask's seven stars are read as one digit or two.
        masked = len(set(rest)) <= 2
        if seen and not checks and (masked or ("11" <= first[:2] <= "28" and first[4:] in KINDS_OF_A_COMPANY)):
            continue
        if not of_company(first, rest):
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
