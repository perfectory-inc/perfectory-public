"""Whether a page names a person, as a second reader sees it beside the rules: a small model that marks the names in Korean
text (korean-pii-e5-base, MIT).

A page it closes no one looks at again, so it says too much rather than too little (2026-12-31):
- a page of a sale's paper with a name on it (`names_someone`): of 900 pages of appraisals known to name no one it closes
  73, and with the rules 787 of 800 made-up pages that name who rents or uses a place;
- a page of a notice that lists people (`lists_people`): of 2,553 excerpts known to list no one it closes 77, and with the
  rules 378 of 400 made-up lists.
"""

from __future__ import annotations

import functools
import re
from collections.abc import Callable, Iterable
from pathlib import Path

# The image's own copy (`Dockerfile`): the model, in whole numbers, and its table of words.
MODEL = Path("/opt/intelligence/models/korean-pii-e5")
# The model reads this many pieces of a word at once, and each stretch again with the end of the one before.
STRETCH, AGAIN = 256, 48
PAD = 1
# How sure it has to be: what it finds at all it is mostly surer of than this, and a lower bar closes more pages that name no
# one and finds no more names.
SURE = 0.7
# An appraiser signs what they wrote.
_OFFICE = r"(?:감정평가사|평가사|심사자|심사역|지사장|사무소장)"
# A notice names who develops a complex, each company with its head, and that is told everyone: the names on a line that says
# so and in the table under it, up to a line that heads a list of others. Who owns or uses a place is never one of them.
_COMPANY, _HEAD = "(?:회사|법인|업체|기업|시행자|상호)", "대표(?!전화|번호|연락처|지번|필지|토지|적)"
_HEADS = re.compile(f"대표(?:이사|자)|{_COMPANY}.*{_HEAD}|{_HEAD}.*{_COMPANY}")
_PARTIES = re.compile("소유자|공유자|권리자|점유자|대상자|보상")
_OTHERS = re.compile("성명|이름|지번|소재지")
# What a notice is full of and the model takes for names: a city, a county, their heads and their notices, and a company.
_NO_PERSON = re.compile(r"(?:시|군|시장|군수|[시군]고시?|일원)$|주식회사|건설|산업|정밀")
# Two names are a list; one may be the mayor's.
A_LIST = 2


def names_someone(text: str) -> bool:
    return bool(names(text))


def lists_people(text: str, least: int = A_LIST) -> bool:
    found = {name for name in names(text) if not _NO_PERSON.search(name) and not _heads_a_company(name, text)}
    # A word the model reads twice, once with what stands beside it, is one.
    apart = [name for name in found if not any(name != other and name in other for other in found)]
    return len(apart) >= least


def _heads_a_company(name: str, text: str) -> bool:
    """Whether every line the name stands on is told of the heads of companies."""
    is_of_heads, said = False, []
    for line in text.splitlines():
        line = re.sub(r"\s+", "", line)
        if _PARTIES.search(line):
            is_of_heads = False
        elif _HEADS.search(line):
            is_of_heads = True
        elif _OTHERS.search(line):
            is_of_heads = False
        if name in line:
            said.append(is_of_heads)
    return bool(said) and all(said)


def names(text: str) -> set[str]:
    if not text.strip():
        return set()
    return {re.sub(r"\s+", "", word) for word, sure in _reader()(text) if sure >= SURE and is_a_person(word, text)}


def is_a_person(word: str, text: str) -> bool:
    """Whether what the model calls a person is a word, and stands somewhere on the page without an office beside it."""
    name, lines = re.sub(r"\s+", "", word), re.sub(r"[^\S\n]+", "", text)
    if not re.search("[가-힣A-Za-z]{2}", name):
        return False
    signer = re.escape(name)
    # On another line it is theirs only where a form has the office alone over the name alone.
    form = rf"^{_OFFICE}[:()]*\n+{signer}(?:\(?인\)?)?$"
    return name not in lines or name in re.sub(rf"{form}|{_OFFICE}[:()]*{signer}|{signer}(?:씨|님)?{_OFFICE}", " ", lines, flags=re.MULTILINE)


def words(text: str, pieces: Iterable[tuple[tuple[int, int], float]], least: float = 0.02) -> list[tuple[str, float]]:
    """The stretches of `text` whose pieces may each be part of a name, with how sure the surest of them is."""
    found: list[tuple[int, int, float]] = []
    is_going_on = False
    for (start, end), sure in pieces:
        may_be = sure >= least and start < end
        # The name on the next line of a table is another's.
        if may_be and is_going_on and "\n" not in text[found[-1][1] - 1 : start + 1]:
            first, _, surest = found[-1]
            found[-1] = (first, end, max(surest, sure))
        elif may_be:
            found.append((start, end, sure))
        is_going_on = may_be
    return [(word, sure) for start, end, sure in found if (word := text[start:end].strip())]


@functools.cache
def _reader() -> Callable[[str], list[tuple[str, float]]]:
    import json

    import numpy  # the image's; unit tests never reach here
    import onnxruntime
    from tokenizers import Tokenizer

    options = onnxruntime.SessionOptions()
    options.intra_op_num_threads = 1  # a file is read by a process of its own, one for each core
    model = onnxruntime.InferenceSession(MODEL / "model.onnx", options, providers=["CPUExecutionProvider"])
    of_a_person = [int(at) for at, label in json.loads((MODEL / "config.json").read_text(encoding="utf-8"))["id2label"].items() if label.endswith("private_person")]
    tokenizer = Tokenizer.from_file(str(MODEL / "tokenizer.json"))
    tokenizer.enable_truncation(STRETCH, stride=AGAIN)
    tokenizer.enable_padding(pad_id=PAD, pad_token="<pad>")

    def read(text: str) -> list[tuple[str, float]]:
        first = tokenizer.encode(text)
        found: list[tuple[str, float]] = []
        for stretch in (first, *first.overflowing):
            asked = {"input_ids": numpy.array([stretch.ids]), "attention_mask": numpy.array([stretch.attention_mask])}
            (logits,) = model.run(None, asked)[0]
            shares = numpy.exp(logits - logits.max(-1, keepdims=True))
            sures = shares[:, of_a_person].sum(-1) / shares.sum(-1)
            found += words(text, zip(stretch.offsets, sures.tolist(), strict=True))
        return found

    return read
