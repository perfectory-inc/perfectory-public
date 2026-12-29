"""What each page of a sale's paper is, by its title: one an appraiser writes, one an office tells everyone, a blank form, or a
page not known, which is no answer about it.

A debtor's papers, a tenant's contract and a household's register are bound in with both, and a scan of one may stand
between two pages of a notice.
"""

from __future__ import annotations

import re

# A title stands within this many letters of the page's head.
HEAD = 160
# What makes a page known stands nearer: further down, a page of another paper speaks of the same things.
AT_THE_HEAD = 80
APPRAISER, NOTICE = "appraiser", "notice"
# The title of a paper bound in is a line of its own among the first; in a sentence its name is only spoken of.
FIRST_LINES = 3
PLAN = r"지적도|지적개황도|지적및건물|개황도|배치도|구조도|이용상태도|평면도|현황도"
MAP = r"위치도|위치및주위환경도"
PHOTOGRAPHS = r"사진용지|현장사진|현황사진|전경사진|사진대지"
# What an appraiser heads a page of their own with, or goes on with at the head of the next.
TITLES = re.compile(
    r"명세표|요항표|평가표|평가개요|대상물건의?개요|산출근거|산출내역|산출과정|결정의?견|결정에관한의견|평가의견|기준시점|비교방식|공시지가기준|표준지공시지가|비교표준지|표준지의?선정"
    r"|거래사례|평가사례|평가전례|시점수정|개별요인|지역요인|그밖의요인|기타요인|원가법|재조달원가|적산가액|비준가액|시산가액|감정평가액|감정평가방[법식]|감정평가에관한|그밖의사항"
    r"|위치및부근|기타참고사항|입지조건|지리적위치|감정평가의?목적|감정평가내용|업무에협조|항공사진|광역도|이용계획|" + PLAN + "|" + MAP
)
OPINIONS = re.compile(rf"감정평가서|{TITLES.pattern}|{PHOTOGRAPHS}")
# What a sale's office tells everyone who may bid, and the forms it hands out.
NOTICES = re.compile(
    r"공[매고]공고|공매|입찰|온비드|매각|공고문|준수규칙|유의사항|특수조건|일반조건|특약사항|안내문|매매계약서|이행각서|서약서|동의서|위임장|[1-9]회차[2-9]회차|서식기준일|시행지침|지구단위계획"
)
ANOTHERS = re.compile(
    r"[^\n]{0,16}(?:등기사항|등기부|전입세대|임대차계약|임대차현황|임대차정보|임대차내역|대장|사업자등록|인감증명|주민등록|가족관계|세금계산서|영수증|청구서|납세증명|신분증|운전면허|통장|판결|결정문)[^\n]{0,16}"
)
# What stands on every page of a register.
REGISTERS = re.compile(r"순위번호|등기목적|고유번호|열람용|열람일시|발급확인번호|문서확인번호")
# A form is blank: one with a name before its seal is someone's.
SIGNED = re.compile(
    r"(?:성\s*명|이름|매수인|매도인|위임인|수임인|대리인|신청인|동의인|입찰자|낙찰자|임차인|임대인|본인|[갑을])[\s:：()（）\"'“”]*(?!대\s?리\s?인|위\s?임\s?인|신\s?청\s?인|법\s?인\s?명|또\s?는|기\s?명|자\s?필)[가-힣]\s?[가-힣]\s?[가-힣]\s*[(（\[]?\s*(?:인|印|서명|날인|직인)(?![가-힣])"
)


def solid(text: str) -> str:
    """The letters alone: the forms space their titles and labels out."""
    return re.sub(r"[\s\0·‧ㆍ․.,:：()（）\[\]【】〔〕<>《》_\-–—=|]+", "", text)


def is_a_drawing(text: str) -> bool:
    head = solid(text)[:HEAD]
    # An opinion or a table has a small map in it beside photographs.
    return re.search(PLAN + "|" + MAP, head) is not None and re.search("의견|요항표|명세표|사진", head) is None


def is_photographs(text: str) -> bool:
    return re.search(PHOTOGRAPHS, solid(text)[:HEAD]) is not None


def _first_lines(text: str) -> list[str]:
    return [line for line in map(solid, text.split("\n")) if line][:FIRST_LINES]


def kinds(texts: list[str]) -> list[str | None]:
    """The kind of each page of a paper, none for a page not known. A notice and a form go on over pages with no title of
    their own, up to a page that has another or no word at all."""
    answers: list[str | None] = []
    before = None
    for text in texts:
        head = solid(text)[:AT_THE_HEAD]
        if OPINIONS.search(head):
            kind = APPRAISER
        elif not re.search(r"[가-힣]{2}", head) or REGISTERS.search(head) or any(
            ANOTHERS.fullmatch(line) for line in _first_lines(text)
        ):
            kind = None
        elif NOTICES.search(head) or before == NOTICE:
            kind = NOTICE
        else:
            kind = None
        answers.append(None if SIGNED.search(text) else kind)
        before = kind
    return answers
