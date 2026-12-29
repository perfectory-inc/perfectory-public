"""The pages of an appraisal that a screen may open: those whose every letter is known and that tell none of five things
of a person: a resident number, a birth date, a telephone of their own, an account and the home they live in.

The debtor's papers are bound in with it, so what holds a page back is asked of every page whatever it is. What is known
of a page is what its text says, so a page on which letters stand that its text does not say, drawn as lines or as a
picture, is left out as well.
"""

from __future__ import annotations

import contextlib
import ctypes
import re
import tempfile
import unicodedata
from collections.abc import Callable
from pathlib import Path

from .extract import draw_page, pdf_page_words, read_image
from .person import at_home, beside_a_name, named

# A title stands within this many letters of the page's head.
HEAD = 160
# The valuation table is among the first pages.
FRONT = 8
PLAN = r"지적도|지적개황도|지적및건물|개황도|배치도|구조도|이용상태도|평면도|현황도"
MAP = r"위치도|위치및주위환경도"
PHOTOGRAPHS = r"사진용지|현장사진|현황사진|전경사진|사진대지"
# What an appraiser heads a page of their own with.
TITLES = re.compile(
    r"명세표|산출근거|결정의견|감정평가개요|평가개요|감정평가액의?결정|기준시점결정|비교방식|거래사례비교|공시지가기준|원가법|감정평가방법|요항표|"
    + PLAN
    + "|"
    + MAP
)
# The share of a page its pictures may cover (a picture comes in strips as well as whole): of a scan the text is a reading
# with errors. A map, a plan or a sheet of photographs is pictures and nothing else (of 700 appraisals the scans are over 0.85
# and the maps under it).
A_LITTLE = 0.02
MOST_OF_A_PICTURE = 0.85
# The words the numbers stand beside, where the number itself may be drawn.
SPOKEN_OF = re.compile(r"생년월일|주민(?:등록)?번호|주민법인등록번호|계좌|예금주|통장|입금|송금처")
# An account with its bank before it and nothing that calls it one.
ACCOUNT = re.compile(
    r"(?:은행|농협|신협|수협|금고|새마을|우체국|국민|우리|신한|하나|기업)[^\d가-힣]{0,6}\d{2,6}-\d{2,6}-\d{2,8}"
)
# An office answers at a number of its district; one of these is a person's own.
MOBILE = re.compile(r"(?<!\d)01[016789][\s.\-–—)]{0,3}\d{3,4}[\s.\-–—]{0,3}\d{4}(?!\d)")


# What is drawn on most pages: the firm's mark and the page's own title.
MARKS = re.compile(
    r"[가-힣]*(?:감[정점절]평가|평가사|사무소|법인|투자자문|부동산중개)[가-힣]*"
    + r"|(?:내부|상세|세부|광역|항공|호별|토지|건물|구분건물|지적|및)*(?:감정평가서|"
    + TITLES.pattern
    + ")"
)
# The lines of a table and the hatching of a plan are read as these.
STROKES = re.compile(r"[에게네이기으그느어]+")
# A drawing's own picture is wider than this share of the page, each of its strips too; what is drawn beside it is not.
WIDE = 0.3


def solid(text: str) -> str:
    """The letters alone: the forms space their titles and labels out."""
    return re.sub(r"[\s\0·‧ㆍ․.,:：()（）\[\]【】〔〕<>《》_\-–—=|]+", "", text)


def tells_of_a_person(text: str) -> bool:
    return (
        named(text)
        or beside_a_name(text)
        or at_home(text)
        or MOBILE.search(text) is not None
        or ACCOUNT.search(text) is not None
        or SPOKEN_OF.search(solid(text)) is not None
    )


def is_a_drawing(text: str) -> bool:
    head = solid(text)[:HEAD]
    # An opinion or a table has a small map in it beside photographs.
    return (
        re.search(PLAN + "|" + MAP, head) is not None
        and re.search("의견|요항표|명세표|사진", head) is None
    )


def is_photographs(text: str) -> bool:
    return re.search(PHOTOGRAPHS, solid(text)[:HEAD]) is not None


def is_table(text: str) -> bool:
    letters = solid(text)
    return "감정평가표" in letters[:HEAD] or (
        "의뢰인" in letters and "제출처" in letters
    )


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


def unsaid(page, is_a_drawn_page: bool, to: Path) -> str:
    """What Tesseract reads on the page once the letters its text says, and a drawing's picture, are painted over."""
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
    if is_a_drawn_page:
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


def pages_to_show(
    texts: list[str],
    pictures: list[float],
    tells: Callable[[str], bool] = tells_of_a_person,
) -> list[int]:
    """The numbers of the pages that may be shown, as far as their texts say."""
    return [
        number
        for number, (text, picture) in enumerate(zip(texts, pictures, strict=True), 1)
        # A page without a word in its text is a scan or is in a font that does not say its letters.
        if re.search(r"[가-힣]{2}", solid(text))
        and picture <= (
            MOST_OF_A_PICTURE
            if is_a_drawing(text) or is_photographs(text)
            else A_LITTLE
        )
        and not tells(text)
    ]


def shown_pages(
    pdf: Path, tells: Callable[[str], bool] = tells_of_a_person
) -> list[int]:
    """The numbers of the pages that may be shown; `tells` says whether a text tells who a person is."""
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

    texts = pdf_page_words(pdf)
    with pypdfium2.PdfDocument(pdf) as document:
        pictures = [picture_share(page) for page in document]
        with tempfile.TemporaryDirectory(prefix="unsaid-") as scratch:

            def is_known(number: int) -> bool:
                text = texts[number - 1]
                drawn = unsaid(
                    document[number - 1],
                    is_a_drawing(text),
                    Path(scratch) / "page.pgm",
                )
                # The words in a photograph are those on signs.
                return not tells(drawn) and (
                    is_photographs(text) or not says_more(drawn)
                )

            return [
                number
                for number in pages_to_show(texts, pictures, tells)
                if is_known(number)
            ]
