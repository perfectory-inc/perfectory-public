"""Records the pairing rules' pure calls as the golden cases the Rust port replays (SSOT 25).

    python3 golden_pairing_recorder.py [OUT_DIR]

Runs the synthetic pairing tests and copies each call's inputs as the test makes it. After the
run the original function runs again on the copy, with no test's mock in place, and that output
is the golden; a call that raises keeps the exception's type and message. `main` stamps its run
with the wall clock, so the clock is held still. A case that holds a 법정동 code outside the
synthetic 시도 97–99 is left out (the public repository holds no real codes in fixtures). The
source contract is named `{"$contract": 1}`: the Rust side reads the same file (`CONTRACT_JSON`). A
PNU is kept as its 법정동 code and its lot, `{"$pnu": [code, lot]}`, as the tests build it: the
synthetic 시도 97–99 are not the reserved 99999 PNU range a whole PNU in a tracked file must use.
`test_pairing_goldens` fails when the committed cases are not what this writes.
"""

from __future__ import annotations

import contextlib
import copy
import dataclasses
import functools
import hashlib
import io
import json
import re
import sys
import unittest
from datetime import date, datetime, timezone
from pathlib import Path
from typing import Any

TESTS_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(TESTS_DIR.parent / "jobs"))
sys.path.insert(0, str(TESTS_DIR))

import code_go_kr_legal_dong as cg  # noqa: E402
import legal_dong_code_change_pairs as pairs_job  # noqa: E402
import legal_dong_code_change_views as views  # noqa: E402

GOLDEN_DIR = (TESTS_DIR.parents[3] / "crates" / "publisher" / "foundation-publisher-silver" / "src"
              / "legal_dong_pairing_rules" / "golden")
TEST_MODULES = ("test_code_go_kr_legal_dong", "test_legal_dong_steward_inbox", "test_parcel_edition_pairs",
                "test_legal_dong_code_change_views", "test_lineage_review_queue")
RECORDED = {
    "pair_changes": (cg, "pair_changes"),
    "plan_derivation": (pairs_job, "plan_derivation"),
    "fold_steward_decisions": (pairs_job, "fold_steward_decisions"),
    "review_handoff": (pairs_job, "review_handoff"),
    "projection_document": (pairs_job, "projection_document"),
    "sigungu_crosswalk_view": (views, "sigungu_crosswalk_view"),
}
CONTRACT = cg.load_source_contract()
PNU = re.compile(r"\d{19}")
REAL_CODE = re.compile(r'"(?!9[789]|00)\d{10}"')
FROZEN_NOW = datetime(2099, 1, 2, tzinfo=timezone.utc)


class _FrozenClock(datetime):
    @classmethod
    def now(cls, tz: Any = None) -> datetime:  # type: ignore[override]
        return FROZEN_NOW if tz is not None else FROZEN_NOW.replace(tzinfo=None)


def encode(value: Any) -> Any:
    """JSON with the types named where JSON would lose them: a dataclass, a tuple, a set, a time."""

    if isinstance(value, dict) and value == CONTRACT:
        return {"$contract": 1}
    if dataclasses.is_dataclass(value) and not isinstance(value, type):
        return {"$type": type(value).__name__, **{f.name: encode(getattr(value, f.name)) for f in dataclasses.fields(value)}}
    if isinstance(value, datetime):
        return {"$datetime": datetime.isoformat(value)}
    if isinstance(value, date):
        return {"$date": value.isoformat()}
    if isinstance(value, tuple):
        return {"$tuple": [encode(v) for v in value]}
    if isinstance(value, (set, frozenset)):
        return {"$set": sorted((encode(v) for v in value), key=lambda v: json.dumps(v, sort_keys=True))}
    if isinstance(value, dict) or hasattr(value, "items"):
        return {str(k): encode(v) for k, v in value.items()}
    if isinstance(value, list):
        return [encode(v) for v in value]
    if isinstance(value, str) and PNU.fullmatch(value):
        return {"$pnu": [value[:10], value[10:]]}
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    raise TypeError(f"no golden form for {type(value).__name__}")


def record() -> dict[str, list[dict[str, Any]]]:
    """{function: its cases, ordered by case key}, from one run of the pairing tests."""

    calls: list[tuple[str, str, tuple[Any, ...], dict[str, Any]]] = []
    current = {"test": ""}
    originals = {name: getattr(module, attribute) for name, (module, attribute) in RECORDED.items()}

    def wrap(name: str) -> Any:
        @functools.wraps(originals[name])
        def recording(*args: Any, **kwargs: Any) -> Any:
            try:
                calls.append((name, current["test"], copy.deepcopy(args), copy.deepcopy(kwargs)))
            except TypeError:
                pass  # an argument that cannot be copied (a callable's closure): not a pure case
            return originals[name](*args, **kwargs)
        return recording

    class Result(unittest.TestResult):
        def startTest(self, test: unittest.TestCase) -> None:
            current["test"] = test.id().split(".", 1)[-1]
            super().startTest(test)

    clocks = {module: module.datetime for module in (cg, pairs_job)}
    for name, (module, attribute) in RECORDED.items():
        setattr(module, attribute, wrap(name))
    for module in clocks:
        module.datetime = _FrozenClock  # type: ignore[attr-defined]
    try:
        result = Result()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            unittest.defaultTestLoader.loadTestsFromNames(TEST_MODULES).run(result)
    finally:
        for name, (module, attribute) in RECORDED.items():
            setattr(module, attribute, originals[name])
    try:
        if result.errors or result.failures:
            raise SystemExit(f"the pairing tests failed under the recorder:\n{(result.errors + result.failures)[0][1]}")
        cases: dict[str, dict[str, Any]] = {}
        for name, test, args, kwargs in calls:
            try:
                case_input = {"args": encode(args), "kwargs": encode(kwargs)}
            except TypeError:
                continue
            key = hashlib.sha256(json.dumps([name, case_input], sort_keys=True).encode()).hexdigest()[:16]
            if key in cases:
                continue
            try:
                expected: dict[str, Any] = {"output": encode(originals[name](*copy.deepcopy(args), **copy.deepcopy(kwargs)))}
            except Exception as error:  # noqa: BLE001 - the refusal is the golden
                expected = {"raises": type(error).__name__, "message": str(error)}
            if not REAL_CODE.search(json.dumps([case_input, expected])):
                cases[key] = {"case": key, "function": name, "test": test, **case_input, **expected}
    finally:
        for module, clock in clocks.items():
            module.datetime = clock  # type: ignore[attr-defined]
    by_function: dict[str, list[dict[str, Any]]] = {}
    for key in sorted(cases):
        by_function.setdefault(cases[key]["function"], []).append(cases[key])
    return by_function


def render(entries: list[dict[str, Any]]) -> str:
    return "".join(json.dumps(entry, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n" for entry in entries)


def main(argv: list[str]) -> int:
    out = Path(argv[0]) if argv else GOLDEN_DIR
    out.mkdir(parents=True, exist_ok=True)
    for name, entries in record().items():
        (out / f"{name}.jsonl").write_text(render(entries), encoding="utf-8", newline="\n")
        print(f"{name}: {len(entries)}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
