"""스냅숏을 id 로 읽는 곳은 모두 그 자리에서 무엇이 그 스냅숏을 지키는지 말한다(root ADR-0338, SSOT 항목 11).

막는 위험(ADR-0001): 태그 없이 옛 스냅숏을 읽는 독자. 2026-10-29 감사에서 by-PNU 굽기의 고정 스냅숏
(ADR-0310)과 FLOOR 증인 스냅숏을 읽는 코드가 어떤 태그로도 지켜지지 않고, 적재 기록 만료 보호에 기대어
우연히 살아 있었다. 보호를 걷고 30일 보존을 되살리면, 태그 없는 독자는 다음 만료에 읽던 스냅숏을 잃는다.

선언은 읽는 자리에 있다. Rust 는 타입이다: 스냅숏 하나를 읽는 함수(`duckdb_parquet_stage::table_at` /
`rows_at`, `load_snapshot_manifest_list`)가 `lakehouse_infrastructure::PinnedSnapshot`(머리·독자 태그·
지켜지지 않는 이유)을 받으니 컴파일러가 모든 독자를 안다. 여기서는 그 함수를 거치지 않은 Rust 읽기가
없는지만 본다. Python·셸·SQL 은 읽는 줄(또는 바로 위 네 줄)에 `snapshot-pin: <태그|head|unkept>` 를 단다.
손으로 맞추던 계약의 독자 목록은 없다.
"""

from __future__ import annotations

import os
import re
import sys
import unittest
from collections import Counter
from pathlib import Path

JOBS = Path(__file__).resolve().parents[1] / "jobs"
PLATFORM = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(JOBS))

from lakehouse_maintenance import load_maintenance_contract  # noqa: E402

# A read of one snapshot by id or time, in Spark, Trino or the Rust catalog client. `AS OF VERSION`
# (a tag or branch being made) is not a read.
READ = re.compile(
    r'option\(\s*"(?:start-|end-)?snapshot-id"'
    r"|VERSION AS OF"
    r"|TIMESTAMP AS OF"
    r"|as-of-timestamp"
    r"|\.load_snapshot_manifest_list\("
    # DuckDB inside the publisher (root ADR-0559): a call of the one function that writes
    # `table AT (VERSION => id)` (duckdb_parquet_stage::table_at, table_at_in), not its definition.
    r"|(?<!fn )\btable_at(?:_in)?\("
    # The clause written by hand: tools/semgrep/rules/lakehouse-time-travel.yml refuses it, and it is
    # still counted here so that a read the rule's paths miss is not an undeclared one.
    r"|AT \(VERSION =>"
)
# The whole-table reader beside it (duckdb_parquet_stage::rows_at, root ADR-0622 open question 1) reads one
# snapshot by id through table_at, so its callers are readers too. Other functions share the name, so a bare
# call counts only in a file that imports this one.
ROWS_AT_QUALIFIED = re.compile(r"duckdb_parquet_stage::rows_at\(")
ROWS_AT_IMPORTED = re.compile(r"use [\w:]*duckdb_parquet_stage::(?:rows_at|\{[^}]*\brows_at\b[^}]*\});")
ROWS_AT_BARE = re.compile(r"(?<![\w:])rows_at\(")
# The one file that writes the clause: its callers are the readers, each declared for itself.
WRITER = "crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage.rs"
SOURCES = (".py", ".rs", ".sh", ".sql")
SKIPPED_DIRS = {"tests", "target", "node_modules", "__pycache__", ".venv"}


def is_test(path: Path) -> bool:
    return path.name.startswith("test_") or path.name.endswith("_tests.rs") or path.name == "tests.rs"


def reads_in(code: str) -> int:
    rows_at = len(ROWS_AT_BARE.findall(code)) if ROWS_AT_IMPORTED.search(code) else 0
    return len(READ.findall(code)) + len(ROWS_AT_QUALIFIED.findall(code)) + rows_at


def code_of(path: Path) -> str:
    text = path.read_text(encoding="utf-8", errors="replace")
    # A Rust file's own test module reads fixtures, not the lakehouse.
    return text.split("#[cfg(test)]", 1)[0] if path.suffix == ".rs" else text


