"""The pages of an appraisal that a screen may open: those known to be the appraiser's own and to name no person.

The debtor's papers are bound in with it, before its body as well as after it, so a page is not shown until it is
recognised: by the title at its head, with no word of a certificate, a household or a tenant on it. The valuation table
names the owner: it is left out, and with it every page that says the same name. Where that name could not be read,
nothing of the appraisal is shown. What is known of a page is what its text says, so a page on which letters stand that
its text does not say, drawn as lines or as a small picture, is left out as well.
"""

from __future__ import annotations

import contextlib
import ctypes
import json
import re
import tempfile
import unicodedata
from pathlib import Path

from .extract import draw_page, pdf_page_words, read_image
from .household import names_a_resident
from .person import beside_a_name, named

# A title stands within this many letters of the page's head.
HEAD = 160
# The valuation table is among the first pages.
FRONT = 8
PLAN = r"지적도|지적개황도|지적및건물|개황도|배치도|구조도|이용상태도|평면도|현황도"
MAP = r"위치도|위치및주위환경도"
# A cover or a letter of submission is headed by none of these: it is where the owner's or the debtor's name stands, and
# the value, the firm and the date on it are shown elsewhere.
TITLES = re.compile(
    r"명세표|산출근거|결정의견|감정평가개요|평가개요|감정평가액의?결정|기준시점결정|비교방식|거래사례비교|공시지가기준|원가법|감정평가방법|요항표|"
    + PLAN
    + "|"
    + MAP
)
# The share of a page its pictures may cover (a photograph comes in strips as well as whole). A photograph shows what stood there that day, the name on a shop's
# sign or on a parcel at the door; of a scan the text is a reading with errors; a plan drawn as a picture may name who
# owns a share or who rents. A map is a picture and nothing else (of 700 appraisals the scans are over 0.85 and the maps
# under it).
A_LITTLE = 0.02
MOST_OF_A_MAP = 0.85
# A valuation table is read for its owner although a firm's mark is on it, but not from a scan.
MOST_OF_THE_TABLE = 0.5
# What a certificate, a contract, a survey or a sheet of photographs bound in with it is headed by.
PAPERS = re.compile(
    r"현황조사서|등기사항|등기부|표제부|갑구|을구|고유번호|건축물대장|토지대장|임야대장|공유지연명부|대지권등록부|토지이용계획확인|계약서|확인서|사실확인|신분증|자격증|등록증"
    r"|사업자등록|인감증명|위임장|수수료|청구서|영수증|세금계산서|입금|계좌|회보|귀하|허가증|허가서|신고필|필증|판결문|결정문|통장"
    r"|사진용지|현장사진|현황사진|전경사진|사진대지"
)
# A word of a person's affairs, wherever it is on the page.
AFFAIRS = re.compile(
    r"체납|압류일자|점유관계|점유자|거주자|전입|(?<![다구])세대주(?!택)|동거인|임차인|임차권자|세입자|임대(?:차(?:계약|내용|확인|현황|정보)|내역|현황|개황)|상속인|생년월일|주민(?:등록)?번호"
    r"|주민법인등록번호|법인등록번호|계좌번호|예금주|발급번호|문서확인번호|열람용|확정일자|권리내역|권리자|설정액"
    r"|조카|배우자|모친|부친|무상거주|무상으로|거주(?:하|중)|임차|임대중인|점유중|경작자|유치권"
    # The sheet of electronic signatures, and the officer of the court it is written to.
    r"|서명해쉬|서명시간|사법보좌관"
    # What a unit is let for, and an owner whose name is hidden in part.
    r"|보증금[약₩@,/만원\d]*월세|(?:보증금|월세|월임료|월차임)/?[약₩@]*\d|소유자[가는은인]?[가-힣]{1,3}[*＊○●]"
    r"|[가-힣][*＊○●]{1,2}['’\"”]?.?(?:씨|氏|님|지분|소유|공유)|(?:['‘\"“]|분의\d*)[가-힣]{1,3}[*＊○●]{1,2}|\d[가-힣]{2}[*＊○●]{1,2}\d{4}"
    # How its owner lives there, named or not.
    r"|(?:소유자|소유주|공유자|채무자).{0,20}(?:들러|왕래|살고|상주|체류|[이사]용하는)"
    # A cover that has another title on it too, and a table with a column for owners.
    r"|이감정평가서는감정평가의뢰목적|건명(?=.*의뢰인)|의뢰인(?=.*건명)|소유자(?:비고|성명|주소)"
)
# What a name is written with and which words in its shape are none: one table with the buildings' own names.
# The repo and the image lay the platforms out alike (platforms/ and /opt), so one path serves both.
_WORDS = json.loads(
    (
        Path(__file__).resolve().parents[4] / "foundation-platform" / "config" / "person-name-words.contract.json"
    ).read_text(encoding="utf-8")
)
SURNAMES = _WORDS["surnames"]
# The letters given names are made of.
GIVEN = _WORDS["given"]
_NAME = rf"[{SURNAMES}][가-힣]{{1,2}}"
# The table prints its label as `소 유 자` over `(대상업체명)`; the one it owes to beside it.
OWNER = re.compile(
    r"소유자또는대상업체명|소유자대상업체명|소유자|대상업체명|채무자|체납자"
)
# The labels of the column beside it and of the rows over and under it bound its cell.
BESIDE = re.compile(
    r"감정평가조건|평가조건|기준가치|감정평가목적|평가목적|제출처|기준시점|가격시점|조건|목적"
)
ROWS = re.compile(r"의뢰인|제출처|목록표시|물건목록|감정평가액|기타참고|목록")
# A case, a request or a date written with the owner, and the marks around them.
NUMBERED = re.compile(
    r"\d{4}\s*타\s*경\s*\d+|[\[(]?[가-힣]*세무서\s*\d[\dA-Z\s\-–—]*[\])]?|[\d.\-–—~\s]*\d[\dA-Z.\-–—~\s]*"
)
COMPANY = re.compile(
    r"주식|㈜|\(주\)|\(유\)|\(재\)|\(사\)|유한|법인|회사|신탁|은행|조합|금고|공사|공단|재단|학교|협회|교회|종중|문중|국유|재정부|경제부|본부|세무서|기금"
    r"|국\(|^국$|광역시|특별시|[시군구도]청$|캐피탈|저축|대부|건설|산업|개발|농협|수협|신협|투자|자산|유동화|홀딩스|엔지니어링|코리아"
)
PERSON = re.compile(r"[가-힣]{2,4}")
# One who owns a part, or a building on the lot, is named in a sentence: 소유자 홍길동, 홍길동 지분, `홍길동` 소유.
OWNS = re.compile(
    rf"(?:소유자|공유자|소유권자|채무자|채권자|지분권자|명의자|건물주)(?:는|가|인|의|:|：|\(|\s)*[\"“'‘(]?(?P<after>{_NAME})(?=[\s,.)\"”'’외과와의은는이가소씨]|$)"
    rf"|(?P<before>{_NAME})[\"”'’]?\s*(?:씨|님)?\s*(?:지분|소유|단독소유|공유)(?=[\s,.)의인으만])"
)
# What stands there most often and is no name; a rarer word costs its page.
NO_NAME = frozenset(
    "구분 공유 소유 신탁 지분 제시 인소유 도로 정대지 지로서 지분은 설과 지의 공용 은행 위치가 추정 지는 지분의 공부상 유자별 공동 선호도 은산업 임야 금고 용도로"
    " 지권 지상에 현황에 인공유 지만의 하되 제시된 사정은 전체 구좌 공매 명서상 모두 하여 제시한 용도 천시 명의는 성격 소유권 소유로 주택 부에 표시는 금고외 조합 지역"
    " 공사 현황 지목 하는 이며 도시설 지역의 주시 공부 지공유 지개발".split()
)
# A word in the shape of a whole name. One not known for an ordinary word costs its page, whatever it is said of.
WHOLE_NAME = re.compile(rf"(?<![가-힣])[{SURNAMES}]\s?[{GIVEN}]\s?[{GIVEN}](?![가-힣])")
# No name ends so. A name does end in 의, and in a sentence that is the particle far more often.
NOT_AN_END = "의" + _WORDS["not_an_end"]
ORDINARY_WORDS = frozenset(_WORDS["ordinary"])
# 동 and 리 end names as well: a place has a number or its district beside it.
AFTER_A_PLACE = re.compile(r"[\s,]*(?:산?\s*\d|산|일대|소재|외|주민|행정|내|지역|마을)")
BEFORE_A_PLACE = re.compile(r"[시군구읍면도]\s*$")


