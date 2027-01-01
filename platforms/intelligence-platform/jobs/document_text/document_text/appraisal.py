"""The pages of a sale's paper that a screen may open: those known to be an appraiser's own, whose every letter is known, that
tell none of four things of a person: a resident number, a birth date, a telephone of their own and an account. What a page
tells of a person by name is asked after this (`second_look.py`).

A page is shown for what it is known to be, never for want of a reason not to. The debtor's papers are bound in with an
appraisal, and the appraiser copies what they say into a page of their own, so both are asked of every page. What is known
of a page is what its text says, so a page on which letters stand that its text does not say, drawn as lines or as a
picture, is left out, and so is one whose text says letters that are not to be seen.
"""

from __future__ import annotations

import contextlib
import ctypes
import re
import tempfile
import unicodedata
from collections import Counter
from collections.abc import Iterator
from pathlib import Path

from . import personal
from .extract import draw_page, read_image
from .page_kind import NOTICE, TITLES, is_a_drawing, is_photographs, kinds, solid
from .person import at_home, beside_a_name, named

# Who lives or holds a place, in letters read off a picture: whether they are named there is not known. What a
# neighbourhood is like to live in, and what is taken by a thing, is said in the same words.
RESIDENTS = re.compile(
    r"전입(?!니|시)|(?<!다)세대주(?!택)|동거인|주민등록|임차인|임차자|임차권"
    r"|점유(?!및?사용(?:중인)?부분|및?사용승인|부분|현황|면적|율|비율|유무|형태|관계|상태)|거주(?!환경|된|여건|지역|부속|용|성|편의|밀도|인구|자의직업|수준)"
)
# A plan may have a table of its tenants under it, in the same picture.
LEASES = re.compile(r"임대|임차|보증금|월세|전입")
# The share of a page its pictures may cover (a picture comes in strips as well as whole): of a scan the text is a reading
# with errors. A map, a plan or a sheet of photographs is pictures and nothing else (of 700 appraisals the scans are over 0.85
# and the maps under it).
A_LITTLE = 0.02
MOST_OF_A_PICTURE = 0.85
# The words the numbers stand beside, where the number itself may be drawn.
SPOKEN_OF = re.compile("|".join(personal.DATA["labels"]))
MONEY = re.compile(r"계좌|예금주|통장|입금|송금처")
MOBILE = re.compile(r"(?:^|[^0-9])01[016789]")


# What is drawn on most pages: the firm's mark and the page's own title.
MARKS = re.compile(
    r"[가-힣]*(?:감[정점절]평가|평가사|사무소|법인|투자자문|부동산중개)[가-힣]*"
    + r"|(?:내부|상세|세부|광역|항공|호별|토지|건물|구분건물|지적|및)*(?:감정평가서|"
    + TITLES.pattern
    + ")"
)
# The lines of a table and the hatching of a plan are read as these.
STROKES = re.compile(r"[에게네이기으그느어]+")
# In a photograph of a place are the words of its signs; of a paper, more. Of 1,656 sheets of photographs all but five hold
# fewer than these, and of 292 scanned pages one in five, most of them blank or drawings.
WORDS_OF_A_PAPER = 10
# On a home's door, in its hall and at its entrance hang the papers left for who lives there, in letters too small to be read
# surely: a sheet of photographs whose captions tell of one is shown so coarsely that no one can.
DOORS = re.compile(r"현관|출입문|입구|복도|승강기|엘리베이터|\d호")
# A photograph of such a paper itself is not shown.
PAPERS = re.compile(r"게시|우편|공고|경고|안내문|독촉|고지서|통지|알림")
# The place a sheet is of, at its head, tells the unit too.
ADDRESS = re.compile(r"소재지|[시군구]\s*\S+[읍면동리가로길]\s*\S*\d")
# How sure Tesseract is of a word it read, of 100.
SURE = 60
# The greys of a letter and what it stands on are further apart than this, of 255.
SEEN = 40
# What is darker than this, of 255, is ink.
INK = 110
# A drawing's own picture is wider than this share of the page, each of its strips too; what is drawn beside it is not.
WIDE = 0.3