def read_sites() -> Counter:
    found: Counter = Counter()
    for directory, subdirectories, files in os.walk(PLATFORM):
        subdirectories[:] = [name for name in subdirectories if name not in SKIPPED_DIRS and not name.startswith(".")]
        for name in files:
            path = Path(directory) / name
            if path.suffix not in SOURCES or is_test(path):
                continue
            relative = path.relative_to(PLATFORM).as_posix()
            count = 0 if relative == WRITER else reads_in(code_of(path))
            if count:
                found[relative] = count
    return found


# The typed readers: a Rust call of one of them carries its PinnedSnapshot, so the compiler holds it.
TYPED = re.compile(r"(?<!fn )\btable_at(?:_in)?\(|\.load_snapshot_manifest_list\(")
MARK = re.compile(r"snapshot-pin: (\S+)")
LOOK_BACK = 4


def unmarked_reads(path: str, code: str, kept_by: set[str]) -> list[str]:
    lines = code.splitlines()
    problems = []
    for index, line in enumerate(lines):
        if not READ.search(line):
            continue
        window = lines[max(0, index - LOOK_BACK):index + 1]
        marks = [mark for text in window for mark in MARK.findall(text)]
        if not marks:
            problems.append(f"{path}:{index + 1}: no snapshot-pin")
        elif marks[-1] not in kept_by:
            problems.append(f"{path}:{index + 1}: snapshot-pin {marks[-1]} is no reader tag, head or unkept")
    return problems


class SnapshotReadersArePinned(unittest.TestCase):
    def setUp(self) -> None:
        self.pins = load_maintenance_contract()["snapshot_expiry"]["reader_pins"]

    def test_every_snapshot_read_says_what_keeps_it(self) -> None:
        kept_by = {*self.pins["tags"], "head", "unkept"}
        problems = []
        for path in read_sites():
            code = code_of(PLATFORM / path)
            if path.endswith(".rs"):
                untyped = len(READ.findall(code)) - len(TYPED.findall(code))
                if untyped:
                    problems.append(f"{path}: {untyped} snapshot read(s) not through a PinnedSnapshot reader")
            else:
                problems.extend(unmarked_reads(path, code, kept_by))
        self.assertEqual(
            problems, [],
            "a snapshot read by id says what keeps the snapshot: in Rust through a reader that takes a "
            "PinnedSnapshot, elsewhere a `snapshot-pin: <reader tag|head|unkept>` on or just above the line "
            "(an unkept one says why nothing has to keep it)")

    def test_the_contract_names_the_tags_the_code_makes(self) -> None:
        import gold_incremental

        tags = self.pins["tags"]
        self.assertIn(gold_incremental.INPUT_TAG_PREFIX, tags)
        self.assertIn(gold_incremental.BUILD_TAG, tags)
        pins = (PLATFORM / "crates/publisher/foundation-publisher-by-pnu/src/by_pnu_serving_pins.rs").read_text(
            encoding="utf-8")
        for prefix in ("served-", "baking-"):
            self.assertIn(prefix, tags)
            self.assertIn(f'format!("{prefix}{{}}-"', pins, f"the Rust pins no longer make {prefix} tags")

    def test_the_scan_sees_each_kind_of_read(self) -> None:
        for line in ('spark.read.format("iceberg").option("snapshot-id", s)',
                     "SELECT * FROM t VERSION AS OF 1", "r2.t FOR VERSION AS OF 1",
                     "catalog.load_snapshot_manifest_list(table, id)",
                     '.option( "start-snapshot-id", a)', "FROM lakehouse.silver.t AT (VERSION => 1)",
                     "let pinned = table_at(contract.table_name, head);",
                     "crate::duckdb_parquet_stage::table_at_in(catalog, table, pin)"):
            self.assertTrue(READ.search(line), line)
        self.assertEqual(unmarked_reads("x.py", "# snapshot-pin: head\nspark.sql('SELECT * FROM t VERSION AS OF 1')",
                                        {"head"}), [])
        self.assertTrue(unmarked_reads("x.py", "spark.sql('SELECT * FROM t VERSION AS OF 1')", {"head"}))
        self.assertTrue(unmarked_reads("x.py", '# snapshot-pin: kept\nx.option("snapshot-id", s)', {"head"}))
        for line in ("ALTER TABLE t CREATE TAG `x` AS OF VERSION 1", '{"snapshot-id": head}',
                     "pub fn table_at(table: &str, snapshot: i64) -> String {", "/// [`table_at`] in the catalog"):
            self.assertFalse(READ.search(line), line)


if __name__ == "__main__":
    unittest.main()