# What is drawn on most pages and names no person: the firm's mark and the page's own title.
MARKS = re.compile(
    r"[가-힣]*(?:감[정점절]평가|평가사|사무소|법인|투자자문|부동산중개)[가-힣]*"
    + r"|(?:내부|상세|세부|광역|항공|호별|토지|건물|구분건물|지적|및)*(?:감정평가서|"
    + TITLES.pattern
    + ")"
)
# The lines of a table and the hatching of a plan are read as these.
STROKES = re.compile(r"[에게네이기으그느어]+")
# A map's own picture is wider than this share of the page, each of its strips too; what is drawn beside it is not.
WIDE = 0.3


def solid(text: str) -> str:
    """The letters alone: the forms space their titles and labels out."""
    return re.sub(r"[\s\0·‧ㆍ․.,:：()（）\[\]【】〔〕<>《》_\-–—=|]+", "", text)


def is_the_appraisers(text: str, picture: float) -> bool:
    letters = solid(text)
    head = letters[:HEAD]
    return (
        picture <= (MOST_OF_A_MAP if is_map(text) else A_LITTLE)
        and TITLES.search(head) is not None
        and PAPERS.search(head) is None
        and AFFAIRS.search(letters) is None
        and not is_table(text)
        and not named(text)
        and not beside_a_name(text)
        and not names_a_resident(text)
    )


