"""What was read of one file: the rules ask this and never open a file, and it reads only what was not read before.

To read is dear: a page is drawn and Tesseract reads it, a small model looks for names. To tell by what was read whether a
page may be shown costs next to nothing. So every answer is kept beside the file it is of, and a changed rule asks the same
questions again without the file. The file is fetched for a question no one asked before, and to cut out pages that were
not cut out together before.

The answers are what a person's papers say: they go into `kept` alone, never into a log, an error or an output line.
What they are read with (the tools the image holds and `extract.py`, `drawn.py`, `model.py`, `cut.py` and
`area_table.ruled_tables`) has a version of its own, `document_words.rs`: raised, every file is read again.
"""

from __future__ import annotations

import contextlib
import functools
import hashlib
import json
import re
import tempfile
import time
import urllib.request
from collections.abc import Callable, Collection, Iterator
from pathlib import Path
from typing import Any

from . import cut, drawn, extract, model
from .area_table import ruled_tables

CONVERT_SECONDS = 120
# A page of a drawing holds tens of thousands of lines and no table worth their search.
DRAWING_OBJECTS = 20_000
TURNS = (0, 90, 270)
# Half of a letter that two are needed for: some fonts' tables say one, and no file holds one.
HALVES = re.compile("[\ud800-\udfff]")


class Unreachable(Exception):
    pass


def download(url: str, to: Path) -> None:
    for attempt in range(3):
        try:
            with urllib.request.urlopen(url, timeout=60) as reply:
                to.write_bytes(reply.read())
            return
        except OSError as error:
            # Its status or its name, not its text: that may hold the address.
            status = getattr(error, "code", None)
            refused = status is not None and 400 <= status < 500 and status not in (408, 429)
            if attempt == 2 or refused:
                inner = getattr(error, "reason", None)
                raise Unreachable(f"HTTP {status}" if status else type(inner if isinstance(inner, OSError) else error).__name__) from None
            time.sleep(2**attempt)


