"""What is read on a page's picture: how much of the page pictures cover, and what Tesseract reads that the text does not say.

These draw and read, and judge nothing. What they answer is kept (`reading.py`).
"""

from __future__ import annotations

import contextlib
import ctypes
import re
import unicodedata
from pathlib import Path

from .extract import draw_page, read_image

# The greys of a letter and what it stands on are further apart than this, of 255.
SEEN = 40
# What is darker than this, of 255, is ink.
INK = 110
# A drawing's own picture is wider than this share of the page, each of its strips too; what is drawn beside it is not.
WIDE = 0.3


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


def painted(page, is_a_drawn_page: bool):
    """The page as it is drawn once the letters its text says, and a drawing's picture, are painted over, and whether its
    text says a word that is not to be seen: a name under a black box can still be copied."""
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
    return image, "HH" in "".join(seen)


def read_words(image: Path) -> str:
    """The words on a drawn page, wherever they stand."""
    return read_image(image, "kor", 11)


def turned(image, turn: int, to: Path) -> list[tuple[str, float]]:
    """Each word on a drawn page turned by so many degrees, and how sure Tesseract is of it, of 100: a paper may be
    photographed lying."""
    image.rotate(turn, expand=True).save(to)
    rows = (line.split("\t") for line in read_image(to, "kor", 11, "tsv").splitlines()[1:])
    return [(cells[11], float(cells[10])) for cells in rows if len(cells) > 11 and cells[11].strip()]


def words_of_a_drawing(page, to: Path) -> str:
    """What Tesseract reads on a drawing as it stands, and once what is fainter than ink is gone: the squares a plan is
    drawn on run through the letters of the table under it."""
    image = draw_page(page)
    image.save(to)
    as_it_stands = read_words(to)
    image.point(lambda grey: 0 if grey < INK else 255).save(to)
    return as_it_stands + "\n" + read_words(to)