def is_map(text: str) -> bool:
    head = solid(text)[:HEAD]
    # An opinion or a table has a small map in it beside photographs.
    return (
        re.search(MAP, head) is not None
        and re.search(PLAN + "|의견|요항표|명세표|사진", head) is None
    )


def is_table(text: str) -> bool:
    letters = solid(text)
    return "감정평가표" in letters[:HEAD] or (
        "의뢰인" in letters and "제출처" in letters
    )


def people(cell: str) -> set[str] | None:
    """The persons an owner's cell names, none when it is a company's or empty; `None` when a part of it is neither."""
    if re.search(r"외\s*\d+\s*[인명]", cell):
        return None
    found = set()
    for part in re.split(r"[\n,，/;]", NUMBERED.sub("\n", cell)):
        part = re.sub(r"\s|\(?[망亡]\)|^망(?=[가-힣]{3}$)", "", part).strip("-–—:·.*[]")
        if len(part) < 2 or not re.search(r"[가-힣A-Za-z]", part):
            continue
        trustee = re.search(r"\(([가-힣]{3})\)$", part)
        if COMPANY.search(part):
            if trustee and not COMPANY.search(trustee[1]):
                found.add(trustee[1])
        elif PERSON.fullmatch(part.strip("()")):
            found.add(part.strip("()"))
        else:
            return None
    return found


def owner_cells(page) -> list[str]:
    """What the table prints beside each label of an owner, by where the letters stand."""
    letters = page.get_textpage()
    count = letters.count_chars()
    text = [letters.get_text_range(at, 1)[:1] for at in range(count)]
    at = [
        index for index, letter in enumerate(text) if letter.strip(" \r\n\t()（）[]:")
    ]
    line = "".join(text[index] for index in at)

    def boxes(words: re.Pattern[str]) -> list[tuple[float, float, float, float]]:
        found = []
        for word in words.finditer(line):
            left, bottom, right, top = zip(
                *(
                    letters.get_charbox(at[index])
                    for index in range(word.start(), word.end())
                ),
                strict=True,
            )
            found.append((min(left), min(bottom), max(right), max(top)))
        return found

    middle = page.get_width() / 2
    labels: list[tuple[float, float, float, float]] = []
    for label in sorted(
        (box for box in boxes(OWNER) if box[2] < middle), key=lambda box: -box[3]
    ):
        over = labels[-1] if labels else None
        if over and over[1] - label[3] < label[3] - label[1] + 4:
            labels[-1] = (
                min(over[0], label[0]),
                min(over[1], label[1]),
                max(over[2], label[2]),
                max(over[3], label[3]),
            )
        else:
            labels.append(label)
    rows = [box for box in boxes(ROWS) if box[2] < middle]
    cells = []
    for _, bottom, right, top in labels:
        ceiling = min([top + 6, *(row[1] for row in rows if row[1] >= top - 1)])
        floor = max([bottom - 6, *(row[3] for row in rows if row[3] <= bottom + 1)])
        beside = [
            box[0]
            for box in boxes(BESIDE)
            if box[0] > right + 20 and box[3] > floor - 8 and box[1] < ceiling + 8
        ]
        cells.append(
            letters.get_text_bounded(
                right + 2,
                floor,
                min(beside, default=page.get_width() * 0.62) - 1,
                ceiling,
            )
        )
    return cells


def pictures_on(page) -> list[tuple[float, float, float, float]]:
    """Where on the page its pictures are."""
    import pypdfium2.raw as pdfium  # pdfplumber's own dependency; unit tests never reach here

    width, height = page.get_size()
    boxes = []
    for picture in page.get_objects(filter=(pdfium.FPDF_PAGEOBJ_IMAGE,)):
        left, bottom, right, top = picture.get_bounds()
        box = (max(left, 0.0), max(bottom, 0.0), min(right, width), min(top, height))
        if box[0] < box[2] and box[1] < box[3]:
            boxes.append(box)
    return boxes