class Reading:
    """Of the file named `sha256`, which `fetch` brings when it is needed. `kept` holds what was read of each file before, a
    folder a file under `known` with the names of the cuts that still stand, and takes what is read now under `new`."""

    def __init__(self, sha256: str, media_format: str, fetch: Callable[[Path], None], kept: Path) -> None:
        self.sha256, self.media_format, self._fetch, self._kept = sha256, media_format, fetch, kept
        self._known: dict[str, dict[str, Any]] = {"answers": {}, "cuts": {}}
        self._new: dict[str, dict[str, Any]] = {"answers": {}, "cuts": {}}
        self._last: tuple[Any, Any] = (None, None)
        known = kept / "known" / sha256
        standing = (known / "standing").read_text(encoding="utf-8").split() if known.exists() else []
        for file in sorted(known.glob("*.json")):
            said = json.loads(file.read_text(encoding="utf-8"))
            self._known["answers"] |= said["answers"]
            # One whose file is gone from where such files are stored is cut out again.
            self._known["cuts"] |= {pages: cut for pages, cut in said["cuts"].items() if cut is None or cut["sha256"] in standing}

    def __enter__(self) -> Reading:
        self._open = contextlib.ExitStack()
        self._scratch = Path(self._open.enter_context(tempfile.TemporaryDirectory(prefix="reading-")))
        return self

    def __exit__(self, *_: object) -> None:
        """What was read before one file failed was read all the same."""
        self._open.close()
        if any(self._new.values()):
            said = _written(self._new).encode()
            folder = self._kept / "new" / self.sha256
            folder.mkdir(parents=True, exist_ok=True)
            (folder / f"{hashlib.sha256(said).hexdigest()}.json").write_bytes(said)

    def _ask(self, what: str, read: Callable[[], Any], of: str = "answers") -> Any:
        known = self._known[of]
        if what not in known:
            # As it will be read back, so the first answer and every later one are the same.
            known[what] = self._new[of][what] = json.loads(_written(read()))
        return known[what]

    @functools.cached_property
    def _pdf(self) -> Path:
        source = self._scratch / f"document.{self.media_format}"
        self._fetch(source)
        return source if self.media_format == "pdf" else extract.convert_to_pdf(source, self._scratch, CONVERT_SECONDS)

    @functools.cached_property
    def _document(self):
        import pypdfium2  # pdfplumber's own dependency; unit tests never reach here

        return self._open.enter_context(pypdfium2.PdfDocument(self._pdf))

    @functools.cached_property
    def _plumbed(self):
        import pdfplumber  # the image's pinned dependency; unit tests never reach here

        return self._open.enter_context(pdfplumber.open(self._pdf))

    @property
    def _image(self) -> Path:
        return self._scratch / "page.png"

    def texts(self) -> list[str]:
        """Each page's words in the order the file holds them."""
        return self._ask("texts", lambda: extract.pdf_page_words(self._pdf))

    def lines(self, page: int) -> str:
        """The page's text in lines as they are seen."""
        return self._ask(f"lines {page}", lambda: extract.page_lines(self._plumbed.pages[page - 1]))

    def tables(self, page: int) -> list[list[tuple[list, list[str]]]]:
        """The page's ruled tables and the lines over each, by each way of reading their sides (`ruled_tables`)."""
        def read() -> Any:
            plumbed = self._plumbed.pages[page - 1]
            lined = len(plumbed.objects.get("line", [])) + len(plumbed.rects) + len(plumbed.curves)
            tables = ruled_tables(plumbed) if lined <= DRAWING_OBJECTS else []
            plumbed.flush_cache()
            return tables

        return self._ask(f"tables {page}", read)

    def pictures(self) -> list[float]:
        """The share of each page its pictures cover."""
        return self._ask("pictures", lambda: [drawn.picture_share(page) for page in self._document])

    def unsaid(self, page: int, is_a_drawing: bool) -> tuple[str, bool]:
        """What is drawn on the page and its text does not say, and whether its text says what is not to be seen (`drawn.unsaid`)."""

        def read() -> tuple[str, bool]:
            image, is_hiding = self._painted(page, is_a_drawing)
            image.save(self._image)
            return drawn.read_words(self._image), is_hiding

        return self._ask(f"unsaid {page}{' drawing' if is_a_drawing else ''}", read)

    def turned(self, page: int) -> Iterator[list[tuple[str, float]]]:
        """Each word of that, with how sure Tesseract is of it, as the page stands and on either side."""
        for turn in TURNS:
            yield self._ask(f"turned {page} {turn}", lambda turn=turn: drawn.turned(self._painted(page, False)[0], turn, self._image))

    def _painted(self, page: int, is_a_drawing: bool):
        """The page with what its text says painted over. The last one is at hand: what is turned is what was read upright."""
        if self._last[0] != (page, is_a_drawing):
            self._last = (page, is_a_drawing), drawn.painted(self._document[page - 1], is_a_drawing)
        return self._last[1]

    def drawing(self, page: int) -> str:
        """Every word on a drawing (`drawn.words_of_a_drawing`)."""
        return self._ask(f"drawing {page}", lambda: drawn.words_of_a_drawing(self._document[page - 1], self._image))

    def scan(self, page: int) -> str:
        """The page as it is drawn, read as a page of text."""

        def read() -> str:
            extract.draw_page(self._document[page - 1]).save(self._image)
            return extract.read_scan(self._image)

        return self._ask(f"scan {page}", read)

    def people(self, text: str) -> list[tuple[str, float]]:
        """The words of a text that may name a person, and how sure the model is of each."""
        return self._ask(f"people {hashlib.sha256(text.encode('utf-8', 'replace')).hexdigest()}", lambda: model.people(text))

    def cut(self, pages: list[int], folder: Path, some: bool = False, coarse: Collection[int] = ()) -> dict | None:
        """The pages as a file of their own (`cut.cut_out`): its hash and size. It is in `folder` when it was cut now; one known
        from before is where such files are stored."""
        coarse = sorted({*coarse} & {*pages})

        def read() -> dict | None:
            digest = cut.cut_out(self._pdf, pages, folder, some, coarse)
            return digest and {"sha256": digest, "size_bytes": (folder / f"{digest}.pdf").stat().st_size}

        return self._ask(json.dumps({"pages": pages, "some": some, "coarse": coarse}), read, "cuts")


def _written(said: Any) -> str:
    return HALVES.sub("\ufffd", json.dumps(said, ensure_ascii=False))
