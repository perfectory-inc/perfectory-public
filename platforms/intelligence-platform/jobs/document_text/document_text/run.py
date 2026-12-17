"""One run: plan the unread hashes, extract each, write the contract's output rows.

    python -m document_text.run --index index.jsonl --done done.txt --media DIR --out DIR

`--index` holds rows of the attachment index (the contract's `inputs.attachment_index.columns`),
`--done` the hashes the run is not to read (the planner already left them out), `--media` the bytes as
`<sha256>.<media_format>`. The run writes `document_text_outcome.jsonl`,
`document_text_page.jsonl` and `summary.json` (per format: documents, outcomes, pages, seconds;
the peak memory of the run and of its tool processes, the documents the memory cap ended).

The run exits 1 after writing every row when the memory cap ended a document, or when it could not
read the cgroup's OOM-kill count it marks those by (root ADR-0593): either way the unit fails after
its append, so the cap has an owner.
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path

from .extract import Result
from .pages import Page
from .plan import plan

CONTRACT = Path(__file__).resolve().parents[3] / "config" / "document-extraction.contract.json"


# Each document is read by its own worker process (document_text/worker.py).
WORKER = (sys.executable, "-m", "document_text.worker")


def extract_isolated(source: Path, media_format: str, settings: dict, scratch: Path) -> Result:
    """`extract` in a worker process: a worker killed for memory (or any other way) is that
    document's `failed` outcome, and the run goes on to the next one."""
    config, out = scratch / "settings.json", scratch / "result.json"
    config.write_text(json.dumps(settings), encoding="utf-8")
    out.unlink(missing_ok=True)
    try:
        done = subprocess.run([*WORKER, str(source), media_format, str(config), str(out)], stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=settings["run_time_budget_seconds"], check=False)
    except subprocess.TimeoutExpired as error:
        return Result("failed", error=f"timeout after {error.timeout}s: worker")
    if done.returncode != 0 or not out.exists():
        reason = f"worker killed by signal {-done.returncode}" if done.returncode < 0 else f"worker exit {done.returncode}"
        tail = (done.stderr or b"").decode("utf-8", "replace").strip().splitlines()[-1:]
        return Result("failed", error=" ".join([reason, *tail]))
    data = json.loads(out.read_text(encoding="utf-8"))
    return Result(data["outcome"], [Page(**page) for page in data["pages"]], data["ocr_page_count"], data["error"])


def load_contract(path: Path = CONTRACT) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def outcome_row(contract: dict, doc, result, elapsed_ms: int, at: str) -> dict:
    row = {
        "sha256": doc.sha256,
        "extractor_version": contract["document_text"]["extractor_version"],
        "media_format": doc.media_format,
        "outcome": result.outcome,
        "page_count": len(result.pages),
        "ocr_page_count": result.ocr_page_count,
        "char_count": result.char_count,
        "error": result.error,
        "elapsed_ms": elapsed_ms,
        "extracted_at_utc": at,
    }
    assert list(row) == contract["outputs"]["document_text_outcome"]["columns"]
    return row


def page_rows(contract: dict, doc, result) -> list[dict]:
    version = contract["document_text"]["extractor_version"]
    columns = contract["outputs"]["document_text_page"]["columns"]
    rows = []
    for page in result.pages:
        row = {
            "sha256": doc.sha256,
            "extractor_version": version,
            "page_number": page.page_number,
            "char_start": page.char_start,
            "char_end": page.char_end,
            "method": page.method,
            "text": page.text,
        }
        assert list(row) == columns
        rows.append(row)
    return rows


# The container's own cgroup (Docker gives it a private cgroup namespace; ai-server: cgroup v2,
# CgroupnsMode private): the kernel counts each OOM kill under the image's memory cap here. The mark
# assumes one document at a time, as the run reads them: a kill while two ran would mark both.
MEMORY_EVENTS = Path("/sys/fs/cgroup/memory.events")
MEMORY_KILL_MARK = "memory cap: "


def oom_kills(path: Path) -> int | None:
    """The cgroup's OOM-kill count, or None where there is none to read (not the image)."""
    try:
        text = path.read_text(encoding="ascii")
    except OSError:
        return None
    for line in text.splitlines():
        name, _, value = line.partition(" ")
        if name == "oom_kill":
            return int(value)
    return None