def picture_share(page) -> float:
    """The share of the page its pictures cover."""
    width, height = page.get_size()
    return sum(
        (right - left) * (top - bottom)
        for left, bottom, right, top in pictures_on(page)
    ) / (width * height)


def is_a_letter_read(letter: str) -> bool:
    """Whether the text says the letter that is drawn: a font without its table of letters comes out as other scripts."""
    return (
        letter.isascii()
        or unicodedata.category(letter)[0] in "PSNZ"
        or re.match(r"[가-힣ㄱ-ㆎ一-鿿豈-\ufaffＡ-ｚ]", letter) is not None
    )


def unsaid(page, is_a_map: bool, to: Path) -> str:
    """What Tesseract reads on the page once the letters its text says, and a map's picture, are painted over."""
    import pypdfium2.raw as pdfium  # pdfplumber's own dependency; unit tests never reach here
    from PIL import ImageDraw

    image = draw_page(page)
    paint = ImageDraw.Draw(image)

    def cover(box: tuple[float, float, float, float]) -> None:
        corners = []
        for x, y in (box[:2], box[2:]):
            across, down = ctypes.c_int(), ctypes.c_int()
            pdfium.FPDF_PageToDevice(page, 0, 0, *image.size, 0, x, y, across, down)
            corners.append((across.value, down.value))
        (left, bottom), (right, top) = corners
        paint.rectangle(
            (
                min(left, right) - 1,
                min(top, bottom) - 1,
                max(left, right) + 1,
                max(top, bottom) + 1,
            ),
            fill=255,
        )

    with contextlib.closing(page.get_textpage()) as text:
        for at in range(text.count_chars()):
            letter = chr(pdfium.FPDFText_GetUnicode(text, at))
            if is_a_letter_read(letter) and letter != "\0":
                cover(text.get_charbox(at, loose=True))
    if is_a_map:
        for box in pictures_on(page):
            if box[2] - box[0] > page.get_width() * WIDE:
                cover(box)
    image.save(to)
    return read_image(to, "kor", 11)


def says_more(drawn: str) -> bool:
    """Whether what the text did not say holds a word."""
    return any(
        not STROKES.fullmatch(word)
        for line in drawn.splitlines()
        for word in re.findall(r"[가-힣]{2,}", MARKS.sub(" ", solid(line)))
    )


def owners(cells: list[str]) -> set[str] | None:
    """The persons the tables' cells name; `None` when there is no cell to read or one is not understood."""
    if not any(re.search(r"[가-힣A-Za-z]", cell) for cell in cells):
        return None
    found: set[str] = set()
    for cell in cells:
        named_here = people(cell)
        if named_here is None:
            return None
        found |= named_here
    return found


def pages_to_show(
    texts: list[str], pictures: list[float], names: set[str] | None
) -> list[int]:
    """The numbers of the pages that may be shown, of an appraisal whose owners are `names`."""
    if names is None:
        return []
    return [
        number
        for number, (text, picture) in enumerate(zip(texts, pictures, strict=True), 1)
        if is_the_appraisers(text, picture)
        and not any(name in solid(text) for name in names)
        and not names_an_owner(text)
        and not may_name_someone(text)
    ]


def names_an_owner(text: str) -> bool:
    return any(
        (found["after"] or found["before"]) not in NO_NAME
        for found in OWNS.finditer(text)
    )


def may_name_someone(text: str) -> bool:
    for found in WHOLE_NAME.finditer(text):
        word = re.sub(r"\s", "", found[0])
        if word[-1] in NOT_AN_END or word in ORDINARY_WORDS:
            continue
        if word[-1] in "동리" and (
            AFTER_A_PLACE.match(text, found.end())
            or BEFORE_A_PLACE.search(text[max(0, found.start() - 8) : found.start()])
        ):
            continue
        return True
    return False


def shown_pages(pdf: Path) -> list[int]:
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

    texts = pdf_page_words(pdf)
    with pypdfium2.PdfDocument(pdf) as document:
        pictures = [picture_share(page) for page in document]
        tables = [at for at, text in enumerate(texts[:FRONT]) if is_table(text)]
        if any(pictures[at] > MOST_OF_THE_TABLE for at in tables):
            return []
        cells = [cell for at in tables for cell in owner_cells(document[at])]
        with tempfile.TemporaryDirectory(prefix="unsaid-") as scratch:
            return [
                number
                for number in pages_to_show(texts, pictures, owners(cells))
                if not says_more(
                    unsaid(
                        document[number - 1],
                        is_map(texts[number - 1]),
                        Path(scratch) / "page.pgm",
                    )
                )
            ]
