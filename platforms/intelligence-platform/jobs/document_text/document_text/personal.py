"""Where a text says a person's number, as the contract every platform's hiding reads tells it: the same text has the same
numbers in the auction documents and in a member's papers."""

from __future__ import annotations

import json
import re
from collections.abc import Iterator
from pathlib import Path

DATA = json.loads((Path(__file__).resolve().parents[4] / "foundation-platform" / "config" / "personal-data.contract.json").read_text(encoding="utf-8"))
_FOLD = str.maketrans(DATA["fold"]["from"], DATA["fold"]["to"])


def _compiled(shape: str) -> re.Pattern[str]:
    # The other two end a text at `$`; Python's stands before a last newline too.
    return re.compile(shape.replace("{mask}", DATA["mask"]).replace("{called}", "|".join(DATA["called"])).replace("$", r"\Z"))


_NUMBERS = _compiled("|".join(f"(?P<{number['name']}_{at}>{number['shape']})" for at, number in enumerate(DATA["numbers"])))
_LONG = _compiled(DATA["long"]["shape"])
_KEPT = _compiled("|".join(kept["shape"] for kept in DATA["long"]["kept"]))
NEVER = _compiled(DATA["long"]["never"])


def spaced(words: list[str]) -> str:
    """Any of `words`, its letters set apart or not."""
    return "|".join(r"\s*".join(word) for word in words)


def folded(text: str) -> str:
    """`text` in one way of writing, each letter where it was."""
    return text.translate(_FOLD)


def digits(piece: str) -> str:
    return re.sub("[^0-9]", "", piece)


def found(text: str) -> Iterator[tuple[str, int, str]]:
    """What each number in `text` is of a person's, where it starts and how it reads folded, with the letter on each side
    of it; `long` when no one has thought of its shape."""
    text = folded(text)
    for _ in range(2):
        for number in _NUMBERS.finditer(text):
            yield str(number.lastgroup).partition("_")[0], number.start(), number[0]
        text = _NUMBERS.sub(lambda number: re.sub("[0-9]", "○", number[0]), text)
    for number in _LONG.finditer(text):
        if not _KEPT.fullmatch(number[0]) or NEVER.search(number[0]):
            yield "long", number.start(), number[0]
