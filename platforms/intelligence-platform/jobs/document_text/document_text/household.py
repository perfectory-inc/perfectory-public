"""Whether a page says who lives at an address since when: a household register (전입세대확인서), or what an appraiser copied from one.

A name the paper itself hides (홍**) tells no one, and so does an address no household is registered at. Either is said of one
row, never of its page: another row may name someone, and a scan's check box (표시됨 □) is read as a mask's circle.
"""

from __future__ import annotations

import re
from collections.abc import Iterator

DAY = r"(?:19|20)\d\d\s?[.\-/년]\s*\d{1,2}\s?[.\-/월]\s*\d{1,2}\s?[.일]?"
GAP = r"[^\d가-힣*＊]{0,6}"
FAMILY_NAME = "가감강경계고공곽교구국권금기길김나남노단당도동두라류마맹명모목문민박반방배백범변복봉부빈사서석선설성소손송승신심안양어엄여연염예오옥온왕용우원위유육윤은음이인임장전정제조종주지진차창채천최추탁태편평표피하한함허현형호홍화황"
# Three letters: words of two or four before a day are seldom a name, and a labelled one is read by SENTENCE.
WHO = rf"(?<![가-힣])(?:세대주\s?|동거인\s?)?(?P<who>[{FAMILY_NAME}]\s?[가-힣]\s?[가-힣])(?:님|씨|이|가)?(?![가-힣*＊○])"
MOVED_IN = rf"(?:(?:최초|주민등록)?\s?전\s?입(?:\s?신\s?고)?\s?(?:일\s?자?|자)?{GAP})?"
NAMED = re.compile(rf"{WHO}{GAP}(?:(?:세대주|소유자|임차인|거주자|미상){GAP}){{0,2}}{MOVED_IN}{DAY}")
SENTENCE = re.compile(rf"세대주\s?(?:성명)?\s?[:：]\s?(?P<who>[가-힣](?:\s?[가-힣]){{1,3}})(?![가-힣]|\s?[*＊○])\s?(?:\([^)]*\))?{GAP}전\s?입\s?일")
# A row whose name was not read: someone's, unless what stands before its day hides it.
ROW = re.compile(rf"{DAY}{GAP}(?:{DAY}{GAP})?(?:거주자|거주불명|말소|재외국민|직권)")
HIDDEN = re.compile(r"[*＊⚹※○◯〇●×]|[가-힣][Oo0X]{1,2}|[Oo]{2}|(?<![가-힣])[가-힣]\s*\(?\s*$")
NEAR = re.compile(r"전\s?입\s?세\s?대|세\s?대\s?주|전\s?입\s?일|최\s?초\s?전\s?입")
# The stamp at a register's foot, whose day is the day it was issued.
STAMP = re.compile(r"수입증지|발행|인영|확인할 수 없")
NOT_A_NAME = re.compile(r"세대|동거|전입|소유|거주|성명|않음|없음|확인|열람|발급|일자|등록|미상|주민|센터|기준|시점|최초|서식|현황|기간|현재|기타|조사|신고|신청|신탁|설정|사용|승인|작성|호로서|서류|발행|이하")
# A register whose rows were read in no order we know: withheld unless the page hides its names or says there is no one.
HEADS = re.compile(r"전입일|최초전입"), re.compile(r"세대주|성명")
NO_ONE = re.compile(r"[가-힣]\*|\*\*|○○|[가-힣]OO|존재하지|세대주가.{0,8}않음|해당사항없|별도없|세대주?[가는]?없|미존재")


def names_a_resident(text: str) -> bool:
    text = re.sub(r"[ \t]+", " ", text.replace("\ufffe", ""))
    packed = re.sub(r"\s", "", text)
    if "전입" not in packed:
        return False
    if any(_rows(text)):
        return True
    return all(head.search(packed) for head in HEADS) and not NO_ONE.search(packed)


def _rows(text: str) -> Iterator[bool]:
    for found in (*SENTENCE.finditer(text), *NAMED.finditer(text)):
        before = text[max(0, found.start() - 250) : found.end()]
        name = re.sub(r"\s", "", found["who"])
        yield bool(NEAR.search(before)) and not NOT_A_NAME.search(name) and not STAMP.search(before[-120:])
    for found in ROW.finditer(text):
        yield not HIDDEN.search(text[max(0, found.start() - 16) : found.start()])
