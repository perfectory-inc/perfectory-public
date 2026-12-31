"""The pages of a notice that a reader opens, cut out as a small PDF of their own: the notice itself stays private.

A page that tells a person's birth date, or names one with their home, their family or what they pay for a place, is not cut
out: `tells`. A name alone does not keep a page back: the notice itself says who develops a complex and whose the land is.
"""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from collections.abc import Collection, Iterator
from pathlib import Path

from . import person
from .extract import drawn, read_scan
from .second_look import tells_of_a_life

CUT_SECONDS = 60
# A cut page is held to its original by the mean grey of each square about a letter wide: of 2,297 cut pages 2,294 are
# within 22 of 255 everywhere, and the 3 that lost letters are 67 to 131 off (2026-12-27).
LETTER_POINTS = 12
LOST_GREY = 40
# Letters are lost of a font Ghostscript may not embed, or whose two subsets it joins: then they are drawn as outlines.
WAYS = ((), ("-dNoOutputFonts",))
# A photograph of a door at this many dots an inch shows the door, and no letter of the papers on it.
COARSE = 72
# Ghostscript leaves some pictures finer, as the strips it draws a see-through mark in: a page with one is not taken.
STILL_COARSE = 1.5
# A gazette's next notice may be a table of people by the year they were born in, the day masked.
BORN = re.compile(r"생\s*년\s*월\s*일|(?:19|20)\d\d\s?[.\-]\s?\*")
# Every notice has an item for who develops the complex: an office or a company, with its head and where it is.
_DEVELOPER = re.compile("시행자.{0,14}(?:성명|주소)")
_NEXT_ITEM = re.compile(r"\(?(?:\d{1,2}|[가-하])[.)](?!\W*(?:성명|주소|기정|변경|금회|당초|대표|(?:사업|개발)*시행자))")
_OFFICE = re.compile("시장|군수|도지사|장관|사장|대학교|대표|회사")
# What no such item says: whose land is taken, and a home.
_NOT_OF_AN_OFFICE = re.compile(r"소유자|공유자|권리자|점유자|지번|지목|필지|세목|\d동\d+호|아파트|빌라")
_OF_AN_ADDRESS = re.compile("주소|소재지|기정|변경|금회|당초")
_A_NAME_ALONE = re.compile(r"성명\W*(?:(?:기정|변경|금회|당초)\W*)*(?!기정|변경|금회|당초|없음|게재|생략|및|주소)[가-힣]{2,4}\W*$")
_LINES_OF_AN_ITEM = 12


def tells(text: str, is_drawn: bool = False) -> bool:
    """What is read off a drawn page is not read surely enough to find a name in: a list with a column of homes is enough."""
    others = without_its_developer(text)
    return BORN.search(text) is not None or person.named(text) or tells_of_a_life(others, True) or is_drawn and person.lists_homes(others)


def without_its_developer(text: str) -> str:
    """A page without its item for who develops the complex, which reads as a list of people and their homes. The item stays
    where it names no office or company, where a name or an address in it is of neither, and where its end is not seen."""
    lines = text.split("\n")
    said = [re.sub(r"\s", "", line) for line in lines]
    left, at = [], 0
    while at < len(lines):
        end = _end_of_an_office(lines, said, at) if _DEVELOPER.search(said[at]) else None
        if end is None:
            left.append(lines[at])
        at = end or at + 1
    return "\n".join(left)


def _end_of_an_office(lines: list[str], said: list[str], at: int) -> int | None:
    last = at + _LINES_OF_AN_ITEM
    end = next((line for line in range(at + 1, min(len(said), last + 1)) if _NEXT_ITEM.match(said[line])), len(said) if last >= len(said) else None)
    if end is None or _NOT_OF_AN_OFFICE.search("\n".join(said[at:end])):
        return None
    of_an_office = [line for line in range(at, end) if person.is_a_company(said[line]) or _OFFICE.search(said[line])]
    alone = [line for line in range(at, end) if _A_NAME_ALONE.search(said[line]) or person.AN_ADDRESS.search(lines[line]) and not _OF_AN_ADDRESS.search(said[line])]
    return end if of_an_office and set(alone) <= set(of_an_office) else None


def kept(pdf: Path, texts: list[str], pages: list[int]) -> Iterator[tuple[int, bool]]:
    """Each of `pages`, and whether it may be shown. It is read as it is drawn too: letters a file draws as lines, as a
    word processor does its bold ones, are not in its text."""
    with tempfile.TemporaryDirectory(prefix="kept-") as scratch:
        for page in pages:
            told = tells(texts[page - 1]) or any(tells(read_scan(image), is_drawn=True) for image in drawn(pdf, [page], Path(scratch) / "page.pgm"))
            yield page, not told


def lines(text: str) -> list[str]:
    return [line for line in (re.sub(r"\s|\0", "", line) for line in text.split("\n")) if line]


def of_table(texts: list[str], first: int, last_area_m2: float) -> int:
    """The last page of the table that starts on page `first`: the next one when its last row is printed there."""
    figures = [f"{last_area_m2:,.{digits}f}" for digits in (4, 3, 2, 1, 0)]

    def prints(page: int) -> bool:
        words = "".join(lines(texts[page - 1]))
        return any(figure in words for figure in figures)

    return first + 1 if first < len(texts) and not prints(first) and prints(first + 1) else first


