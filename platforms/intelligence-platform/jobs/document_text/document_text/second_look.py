"""Whether a page tells how someone lives, as a second reader sees it beside the rules: a small model that marks the names in
Korean text (korean-pii-e5-base, MIT).

A name alone may be shown: the office that holds the sale or makes the complex publishes it. What closes a page is a name on
it together with what the person pays for the place, their home or their family. A page it closes no one looks at again.
"""

from __future__ import annotations

import functools
import re
from collections.abc import Callable, Iterable
from pathlib import Path

from .person import ALMOST_A_NAME, in_a_register, is_a_company, is_a_place, lists_homes_of_the_half_named, lives_at, lives_beside_land, may_have_an_address, may_be_called

# The image's own copy (`Dockerfile`): the model, in whole numbers, and its table of words.
MODEL = Path("/opt/intelligence/models/korean-pii-e5")
# The model reads this many pieces of a word at once, and each stretch again with the end of the one before.
STRETCH, AGAIN = 256, 48
PAD = 1
# How sure it has to be of a word that a Korean name may be, and of any other: a foreigner's, or no name at all.
SURE, SURE_OF_ANY = 0.5, 0.95
# An appraiser signs what they wrote.
_OFFICE = r"(?:감정평가사|평가사|심사자|심사역|지사장|사무소장)"
# A notice is answered for by those who hold the sale or the matter, and says so beside their names.
_BEFORE = r"(?:담당|주무관|행정관|관재인|변호사|법무사|예금주|중개사|시장|군수|도지사|청장)[^\d]{0,8}"
_AFTER = r"[^가-힣\d]{0,2}(?:주무관|행정관|사무관|과장|(?<!주)차장|팀장|계장|주임|대리(?!인)|변호사|법무사)"
# A notice names who develops a complex, each company with its head, and that is told everyone: the names on a line that says
# so and in the table under it, up to a line that heads a list of others. Who owns or uses a place is never one of them.
_COMPANY, _HEAD = r"(?:회사|법인|업체|기업|시행자|상호|㈜|\(주\))", "대표(?!전화|번호|연락처|지번|필지|토지|적)"
_HEADS = re.compile(f"대표(?:이사|자)|{_COMPANY}.*{_HEAD}|{_HEAD}.*{_COMPANY}")
_PARTIES = re.compile("소유자|공유자|권리자|점유자|대상자|보상|임차인|임차자|세입자")
_OTHERS = re.compile("성명|이름|지번|소재지")
# What a page is full of and the model takes for names: a city, a county and their notices, and a company.
_NO_PERSON = re.compile(r"(?:시|군|시장|군수|[시군]고시?|일원)$|주식회사|건설|산업|정밀|^(?:경상남도?|유수지|임야|주소|변경)$")
# What someone pays for a place. A bid puts down a 보증금 too, so a notice has to say whose it is.
_LEASED = "월세|전세(?:금|권)|임차(?:인|자|권|금)"
_RENTS = re.compile(f"보증금|차임|{_LEASED}")
# Every appraisal weighs what places like it are let for; one that is let says for how much.
_LET_FOR = re.compile(r"월\s*임대료|임대료\s*(?:\((?:원|월)|(?:금|월|:)?\s*\d|[^\n가-힣]*\n[^\n]*\d,\d{3})")
# A table of tenants that goes on from the page before has no word for it: a unit, a name, a deposit and a smaller rent.
_SUM = re.compile(r"(?<![\d,])\d{1,3}(?:,\d{3})*,000(?![\d,])")
_UNIT = re.compile(r"\d\s*[호층]|\d[ \t]|[가-하A-Z]동|층|옥탑|지하|전부|일부")
# A table of rents that has a column for who pays them: each of its rows is someone's, whom the model may not know for a name.
_WHO_PAYS = re.compile("임차인|임차자|점유자|세입자|입주자|성명")
_WORDS_OF_A_ROW = re.compile(r"제?\s*\d+\s*[호층동]|(?<![가-힣])[가-하]동|지층|옥탑|전부|일부|공실|미상|없음|[합소]?계(?![가-힣])|[^가-힣A-Za-z\s]")
_RENTS_IN_A_NOTICE = re.compile(f"(?:임대|임차|전세)[가-힣]{{0,6}}보증금|차임(?!금)|{_LEASED}")
_FAMILY = re.compile("배우자|(?<!다)세대주(?!택)|동거인|상속인|자녀|부친|모친|장남(?![동서]?측|[동서])|장녀|차남|차녀|(?<![받모돌담])아들|남편|아내|가족관계")
# "김철수의 처 이영희": what the one is to the other stands between two names.
_OF_ANOTHER = re.compile(r"(?<!문)의[ \t]+(?:자|처|모|부)[ \t]+[가-힣]{2,4}")
# Who lives at the place has their home there.
_LIVES = re.compile("전입(?!니|시|주(?!소|민))|(?<!주)거주(?!환경|된|여건|지역|부속|용|성|편의|밀도|인구|자의직업|수준|택|무)")


