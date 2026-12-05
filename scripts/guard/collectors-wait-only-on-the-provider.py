#!/usr/bin/env python3
"""No collector waits a fixed time between provider requests (root ADR-0629).

The incident it prevents: on 2026-12-01 the Onbid catch-up on AWS took 6,212 s for 105 MB, and the
scheduled daily runs took 3 h 13 m to 3 h 28 m, because every call waited a fixed 500 ms
(`request_spacing_ms`, a guess from 2026-10-19 that nobody measured): 5,733 calls spent at least
2,867 s waiting (measured by W101c). The same spacing had made a run outlive its unit on 2026-10-26
(about 7,600 owed calls at 0.5 s). Every collector now asks at its provider API's adaptive rate
(`outbound_http_infrastructure::ProviderRate`, the AWS SDK's adaptive retry mode): it waits only when
the provider's answers say so.

A file is refused when it holds either shape:

- collector Rust code (a `*collect*` or `*onbid*` module of the outbox publisher, the collection
  publisher crate, the collection crates; test files excepted) that sleeps or spaces requests by
  itself: `sleep(`, `sleep_until(`, `thread::sleep`, `ProviderRequestSpacing`, `wait_before_request`;
- a source contract (`infra/lakehouse/contracts/*.json`) with a key naming a spacing.

The shared pace (`crates/technical/foundation-provider-pace`) and the HTTP retry executor
(`crates/technical/outbound-http-infrastructure`) live
outside these paths. `tools/ci/fixed-provider-spacing.baseline.json` lists the files that still hold
one, each with why and what removes it. It only shrinks: a listed file that no longer holds one fails
as stale.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/dags"))
from redact import redact  # noqa: E402

BASELINE = "tools/ci/fixed-provider-spacing.baseline.json"
PUBLISHER = "platforms/foundation-platform/services/foundation-outbox-publisher/src"
COLLECTION_PUBLISHER = "platforms/foundation-platform/crates/publisher/foundation-publisher-collection/src"
COLLECTION_CRATES = "platforms/foundation-platform/crates/collection"
CONTRACTS = "platforms/foundation-platform/infra/lakehouse/contracts"
RUST_SCOPE = re.compile(
    rf"^({re.escape(PUBLISHER)}/[^/]*(collect|onbid)[^/]*(/.*)?\.rs"
    rf"|{re.escape(COLLECTION_PUBLISHER)}/.*\.rs"
    rf"|{re.escape(COLLECTION_CRATES)}/[^/]+/src/.*\.rs)$"
)
TEST_FILE = re.compile(r"(^|/)(tests?\.rs|tests/.*|[^/]*_tests?\.rs)$")
CONTRACT_SCOPE = re.compile(rf"^{re.escape(CONTRACTS)}/[^/]+\.json$")
RUST_SHAPES = (
    (re.compile(r"\bsleep(_until)?\s*\("), "a sleep"),
    (re.compile(r"\bthread::sleep\b"), "a thread sleep"),
    (re.compile(r"\bProviderRequestSpacing\b"), "a fixed request spacing"),
    (re.compile(r"\bwait_before_request\b"), "a fixed request spacing"),
)
CONTRACT_KEY = re.compile(r'"([A-Za-z0-9_]*spacing[A-Za-z0-9_]*)"\s*:', re.IGNORECASE)
LINE_COMMENT = re.compile(r"//.*$")


def rust_shapes(text: str) -> list[str]:
    """The fixed waits collector code holds, described; comments are not code."""

    found: list[str] = []
    for line in text.splitlines():
        code = LINE_COMMENT.sub("", line)
        for pattern, label in RUST_SHAPES:
            if pattern.search(code) and label not in found:
                found.append(label)
    return found


def contract_shapes(text: str) -> list[str]:
    """The spacing keys a contract names."""

    return [f"the key {key}" for key in sorted(set(CONTRACT_KEY.findall(text)))]


def tracked(root: Path) -> list[str]:
    """Every tracked file in scope (the index's files)."""

    result = subprocess.run(["git", "-C", str(root), "ls-files", "-z", "--cached", "--",
                             PUBLISHER, COLLECTION_PUBLISHER, COLLECTION_CRATES, CONTRACTS],
                            capture_output=True, check=False)
    if result.returncode != 0:
        raise SystemExit(f"git ls-files failed: {redact(result.stderr)}")
    paths = [p for p in result.stdout.decode("utf-8").split("\0") if p]
    return [p for p in paths
            if (RUST_SCOPE.match(p) and not TEST_FILE.search(p)) or CONTRACT_SCOPE.match(p)]


def main(argv: list[str]) -> int:
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    root = Path(argv[1] if len(argv) > 1 else Path(__file__).resolve().parents[2])
    baseline_doc = json.loads((root / BASELINE).read_text(encoding="utf-8"))
    allowed = {entry["path"]: entry for entry in baseline_doc["files"]}
    problems = []
    for entry in allowed.values():
        if not (str(entry.get("reason", "")).strip() and str(entry.get("removed_by", "")).strip()):
            problems.append(f"{BASELINE}: {entry['path']} names no reason or removed_by")
    holding = set()
    for path in tracked(root):
        try:
            text = (root / path).read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError):
            continue
        shapes = contract_shapes(text) if path.endswith(".json") else rust_shapes(text)
        if not shapes:
            continue
        holding.add(path)
        if path not in allowed:
            problems.append(f"{path}: {', '.join(shapes)}; a collector waits only on the provider's "
                            "answers (outbound_http_infrastructure::ProviderRate, root ADR-0629)")
    for path in sorted(set(allowed) - holding):
        problems.append(f"{BASELINE}: {path} holds no fixed wait any more; remove it from the list")
    if problems:
        print("FAIL collectors-wait-only-on-the-provider:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    print(f"OK collectors-wait-only-on-the-provider (baseline {len(allowed)})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