def tells_of_a_person(text: str, is_told_everyone: bool = False, of_the_paper: frozenset[str] = frozenset()) -> bool:
    """A notice says where its office takes the money, which is no one's own account, and what a bid puts down.
    `of_the_paper` are the numbers the paper prints on its pages as its own."""
    return (
        named(text)
        or beside_a_name(text)
        or has_an_own_number(text, is_told_everyone, of_the_paper)
        or SPOKEN_OF.search(solid(text)) is not None
        or not is_told_everyone
        and MONEY.search(solid(text)) is not None
    )


def has_an_own_number(text: str, is_told_everyone: bool, of_the_paper: frozenset[str]) -> bool:
    """A telephone, an account or a long number of no shape we know. A form's blank and the tax office's code have zeros
    where a telephone's first figures stand."""
    return any(
        what == "account" and not is_told_everyone
        or what == "long" and personal.digits(piece) not in of_the_paper
        or what == "telephone" and personal.digits(piece)[3:6] != "000"
        for what, _, piece in personal.found(text)
    )


def numbers_of_the_paper(texts: list[str]) -> frozenset[str]:
    """The long numbers on two pages and more: an appraiser prints the number of their paper on each. One that may be a
    mobile telephone, or that a page calls a person's, is none, however often it is printed."""
    pages, a_persons = Counter[str](), set[str]()
    for text in texts:
        pieces = [piece for what, _, piece in personal.found(text) if what == "long"]
        pages.update({personal.digits(piece) for piece in pieces})
        a_persons |= {personal.digits(piece) for piece in pieces if MOBILE.search(piece) or personal.NEVER.search(piece)}
    return frozenset(number for number, count in pages.items() if count > 1) - a_persons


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
    """Whether the text says the letter that is drawn: a font without its table of letters comes out as other scripts, and
    one with a wrong table as syllables Korean is not written with (it is with the 2,350 that EUC-KR has in two bytes)."""
    if re.match("[가-힣]", letter):
        return len(letter.encode("euc_kr")) == 2
    return (
        letter.isascii()
        or unicodedata.category(letter)[0] in "PSNZ"
        or re.match(r"[ㄱ-ㆎ一-鿿豈-\ufaffＡ-ｚ]", letter) is not None
    )


def unsaid(page, is_a_drawn_page: bool, to: Path) -> tuple[str, bool]:
    """What Tesseract reads on the page once the letters its text says, and a drawing's picture, are painted over into `to`,
    and whether its text says a word that is not to be seen: a name under a black box can still be copied."""
    import pypdfium2.raw as pdfium  # pdfplumber's own dependency; unit tests never reach here
    from PIL import ImageDraw

    image = draw_page(page)
    as_drawn = image.copy()
    paint = ImageDraw.Draw(image)

    def corners(box: tuple[float, float, float, float]) -> tuple[int, int, int, int]:
        """Where a box of the page is on the image, with a pixel around it."""
        ends = []
        for x, y in (box[:2], box[2:]):
            across, down = ctypes.c_int(), ctypes.c_int()
            pdfium.FPDF_PageToDevice(page, 0, 0, *image.size, 0, x, y, across, down)
            ends.append((across.value, down.value))
        (left, bottom), (right, top) = ends
        return (
            min(left, right) - 1,
            min(top, bottom) - 1,
            max(left, right) + 1,
            max(top, bottom) + 1,
        )

    # H for a letter not to be seen, one mark for each letter of the text.
    seen = []
    with contextlib.closing(page.get_textpage()) as text:
        for at in range(text.count_chars()):
            letter = chr(pdfium.FPDFText_GetUnicode(text, at))
            if is_a_letter_read(letter) and letter != "\0":
                box = corners(text.get_charbox(at, loose=True))
                if re.match("[가-힣]", letter):
                    low, high = as_drawn.crop(box).getextrema()
                    seen.append("H" if high - low < SEEN else "s")
                elif not letter.isspace():
                    seen.append("s")
                paint.rectangle(box, fill=255)
    if is_a_drawn_page:
        for box in pictures_on(page):
            if box[2] - box[0] > page.get_width() * WIDE:
                paint.rectangle(corners(box), fill=255)
    image.save(to)
    return read_image(to, "kor", 11), "HH" in "".join(seen)


def turned(image: Path) -> Iterator[list[str]]:
    """The words Tesseract is sure of on a drawn page, as it stands and on either side: a paper may be photographed lying."""
    from PIL import Image

    with Image.open(image) as page:
        for turn in (0, 90, 270):
            page.rotate(turn, expand=True).save(image)
            yield [
                cells[11]
                for cells in (line.split("\t") for line in read_image(image, "kor", 11, "tsv").splitlines()[1:])
                if len(cells) > 11
                and float(cells[10]) >= SURE
                and len(re.findall("[가-힣]", cells[11])) >= 2
            ]