def mark_memory_kill(result: Result, before: int | None, after: int | None) -> bool:
    """A failed document during which the cap killed a process is the cap's outcome, not the
    document's: its error says so, so that the planner reads it again (root ADR-0593)."""
    if result.outcome != "failed" or before is None or after is None or after <= before:
        return False
    if not (result.error or "").startswith(MEMORY_KILL_MARK):
        result.error = MEMORY_KILL_MARK + (result.error or "")
    return True


def peak_memory_mib() -> dict:
    try:
        import resource
    except ImportError:  # not Linux: the measurement is only meaningful in the image
        return {}
    return {
        "self": resource.getrusage(resource.RUSAGE_SELF).ru_maxrss // 1024,
        "largest_child": resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // 1024,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--index", type=Path, required=True)
    parser.add_argument("--done", type=Path)
    parser.add_argument("--media", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--contract", type=Path, default=CONTRACT)
    parser.add_argument("--memory-events", type=Path, default=MEMORY_EVENTS)
    args = parser.parse_args(argv)

    contract = load_contract(args.contract)
    settings = contract["document_text"]
    rows = [json.loads(line) for line in args.index.read_text(encoding="utf-8").splitlines() if line.strip()]
    done = set(args.done.read_text(encoding="utf-8").split()) if args.done else set()
    docs = plan(rows, done, limit=settings["per_run_limit"])

    args.out.mkdir(parents=True, exist_ok=True)
    by_format: dict[str, dict] = defaultdict(lambda: {"documents": 0, "pages": 0, "seconds": 0.0, "outcomes": defaultdict(int)})
    memory_killed = 0
    counter_read = True
    started = time.monotonic()
    with (args.out / "document_text_outcome.jsonl").open("w", encoding="utf-8") as outcomes, (
        args.out / "document_text_page.jsonl"
    ).open("w", encoding="utf-8") as pages, tempfile.TemporaryDirectory(prefix="document-text-run-") as scratch:
        for doc in docs:
            if time.monotonic() - started >= settings["run_time_budget_seconds"]:
                break  # unread documents have no outcome, so the next run plans them
            source = args.media / f"{doc.sha256}.{doc.media_format}"
            t0 = time.monotonic()
            kills_before = oom_kills(args.memory_events)
            counter_read = counter_read and kills_before is not None
            result = extract_isolated(source, doc.media_format, settings, Path(scratch))
            elapsed = time.monotonic() - t0
            memory_killed += mark_memory_kill(result, kills_before, oom_kills(args.memory_events))
            # A failed document has no pages: a document read again must not leave an older run's
            # pages or facts current (root ADR-0593 §3).
            assert result.outcome != "failed" or not result.pages
            at = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
            outcomes.write(json.dumps(outcome_row(contract, doc, result, int(elapsed * 1000), at), ensure_ascii=False) + "\n")
            for row in page_rows(contract, doc, result):
                pages.write(json.dumps(row, ensure_ascii=False) + "\n")
            # A stopped run keeps every document it finished (a 60-page scan takes ~12 minutes).
            pages.flush()
            outcomes.flush()
            stats = by_format[doc.media_format]
            stats["documents"] += 1
            stats["pages"] += len(result.pages)
            stats["seconds"] += elapsed
            stats["outcomes"][result.outcome] += 1
            print(f"{doc.media_format}\t{result.outcome}\t{len(result.pages)}p\t{elapsed:.1f}s\t{doc.sha256[:12]}\t{result.error or ''}", file=sys.stderr, flush=True)

    summary = {
        "extractor_version": settings["extractor_version"],
        "planned": len(docs),
        "read": sum(stats["documents"] for stats in by_format.values()),
        "run_seconds": round(time.monotonic() - started, 1),
        "peak_memory_mib": peak_memory_mib(),
        # Read again by a later run; any at all fails the unit after the append, so the cap has an owner.
        "memory_killed": memory_killed,
        "memory_kill_counter": counter_read or not docs,
        "by_format": {
            fmt: {**stats, "seconds": round(stats["seconds"], 1), "outcomes": dict(stats["outcomes"])}
            for fmt, stats in sorted(by_format.items())
        },
    }
    (args.out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(summary, ensure_ascii=False))
    return 1 if memory_killed or not summary["memory_kill_counter"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
