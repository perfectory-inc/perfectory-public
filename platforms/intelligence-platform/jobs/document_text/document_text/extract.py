"""A document's pages: the text they hold, how they look, and what is read on their picture.

- PDF: the text layer through pdfplumber (MIT). A page with too few visible characters to be the page is a scan:
  PDFium draws it and Tesseract (Apache-2.0) reads it.
- HWP 5 / HWPX: LibreOffice (MPL-2.0) with the H2Orestart import filter (GPL-3.0, run as a
  separate process, never linked) prints the document to PDF, which then takes the PDF path.
  Page numbers are those of the printed PDF. pyhwp is not used: it is AGPL and would be
  imported into this proprietary tree.

The tools run as child processes with their own timeouts, so that one bad file is that file's failure
and not the run's.
"""

from __future__ import annotations

import contextlib
import os
import subprocess
from collections.abc import Iterable, Iterator
from pathlib import Path

DRAWN_DPI = 200
# The longest side a page is drawn at: a drawing of A0 is within it.
MOST_PIXELS = 10_000


def visible_chars(text: str) -> int:
    return sum(1 for ch in text if not ch.isspace())


def pages_needing_ocr(texts: list[str], below: int) -> list[int]:
    """1-based numbers of the pages whose text layer is too thin to be the page."""
    return [number for number, text in enumerate(texts, start=1) if visible_chars(text) < below]


def pdf_page_texts(path: Path, only: set[int] | None = None) -> list[str]:
    """Each page's text in lines as they are seen; of the pages numbered in `only`, others empty."""
    import pdfplumber  # the image's pinned dependency; unit tests never reach here

    with pdfplumber.open(path) as pdf:
        texts = []
        for number, page in enumerate(pdf.pages, start=1):
            texts.append((page.extract_text() or "") if only is None or number in only else "")
            page.flush_cache()  # keeps one page's objects in memory, not the document's
        return texts


def pdf_page_words(path: Path) -> list[str]:
    """Each page's words in the order the file holds them, some seventy times sooner than `pdf_page_texts`:
    enough to say what a page speaks of, not to read its lines."""
    import pypdfium2  # pdfplumber's own dependency

    words = []
    with pypdfium2.PdfDocument(path) as pdf:
        for number in range(len(pdf)):
            with contextlib.closing(pdf[number]) as page, contextlib.closing(page.get_textpage()) as text:
                # A space some fonts do not name comes out as U+FFFE, and parts a label from the name after it.
                words.append(text.get_text_range().replace("\r\n", "\n").replace("\ufffe", " "))
    return words


def draw_page(page):
    """The page as PDFium draws it, which is what a browser shows of it, in greys for Tesseract."""
    scale = min(DRAWN_DPI / 72, MOST_PIXELS / max(page.get_size()))
    return page.render(scale=scale, grayscale=True).to_pil().convert("L")


def read_image(image: Path, languages: str, layout: int, *output: str) -> str:
    """What Tesseract reads on one drawn page, its text taken to lie as `layout` (its page segmentation mode) says; as
    `output` (`tsv`, a line for each word with how sure it is) says."""
    # One thread each: the files are what is read at once.
    done = subprocess.run(
        ["tesseract", str(image), "-", "-l", languages, "--psm", str(layout), *output],
        check=True,
        timeout=120,
        capture_output=True,
        env={**os.environ, "OMP_THREAD_LIMIT": "1"},
    )
    return done.stdout.decode("utf-8", "replace")


def drawn(pdf: Path, pages: Iterable[int], to: Path) -> Iterator[Path]:
    """Each of `pages` drawn into `to` by PDFium, which is what a browser shows of it."""
    import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

    with pypdfium2.PdfDocument(pdf) as document:
        for number in pages:
            with contextlib.closing(document[number - 1]) as page:
                draw_page(page).save(to)
            yield to


def read_scan(image: Path) -> str:
    return read_image(image, "kor+eng", 6)


def convert_to_pdf(src: Path, workdir: Path, timeout: int) -> Path:
    profile = workdir / "lo-profile"
    own = {
        # The HWP filter keeps its files here; one another conversion takes away makes it fail, and the bytes are
        # then printed as text.
        "XDG_CACHE_HOME": str(workdir / "cache"),
        # Java's finalizer still runs while LibreOffice goes down, and crashes in what is already gone.
        "JAVA_TOOL_OPTIONS": "--finalization=disabled",
    }
    subprocess.run(
        [
            "soffice",
            f"-env:UserInstallation={profile.as_uri()}",
            "--headless",
            "--norestore",
            "--convert-to",
            "pdf",
            "--outdir",
            str(workdir),
            str(src),
        ],
        check=True,
        timeout=timeout,
        capture_output=True,
        env={**os.environ, **own},
    )
    out = workdir / (src.stem + ".pdf")
    if not out.is_file():
        raise RuntimeError("LibreOffice printed no PDF (the import filter did not read the file)")
    return out