def says_more(drawn: str) -> bool:
    """Whether what the text did not say holds a word."""
    return any(
        not STROKES.fullmatch(word)
        for line in drawn.splitlines()
        for word in re.findall(r"[가-힣]{2,}", MARKS.sub(" ", solid(line)))
    )


def is_captioned(text: str, of: re.Pattern[str]) -> bool:
    """Whether a caption of a sheet of photographs tells of one of these."""
    return is_photographs(text) and any(
        of.search(solid(line)) and not ADDRESS.search(line)
        for line in text.splitlines()
    )


def pages_of_doors(texts: list[str]) -> set[int]:
    """The numbers of the sheets with a photograph of a door or a hall."""
    return {number for number, text in enumerate(texts, 1) if is_captioned(text, DOORS)}


def may_tell_of_a_person(drawn: str, is_told_everyone: bool = False, of_the_paper: frozenset[str] = frozenset()) -> bool:
    """What is read off a picture is not read surely enough to find a name in: the words that stand beside one are enough."""
    return (
        tells_of_a_person(drawn, is_told_everyone, of_the_paper)
        or at_home(drawn)
        or RESIDENTS.search(re.sub(r"[^가-힣]", "", drawn)) is not None
    )


def tells_of_a_lease(drawn: str, of_the_paper: frozenset[str] = frozenset()) -> bool:
    return LEASES.search(solid(drawn)) is not None or may_tell_of_a_person(drawn, of_the_paper=of_the_paper)


def pages_to_show(texts: list[str], pictures: list[float]) -> list[int]:
    """The numbers of the pages that may be shown, as far as their texts say."""
    own = numbers_of_the_paper(texts)
    return [
        number
        for number, (text, picture, kind) in enumerate(
            zip(texts, pictures, kinds(texts), strict=True), 1
        )
        # A page without a word in its text is a scan or is in a font that does not say its letters.
        if kind
        and re.search(r"[가-힣]{2}", solid(text))
        and all(map(is_a_letter_read, re.findall("[가-힣]", text)))
        and picture <= (
            MOST_OF_A_PICTURE
            if is_a_drawing(text) or is_photographs(text)
            else A_LITTLE
        )
        and not (picture > A_LITTLE and is_captioned(text, PAPERS))
        and not tells_of_a_person(text, kind == NOTICE, own)
    ]


def words_of_a_drawing(page, to: Path) -> str:
    """What Tesseract reads on a drawing as it stands, and once what is fainter than ink is gone: the squares a plan is
    drawn on run through the letters of the table under it."""
    image = draw_page(page)
    image.save(to)
    as_it_stands = read_image(to, "kor", 11)
    image.point(lambda grey: 0 if grey < INK else 255).save(to)
    return as_it_stands + "\n" + read_image(to, "kor", 11)


def shown_pages(pdf: Path, texts: list[str]) -> list[int]:
    """The numbers of the pages that may be shown of a paper whose pages say `texts`."""
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

    with pypdfium2.PdfDocument(pdf) as document:
        pictures = [picture_share(page) for page in document]
        of, own = kinds(texts), numbers_of_the_paper(texts)
        with tempfile.TemporaryDirectory(prefix="unsaid-") as scratch:
            image = Path(scratch) / "page.png"

            def may_be_shown(number: int) -> bool:
                text = texts[number - 1]
                drawn, is_hiding = unsaid(document[number - 1], is_a_drawing(text), image)
                if is_hiding or may_tell_of_a_person(drawn, of[number - 1] == NOTICE, own):
                    return False
                if is_a_drawing(text):
                    return not says_more(drawn) and not tells_of_a_lease(
                        words_of_a_drawing(document[number - 1], image), own
                    )
                if not is_photographs(text):
                    return not says_more(drawn)
                # The words in a photograph of a place are those on signs.
                return not any(
                    len(words) >= WORDS_OF_A_PAPER or may_tell_of_a_person(" ".join(words), of_the_paper=own)
                    for words in turned(image)
                )

            return [
                number
                for number in pages_to_show(texts, pictures)
                if may_be_shown(number)
            ]
