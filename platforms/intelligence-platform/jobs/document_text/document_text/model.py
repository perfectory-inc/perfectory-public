"""The words of a Korean text that a small model takes for a person's name (korean-pii-e5-base, MIT), and how sure it is of each.

It says what it sees, and `second_look.py` what that comes to. What it answers is kept (`reading.py`).
"""

from __future__ import annotations

import functools
from collections.abc import Callable, Iterable
from pathlib import Path

# The image's own copy (`Dockerfile`): the model, in whole numbers, and its table of words.
MODEL = Path("/opt/intelligence/models/korean-pii-e5")
# The model reads this many pieces of a word at once, and each stretch again with the end of the one before.
STRETCH, AGAIN = 256, 48
PAD = 1


def words(text: str, pieces: Iterable[tuple[tuple[int, int], float]], least: float = 0.02) -> list[tuple[str, float]]:
    """The stretches of `text` whose pieces may each be part of a name, with how sure the surest of them is."""
    found: list[tuple[int, int, float]] = []
    is_going_on = False
    for (start, end), sure in pieces:
        may_be = sure >= least and start < end
        # The name on the next line of a table is another's.
        if may_be and is_going_on and "\n" not in text[found[-1][1] - 1 : start + 1]:
            first, _, surest = found[-1]
            found[-1] = (first, end, max(surest, sure))
        elif may_be:
            found.append((start, end, sure))
        is_going_on = may_be
    return [(word, sure) for start, end, sure in found if (word := text[start:end].strip())]


def people(text: str) -> list[tuple[str, float]]:
    """The words, and how sure it is that each is of a name, from 0 to 1."""
    return _reader()(text)


@functools.cache
def _reader() -> Callable[[str], list[tuple[str, float]]]:
    import json
    import os

    os.environ["ORT_DISABLE_TELEMETRY"] = "1"  # it reads this as it is loaded, and otherwise sends its maker what it runs
    import numpy  # the image's; unit tests never reach here
    import onnxruntime
    from tokenizers import Tokenizer

    options = onnxruntime.SessionOptions()
    options.intra_op_num_threads = 1  # a file is read by a process of its own, one for each core
    model = onnxruntime.InferenceSession(MODEL / "model.onnx", options, providers=["CPUExecutionProvider"])
    of_a_person = [int(at) for at, label in json.loads((MODEL / "config.json").read_text(encoding="utf-8"))["id2label"].items() if label.endswith("private_person")]
    tokenizer = Tokenizer.from_file(str(MODEL / "tokenizer.json"))
    tokenizer.enable_truncation(STRETCH, stride=AGAIN)
    tokenizer.enable_padding(pad_id=PAD, pad_token="<pad>")

    def read(text: str) -> list[tuple[str, float]]:
        first = tokenizer.encode(text)
        found: list[tuple[str, float]] = []
        for stretch in (first, *first.overflowing):
            asked = {"input_ids": numpy.array([stretch.ids]), "attention_mask": numpy.array([stretch.attention_mask])}
            (logits,) = model.run(None, asked)[0]
            shares = numpy.exp(logits - logits.max(-1, keepdims=True))
            sures = shares[:, of_a_person].sum(-1) / shares.sum(-1)
            found += words(text, zip(stretch.offsets, sures.tolist(), strict=True))
        return found

    return read
