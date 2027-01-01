"""The pages of a notice that a reader opens, cut out as a small PDF of their own: the notice itself stays private.

A page that tells a person's birth date, or names one with their home, their family or what they pay for a place, is not cut
out: `tells`. A name alone does not keep a page back: the notice itself says who develops a complex and whose the land is.
"""

from __future__ import annotations

import re
from collections.abc import Iterator
from pathlib import Path
from typing import TYPE_CHECKING

from . import person, personal
from .second_look import People, tells_of_a_life

if TYPE_CHECKING:
    from .reading import Reading

# A gazette's next notice may be a table of people by the year they were born in, the day masked.
BORN = re.compile(rf"{personal.spaced(personal.DATA['labels'])}|(?:19|20)\d\d\s?[.\-]\s?\*")


def tells(text: str, people: People, is_drawn: bool = False) -> bool:
    """What is read off a drawn page is not read surely enough to find a name in: a list with a column of homes is enough."""
    return BORN.search(text) is not None or person.named(text) or tells_of_a_life(text, people, True) or is_drawn and person.lists_homes(text)


def kept(reading: Reading, pages: list[int]) -> Iterator[tuple[int, bool]]:
    """Each of `pages`, and whether it may be shown. It is read as it is drawn too: letters a file draws as lines, as a
    word processor does its bold ones, are not in its text."""
    for page in pages:
        yield page, not (tells(reading.texts()[page - 1], reading.people) or tells(reading.scan(page), reading.people, is_drawn=True))


def lines(text: str) -> list[str]:
    return [line for line in (re.sub(r"\s|\0", "", line) for line in text.split("\n")) if line]


def of_table(texts: list[str], first: int, last_area_m2: float) -> int:
    """The last page of the table that starts on page `first`: the next one when its last row is printed there."""
    figures = [f"{last_area_m2:,.{digits}f}" for digits in (4, 3, 2, 1, 0)]

    def prints(page: int) -> bool:
        words = "".join(lines(texts[page - 1]))
        return any(figure in words for figure in figures)

    return first + 1 if first < len(texts) and not prints(first) and prints(first + 1) else first


def excerpt(reading: Reading, first: int, last: int, folder: Path) -> dict | None:
    """Pages `first` to `last`, up to the first one withheld."""
    shown = next((page - 1 for page, may in kept(reading, list(range(first, last + 1))) if not may), last)
    cut = reading.cut(list(range(first, shown + 1)), folder) if shown >= first else None
    return {"sha256": cut["sha256"], "first_page": first, "last_page": shown} if cut else None


def excerpt_of(reading: Reading, pages: list[int], folder: Path) -> dict | None:
    """Those of `pages` that are not withheld."""
    shown = [page for page, may in kept(reading, pages) if may]
    cut = reading.cut(shown, folder) if shown else None
    return {"sha256": cut["sha256"], "first_page": shown[0], "last_page": shown[-1], "pages": shown} if cut else None
