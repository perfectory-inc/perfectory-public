"""Whether a page says who lives at an address since when: a household register (전입세대확인서), or what an appraiser copied from one.

A name the paper itself hides (홍**) tells no one, and so does an address no household is registered at.
"""

from __future__ import annotations

import re

DAY = r"(?:19|20)\d\d\s?[.\-/년]\s*\d{1,2}\s?[.\-/월]\s*\d{1,2}\s?[.일]?"
MASKS = "*＊⚹※○◯〇●OoX"
WHO = rf"(?<![가-힣])(?:세대주\s?|동거인\s?)?(?P<who>[가-힣](?:\s?[가-힣]){{1,3}})(?![가-힣]|\s?[{MASKS}])"
ROW = re.compile(rf"{WHO}[^\d가-힣]{{0,6}}(?:[가-힣]{{1,5}}[^\d가-힣]{{0,6}})?{DAY}[^\d가-힣]{{0,6}}(?:거주|말소|재외국민|외국인|미상|직권)")
SENTENCE = re.compile(rf"세대주\s?(?:성명)?\s?[:：]\s?{WHO}\s?(?:\([^)]*\))?[^\d가-힣]{{0,6}}전\s?입\s?일")
NOT_A_NAME = re.compile(r"세대|동거|전입|소유|거주|성명|않음|없음|확인|열람|발급|일자|등록|미상|주민|센터|기준|시점")
# A register whose rows were read in no order we know: withheld unless the page hides the names or says there is no one.
HEADS = re.compile(r"전입일|최초전입"), re.compile(r"세대주|성명")
NO_ONE = re.compile(rf"[가-힣][{MASKS}]|\*\*|○○|존재하지|해당사항없|별도없|세대주?[가는]?없|미존재")


def names_a_resident(text: str) -> bool:
    text = re.sub(r"[ \t]+", " ", text.replace("\ufffe", ""))
    packed = re.sub(r"\s", "", text)
    if "전입" not in packed:
        return False
    if any(not NOT_A_NAME.search(re.sub(r"\s", "", found["who"])) for line in (ROW, SENTENCE) for found in line.finditer(text)):
        return True
    return all(head.search(packed) for head in HEADS) and not NO_ONE.search(packed)
