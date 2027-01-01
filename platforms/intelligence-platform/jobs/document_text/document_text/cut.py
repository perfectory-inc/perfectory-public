"""Pages of a PDF as a small PDF of their own, which hold what those pages show and nothing else."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from collections.abc import Collection
from pathlib import Path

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