def tells_of_a_life(text: str, is_told_everyone: bool = False) -> bool:
    """Whether a page names a person and what they pay for the place, their home or their family."""
    # What stands beside a tenant's name in a sale's papers is the sold place's own address.
    if in_a_register(text) or _is_let_to_one_unknown(text) or is_told_everyone and lists_homes_of_the_half_named(text):
        return True
    said = re.sub(r"[^가-힣]", "", text)
    rents = _RENTS_IN_A_NOTICE if is_told_everyone else _RENTS
    is_of_a_life = any(words.search(said) for words in (rents, _FAMILY, _LIVES)) or any(words.search(text) for words in (_LET_FOR, _OF_ANOTHER))
    pays = [] if is_told_everyone else [re.sub(r"\s", "", line) for line in text.splitlines() if _is_a_tenants_row(line)]
    if is_of_a_life and ALMOST_A_NAME.search(text):
        return True
    if not is_of_a_life and not pays and not may_have_an_address(text):
        return False
    people = {
        name
        for name in names(text)
        if not _NO_PERSON.search(name) and not (is_told_everyone and (_heads_a_company(name, text) or _is_in_charge(name, text)))
    }
    return bool(people) and (is_of_a_life or any(name in line for name in people for line in pays) or lives_at(people, text) or is_told_everyone and lives_beside_land(people, text))


def _is_a_tenants_row(line: str) -> bool:
    sums = _SUM.findall(line)
    return len(sums) > 1 and len(sums[0]) > len(sums[1]) and _UNIT.search(line[: line.index(sums[0])]) is not None


def _is_let_to_one_unknown(text: str) -> bool:
    """Whether a row of a table of tenants says someone who is not a company in so many words."""
    is_of_tenants, before = False, ""
    for line in text.splitlines():
        said = re.sub(r"\s", "", line)
        if not _SUM.search(line):
            # The head of a table may be of two lines.
            is_of_tenants = is_of_tenants or all(words.search(before + said) for words in (_WHO_PAYS, _RENTS)) and "니다" not in said
            before = said
        elif is_of_tenants and re.search(r"[가-힣A-Za-z]{2}", _WORDS_OF_A_ROW.sub(" ", line)) and not is_a_company(said):
            return True
    return False


def _is_in_charge(name: str, text: str) -> bool:
    said = [line for line in (re.sub(r"\s+", "", line) for line in text.splitlines()) if name in line]
    beside = re.compile(rf"{_BEFORE}{re.escape(name)}|{re.escape(name)}{_AFTER}")
    return bool(said) and all(beside.search(line) and not _PARTIES.search(line) for line in said)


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
    return {re.sub(r"\s+", "", word) for word, sure in _reader()(text) if sure >= (SURE if may_be_called(word) else SURE_OF_ANY) and is_a_person(word, text)}


def is_a_person(word: str, text: str) -> bool:
    """Whether what the model calls a person is a word, and stands somewhere on the page without an office beside it."""
    name, lines = re.sub(r"\s+", "", word), re.sub(r"[^\S\n]+", "", text)
    if not re.search("[가-힣A-Za-z]{2}", name) or is_a_place(name, text):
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
    import os

    os.environ["ORT_DISABLE_TELEMETRY"] = "1"  # it reads this as it is loaded, and otherwise sends its maker what it runs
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
