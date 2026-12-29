"""One document's bytes to positioned page text, with mature tools only.

- PDF: the text layer through pdfplumber (MIT). A page with fewer than `ocr_below_chars`
  visible characters is a scan: those pages alone are drawn at a fixed resolution by Ghostscript
  (AGPL, run as a separate process like the others) and go through ocrmypdf (MPL-2.0) with
  Tesseract (Apache-2.0), and their text is read back from the OCR'd file.
- HWP 5 / HWPX: LibreOffice (MPL-2.0) with the H2Orestart import filter (GPL-3.0, run as a
  separate process, never linked) prints the document to PDF, which then takes the PDF path.
  Page numbers are those of the printed PDF. pyhwp is not used: it is AGPL and would be
  imported into this proprietary tree.

The tools run as child processes with their own timeouts so that one bad file ends as a
`failed` outcome, not as the run.
"""

from __future__ import annotations

import contextlib
import os
import subprocess
import tempfile
from collections.abc import Iterable, Iterator
from dataclasses import dataclass, field
from pathlib import Path

from .pages import Page, assemble

DRAWN_DPI = 200
# The longest side a page is drawn at: a drawing of A0 is within it.
MOST_PIXELS = 10_000


@dataclass
class Result:
    outcome: str
    pages: list[Page] = field(default_factory=list)
    ocr_page_count: int = 0
    error: str | None = None

    @property
    def char_count(self) -> int:
        return sum(len(page.text) for page in self.pages)


def visible_chars(text: str) -> int:
    return sum(1 for ch in text if not ch.isspace())


def pages_needing_ocr(texts: list[str], below: int) -> list[int]:
    """1-based numbers of the pages whose text layer is too thin to be the page."""
    return [number for number, text in enumerate(texts, start=1) if visible_chars(text) < below]


def classify(page_count: int, ocr_pages: int, char_count: int) -> str:
    if page_count == 0 or char_count == 0:
        return "empty"
    if ocr_pages == 0:
        return "text"
    if ocr_pages == page_count:
        return "ocr"
    return "partial_ocr"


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


def rasterize_pages(src: Path, dst: Path, pages: list[int], dpi: int, timeout: int) -> None:
    """The pages, in order, drawn by Ghostscript at `dpi` into an image-only PDF (the contract's
    ocr_raster_reason). OCRmyPDF 16.7.0 rasterizes a page at its densest embedded image with no cap
    (pdfinfo/info.py takes the max; only its preview is clamped to 300 dpi): 1,134-1,200 dpi scans
    made 110-125 Mpx pages and ocrmypdf itself was killed at the cap."""
    subprocess.run(
        [
            "gs",
            "-q",
            "-dNOPAUSE",
            "-dBATCH",
            "-dSAFER",
            "-sDEVICE=pdfimage24",
            f"-r{dpi}",
            "-sPageList=" + ",".join(str(p) for p in pages),
            "-o",
            str(dst),
            str(src),
        ],
        check=True,
        timeout=timeout,
        capture_output=True,
    )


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


def ocr_pages(src: Path, dst: Path, languages: str, jobs: int, timeout: int, downsample_above: int) -> None:
    """Every page of `src` (the rasterized pages) OCR'd into `dst`."""
    subprocess.run(
        [
            "ocrmypdf",
            "--force-ocr",
            # Tesseract's image only (the contract's ocr_downsample_reason): its memory, per job.
            "--tesseract-downsample-large-images",
            "--tesseract-downsample-above",
            str(downsample_above),
            "-l",
            languages,
            "--jobs",
            str(jobs),
            "--output-type",
            "pdf",
            "--quiet",
            str(src),
            str(dst),
        ],
        check=True,
        timeout=timeout,
        capture_output=True,
    )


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


def extract(path: Path, media_format: str, settings: dict) -> Result:
    fmt = media_format.lower()
    if fmt not in settings["pdf_formats"] and fmt not in settings["converted_formats"]:
        return Result("unsupported_format")
    try:
        with tempfile.TemporaryDirectory(prefix="document-text-") as tmp:
            workdir = Path(tmp)
            pdf = path
            if fmt in settings["converted_formats"]:
                pdf = convert_to_pdf(path, workdir, settings["convert_timeout_seconds"])
            texts = pdf_page_texts(pdf)
            methods = ["text_layer"] * len(texts)
            thin = pages_needing_ocr(texts, settings["ocr_below_chars"])
            if thin:
                raster, ocred = workdir / "raster.pdf", workdir / "ocr.pdf"
                rasterize_pages(pdf, raster, thin, settings["ocr_raster_dpi"],
                                settings["raster_timeout_seconds_per_page"] * len(thin))
                ocr_pages(raster, ocred, settings["ocr_languages"], settings["ocr_jobs"],
                          settings["ocr_timeout_seconds_per_page"] * len(thin), settings["ocr_downsample_above_px"])
                ocr_texts = pdf_page_texts(ocred)
                if len(ocr_texts) != len(thin):
                    raise RuntimeError(f"the OCR'd raster has {len(ocr_texts)} pages, not the {len(thin)} sent")
                # The raster holds the thin pages alone, in order: its n-th page is thin[n].
                for number, text in zip(thin, ocr_texts, strict=True):
                    texts[number - 1] = text
                    methods[number - 1] = "ocr"
            pages = assemble(list(zip(methods, texts, strict=False)))
            result = Result("", pages, len(thin))
            result.outcome = classify(len(pages), len(thin), result.char_count)
            return result
    except subprocess.TimeoutExpired as error:
        return Result("failed", error=f"timeout after {error.timeout}s: {Path(str(error.cmd[0])).name}")
    except subprocess.CalledProcessError as error:
        tail = (error.stderr or b"").decode("utf-8", "replace").strip().splitlines()[-1:]
        return Result("failed", error=f"{Path(str(error.cmd[0])).name} exit {error.returncode}: {' '.join(tail)}")
    except Exception as error:  # a parser's failure on one file is that file's outcome
        return Result("failed", error=f"{type(error).__name__}: {error}")
