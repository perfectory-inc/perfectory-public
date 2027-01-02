#!/usr/bin/env python3
"""CI refuses a declared table's column change the Lakekeeper reconciler cannot make (2026-12-10
addendum). Synthetic tables only."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("lakekeeper_migration_check", ROOT / "scripts/ci/lakekeeper-migration-check.py")
check = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)

TABLE = "silver.synthetic_prices"


def contract(*columns: tuple[str, bool], logical_type: str = "string") -> dict:
    return {TABLE: {"columns": [{"name": name, "logical_type": logical_type, "required": required}
                                for name, required in columns]}}


BASE = contract(("key", True), ("price", False))


def judge(head: dict, base_rebuild: dict | None = None, head_rebuild: dict | None = None,
          migrated: set[str] | None = None) -> list[str]:
    return check.refusals(BASE, head, base_rebuild or {}, head_rebuild or {}, {TABLE}, migrated or set())


class TheReconcilersStep(unittest.TestCase):
    def test_an_unchanged_table_and_optional_columns_at_their_declared_place_pass(self):
        self.assertEqual(judge(BASE), [])
        self.assertEqual(judge(contract(("key", True), ("price", False), ("row_state", False))), [])
        # A column between two live ones is a schema of the same field ids and a new one (W138: the bridge's method).
        self.assertEqual(judge(contract(("key", True), ("row_state", False), ("price", False))), [])
        self.assertEqual(judge(contract(("method", False), ("key", True), ("price", False), ("row_state", False))), [])

    def test_a_required_column_made_optional_passes(self):
        # Addendum 4 (W121g): the unit price's dong_name and ho_name became optional; Iceberg's makeColumnOptional.
        self.assertEqual(judge(contract(("key", False), ("price", False))), [])
        self.assertEqual(judge(contract(("key", False), ("price", False), ("row_state", False))), [])
        self.assertEqual(len(judge(contract(("key", False), ("price", False), logical_type="long"))), 1)

    def test_any_other_column_change_is_refused_since_a_rebuild_keeps_the_schema(self):
        # 2026-12-15 addendum 5: a rebuild is built on a branch of the same table, so no rebuild id lets one through.
        changes = {
            "required": contract(("key", True), ("price", False), ("row_state", True)),
            "reordered": contract(("price", False), ("key", True)),
            "nested": {TABLE: {"columns": [{"name": "key", "logical_type": "string", "required": True},
                                           {"name": "codes", "logical_type": "array<string>", "required": False},
                                           {"name": "price", "logical_type": "string", "required": False}]}},
            # Removed while read (judge's read=None: every removed column is read).
            "removed": contract(("key", True)),
            "renamed": contract(("key", True), ("amount", False)),
            "retyped": contract(("key", True), ("price", False), logical_type="long"),
            "now required": contract(("key", True), ("price", True)),
        }
        for name, head in changes.items():
            with self.subTest(change=name):
                self.assertEqual(len(judge(head)), 1)
                self.assertEqual(len(judge(head, {TABLE: "2099-01-01"}, {TABLE: "2099-01-01"})), 1)
                self.assertEqual(len(judge(head, {TABLE: "2099-01-01"}, {TABLE: "2099-01-02"})), 1)
                self.assertEqual(len(judge(head, {}, {TABLE: "2099-01-01"})), 1)

    def test_a_declared_rename_passes_with_the_layout_that_reads_the_column(self):
        named = {TABLE: {"key": "address"}}
        for table in (TABLE, f"{TABLE}__current"):
            base = {table: {**BASE[TABLE], "sort_order": ["key"]}}
            head = {table: {**contract(("address", True), ("price", False))[TABLE], "sort_order": ["address"]}}
            self.assertEqual(check.refusals(base, head, {}, {}, {table}, set(), renamed=named), [])
            self.assertTrue(check.refusals(base, head, {}, {}, {table}, set()))
            # Renamed by an earlier deploy, the entry still there: nothing to judge.
            self.assertEqual(check.refusals(head, head, {}, {}, {table}, set(), renamed=named), [])

    def test_a_column_is_removed_when_nothing_reads_it_and_no_partition_does(self):
        # 2026-12-18 addendum 6: Iceberg's deleteColumn (the real transaction Gold's 본번 group column).
        nothing, still = (lambda column, table: []), (lambda column, table: ["reader.rs"])
        removed = contract(("key", True))
        self.assertEqual(check.refusals(BASE, removed, {}, {}, {TABLE}, set(), read=nothing), [])
        self.assertEqual(len(check.refusals(BASE, removed, {}, {}, {TABLE}, set(), read=still)), 1)
        # A rename is a removal and an addition: the old column's values are not carried.
        renamed = contract(("key", True), ("amount", False))
        self.assertEqual(check.refusals(BASE, renamed, {}, {}, {TABLE}, set(), read=nothing), [])
        laid_out = {TABLE: {**BASE[TABLE], "partition_spec": ["truncate(2, price)"]}}
        self.assertEqual(len(check.refusals(laid_out, removed, {}, {}, {TABLE}, set(), read=nothing)), 1)
        # The order gives it up first.
        ordered = {TABLE: {**BASE[TABLE], "sort_order": ["key", "price"]}}
        self.assertEqual(check.refusals(ordered, removed, {}, {}, {TABLE}, set(), read=nothing), [])
        without_key = contract(("price", False))
        self.assertEqual(check.refusals(BASE, without_key, {}, {}, {TABLE}, set(), read=nothing), [])
        self.assertEqual(len(check.refusals(BASE, without_key, {}, {}, {TABLE}, set(), read=still)), 1)
        self.assertEqual(len(check.refusals(BASE, contract(("price", False), ("key", True)), {}, {}, {TABLE}, set(),
                                            read=nothing)), 1)

    def test_a_reader_is_a_code_file_or_definition_that_names_the_column(self):
        # The name is joined here, so this file does not name it.
        self.assertIn("scripts/ci/lakekeeper-migration-check.py", check.readers(ROOT, "READER_FILES"))
        self.assertEqual(check.readers(ROOT, "synthetic_" + "column_nothing_names"), [])

    def test_a_migration_and_a_test_read_no_column(self):
        named = "synthetic_mark"
        reads = ["services/a/src/load.rs", "web/src/list.ts", "jobs/test.py"]
        others = ["platforms/a/migrations/1_mark.sql", "crates/a/tests/rows.rs", "crates/a/tests/it/rows.rs",
                  "services/a/src/load/tests.rs", "scripts/test_load.py", "web/src/list.test.ts", "web/src/list.test.tsx",
                  "web/e2e/list.spec.ts"]
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            for path in (*reads, *others):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text(named, encoding="utf-8")
            for command in (["init", "-q"], ["-c", "core.autocrlf=false", "add", "."]):
                subprocess.run(["git", *command], cwd=root, check=True, capture_output=True)
            self.assertEqual(sorted(check.readers(root, named)), sorted(reads))

    def test_a_name_another_table_has_is_asked_with_the_table(self):
        asked = []

        def read(column, table):
            asked.append((column, table))
            return []

        removed, other = contract(("key", True)), {"silver.synthetic_others": BASE[TABLE]}
        check.refusals(BASE, removed, {}, {}, {TABLE}, set(), read=read)
        check.refusals({**BASE, **other}, {**removed, **other}, {}, {}, {TABLE}, set(), read=read)
        self.assertEqual(asked, [("price", None), ("price", TABLE)])

    def test_the_table_and_the_column_are_read_together(self):
        said = {
            "folder.yaml": "reads:\n  prices: {table: silver.synthetic_prices, columns: [key, mark]}\n",
            "step.yaml": "steps:\n  one: {reads: {prices: {table: silver.synthetic_prices, columns: [mark]}}}\n",
            "written.yaml": "reads:\n  prices: {table: silver.synthetic_prices, columns: [key], as_written: [mark]}\n",
            "table.yaml": "table: silver.synthetic_prices\ncolumns:\n  mark: {range: [0, null]}\n",
            "query.sql": "SELECT mark\nFROM silver.synthetic_prices\n",
            "lane.json": '{"gold_table": "silver.synthetic_prices", "columns": ["mark"]}',
            "row.rs": 'fn of(row: &Row) -> Text {\n    text(row, "mark").context("a silver.synthetic_prices row")\n}\n',
            "stage.rs": 'const READ: Read = Read {\n    table: &SYNTHETIC,\n    sql: r#"\nSELECT mark, "a"\n"#,\n};\n',
            "branch.py": 'def of(name):\n    if name == "mark":\n        return "silver.synthetic_prices"\n',
            "value.rs": 'fn of(row: &Row) -> Json {\n    json!({"of": "silver.synthetic_prices", "as": row["mark"]})\n}\n',
            "ask.py": 'def ask():\n    return """\nSELECT mark\nFROM silver.synthetic_prices__current"""\n',
        }
        apart = {
            "folder.yaml": "reads:\n  prices: {table: silver.synthetic_prices, columns: [key]}\n"
                           "  others: {table: silver.others, columns: [mark]}\n"
                           "  files: {bronze: synthetic__answers, columns: [mark]}\n",
            "table.yaml": "table: silver.synthetic_prices\ncolumns:\n  key: {range: [0, null]}\n"
                          "reads:\n  others: {table: silver.others, columns: [mark]}\n",
            "query.sql": "-- the mark of silver.synthetic_prices\nSELECT mark FROM silver.others\n",
            "lane.json": '{"mark": 1, "gold_table": "silver.synthetic_prices", "purpose": "a mark of it"}',
            "comment.rs": 'fn of(row: &Row) -> Text {\n    // its "mark"\n    row.mark(\'"\', "silver.synthetic_prices")\n}\n',
            "text.rs": 'fn row() -> Row {\n    Row::of("silver.synthetic_prices", "{\\"mark\\":1}", "a-mark")\n}\n',
            "key.rs": 'fn report() -> Json {\n    json!({\n        "of": "silver.synthetic_prices",\n'
                      '        "mark": if new { "loaded" } else { "held" },\n    })\n}\n',
            "items.rs": 'const TABLE: &Table = &SYNTHETIC;\n\nfn of(row: &Row) -> Text {\n    text(row, "mark")\n}\n',
            "note.py": 'TABLE = "silver.synthetic_prices"  # its "mark"\nMARK = "mark"\n',
        }
        names = {TABLE, f"{TABLE}__current", "SYNTHETIC"}
        for files, expected in ((said, True), (apart, False)):
            for path, text in files.items():
                with self.subTest(path=path, together=expected):
                    self.assertEqual(check.together(path, text, names, "mark"), expected)

    def test_a_change_of_the_rule_its_rows_pile_up_under_takes_a_rebuild(self):
        # #2204's step: an editions table became a latest-per-key one with a removal column; the rows it held were one
        # full copy per edition, not versions.
        head = contract(("key", True), ("price", False), ("row_state", False))
        BASE[TABLE]["row_versions"] = {"kind": "editions", "edition_column": "edition", "per": [], "read": "newest"}
        head[TABLE]["row_versions"] = {"kind": "latest_per_key"}
        head[TABLE]["current_row_latest"] = {"key": ["key"], "newest_first": ["edition"], "removal_column": "row_state"}
        try:
            self.assertEqual(len(judge(head)), 1)
            self.assertEqual(judge(head, {}, {TABLE: "2099-01-01"}), [])
            reader = {**BASE[TABLE], "row_versions": {**BASE[TABLE]["row_versions"], "read": "all"}}
            self.assertEqual(judge({TABLE: reader}), [])
        finally:
            del BASE[TABLE]["row_versions"]

    def test_an_undeclared_table_is_not_judged_and_a_new_table_is_made_as_it_is(self):
        moved = contract(("key", True))
        self.assertEqual(check.refusals(BASE, moved, {}, {}, set(), set()), [])
        self.assertEqual(check.refusals({}, moved, {}, {}, {TABLE}, set()), [])

    def test_a_table_the_catalog_did_not_hold_is_made_new_whatever_its_name_meant_before(self):
        # A takeover: the versions table takes the Basin Gold's name, whose old contract had other columns.
        moved = contract(("key", True))
        self.assertEqual(check.refusals(BASE, moved, {}, {}, {TABLE}, set(), held=set()), [])
        self.assertEqual(len(check.refusals(BASE, moved, {}, {}, {TABLE}, set(), held={TABLE})), 1)

    def test_a_new_rebuild_needs_a_writer_that_publishes_it(self):
        rebuilt = {TABLE: "2099-01-02"}
        self.assertEqual(check.refusals(BASE, BASE, {}, rebuilt, {TABLE}, set(), published={TABLE}), [])
        self.assertEqual(len(check.refusals(BASE, BASE, {}, rebuilt, {TABLE}, set(), published=set())), 1)
        # One the apply already started is not judged again.
        self.assertEqual(check.refusals(BASE, BASE, rebuilt, rebuilt, {TABLE}, set(), published=set()), [])

    def test_a_writer_publishes_when_it_is_a_whole_aws_load_with_the_tables_data_contract(self):
        declaration = {"lanes": {"load": {"write": [TABLE, "silver.no_contract"]}, "files": {"write": ["silver.f"]},
                                 "beat": {"write": ["silver.b"]}, "host": {"write": ["silver.h"]}}}
        platform = {"collect": {"lanes": {"load": {"started_by": "inputs"},
                                          "files": {"started_by": "inputs", "files": {}},
                                          "beat": {"started_by": "beat"}}}}
        self.assertEqual(check.publishers(declaration, platform, {TABLE, "silver.f", "silver.b", "silver.h"}), {TABLE})

    def test_a_rebuild_names_a_declared_table_and_never_migrated_state(self):
        self.assertEqual(len(check.refusals(BASE, BASE, {}, {"silver.not_declared": "2099-01-01"}, {TABLE}, set())), 1)
        self.assertEqual(len(judge(BASE, {}, {TABLE: "2099-01-01"}, migrated={TABLE})), 1)


class ThisTree(unittest.TestCase):
    def test_with_no_base_nothing_is_judged(self):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(check.main(["--base", ""]), 0)
            self.assertEqual(check.main(["--base", "0" * 40]), 0)
        self.assertIn("nothing judged", out.getvalue())

    @unittest.skipUnless((ROOT / check.DECLARATION).exists(), "the declaration is generated (generate-declared.sh)")
    def test_what_the_catalog_held_at_a_commit_is_its_declarations_tables(self):
        # Read from the commit's definitions; HEAD's must be the generated declaration's, or the reading is wrong.
        declared = set(__import__("json").loads((ROOT / check.DECLARATION).read_text(encoding="utf-8"))["tables"])
        status = subprocess.run(["git", "status", "--porcelain", "--", check.JOB_DEFINITIONS, check.DATASETS], cwd=ROOT,
                                capture_output=True, text=True, check=True).stdout
        if status.strip():
            self.skipTest("the definitions differ from HEAD")
        self.assertEqual(check.held_at(ROOT, "HEAD"), declared)

    @unittest.skipUnless((ROOT / check.DECLARATION).exists(), "the declaration is generated (generate-declared.sh)")
    def test_this_tree_against_its_own_head_refuses_nothing(self):
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True,
                              check=True).stdout.strip()
        with contextlib.redirect_stdout(io.StringIO()) as out:
            self.assertEqual(check.main(["--base", head]), 0)
        self.assertIn("0 refused", out.getvalue())


if __name__ == "__main__":
    unittest.main()