def coarsely(places: list[int]) -> list[str]:
    """What makes Ghostscript draw every picture on the pages at these places of the new file coarsely."""
    kinds = (("Color", "Bicubic"), ("Gray", "Bicubic"), ("Mono", "Subsample"))
    how = " ".join(
        f"/{kind}ImageResolution {COARSE} /{kind}ImageDownsampleThreshold 1.0 /{kind}ImageDownsampleType /{way}" for kind, way in kinds
    )
    whether = " ".join(f"/Downsample{kind}Images is_coarse" for kind, _ in kinds)
    at = " ".join(f"{place} true" for place in places)
    page = f"{{/is_coarse <<{at}>> 3 -1 roll known def <<{whether}>> setdistillerparams}}"
    return ["-c", f"<<{how}>> setdistillerparams <</BeginPage {page}>> setpagedevice", "-f"]


def cut(pdf: Path, pages: list[int], to: Path, *way: str, coarse: Collection[int] = ()) -> None:
    """Ghostscript draws the pages anew, so the file holds what they show and nothing else: PDFium's import takes with a page
    every picture its file's shared resources name (140 of 2,288 excerpts, 2026-12-27). The same pages are the same bytes."""
    undated = ("-dOmitInfoDate=true", "-dOmitID=true", "-dOmitXMP=true")
    listed = f"-sPageList={','.join(map(str, pages))}"
    places = [at for at, page in enumerate(pages) if page in coarse]
    subprocess.run(
        ["gs", "-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=pdfwrite", "-dPreserveAnnots=false", *way, *undated, listed, "-o", str(to), *(coarsely(places) if places else ()), str(pdf)],
        check=True,
        timeout=CUT_SECONDS,
        capture_output=True,
    )


def is_coarse(pictures) -> bool:
    """Whether every picture on a drawn page is as coarse as it was asked to be."""
    for picture in pictures:
        (left, bottom, right, top), (wide, high) = picture.get_bounds(), picture.get_px_size()
        if wide * high * 72**2 > STILL_COARSE * COARSE**2 * max(right - left, 1) * max(top - bottom, 1):
            return False
    return True


def come_out(pdf: Path, pages: list[int], cut_out: Path, coarse: Collection[int] = ()) -> list[int]:
    """Those of `pages` that the file cut of them shows as they were, and coarsely where asked."""
    import pypdfium2  # pdfplumber's own dependencies; unit tests never reach here
    from PIL import ImageChops

    same = []
    with pypdfium2.PdfDocument(pdf) as whole, pypdfium2.PdfDocument(cut_out) as part:
        if len(part) != len(pages):
            return []
        for at, number in enumerate(pages):
            before, after = (page.render(scale=1, grayscale=True).to_pil() for page in (whole[number - 1], part[at]))
            if before.size != after.size or (number in coarse and not is_coarse(part[at].get_objects(filter=(pypdfium2.raw.FPDF_PAGEOBJ_IMAGE,)))):
                continue
            if ImageChops.difference(before.reduce(LETTER_POINTS), after.reduce(LETTER_POINTS)).getextrema()[1] <= LOST_GREY:
                same.append(number)
    return same


def cut_out(pdf: Path, pages: list[int], folder: Path, some: bool = False, coarse: Collection[int] = ()) -> str | None:
    """The pages as a file in `folder` named by its hash, which is given; none when they do not come out as they were, or
    with `some` those of them that do. The pictures on `coarse` pages are drawn coarsely."""
    most: list[int] = []
    with tempfile.TemporaryDirectory(dir=folder) as scratch:
        part = Path(scratch) / "pages.pdf"
        for way in WAYS:
            try:
                cut(pdf, pages, part, *way, coarse=coarse)
            except subprocess.CalledProcessError as error:
                if error.returncode < 0:  # it crashed on this file, which the other way may not
                    continue
                raise
            same = come_out(pdf, pages, part, coarse)
            if same == pages:
                break
            most = max(most, same, key=len)
        else:
            return cut_out(pdf, most, folder, coarse=coarse) if some and most else None
        digest = hashlib.sha256(part.read_bytes()).hexdigest()
        part.replace(folder / f"{digest}.pdf")
    return digest


def excerpt(pdf: Path, texts: list[str], first: int, last: int, folder: Path) -> dict | None:
    """Pages `first` to `last`, up to the first one withheld."""
    shown = next((page - 1 for page, may in kept(pdf, texts, list(range(first, last + 1))) if not may), last)
    digest = cut_out(pdf, list(range(first, shown + 1)), folder) if shown >= first else None
    return {"sha256": digest, "first_page": first, "last_page": shown} if digest else None


def excerpt_of(pdf: Path, texts: list[str], pages: list[int], folder: Path) -> dict | None:
    """Those of `pages` that are not withheld."""
    shown = [page for page, may in kept(pdf, texts, pages) if may]
    digest = cut_out(pdf, shown, folder) if shown else None
    return {"sha256": digest, "first_page": shown[0], "last_page": shown[-1], "pages": shown} if digest else None
