"""A Gold commit records the code that built it, and a code change is published by key (root ADR-0321).

The code version covers the symbols the producer's call graph reaches, at any depth, and the
contracts they name, but not a comment, a docstring, an annotation, a function the producer never
reaches, or a module the contract declares as plumbing. The planner rebuilds when the version
recorded beside the current Gold's pins differs, and publishes that build by its changed keys.
Fixture modules are synthetic.
"""
import hashlib
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "jobs"))
import pyspark_import_stub  # noqa: F401,E402  Import-only PySpark stub.
import gold_code_version as code  # noqa: E402
import gold_rebuild as rebuild  # noqa: E402

ENTRY = {"producer": "fixture", "producer_arguments": [], "max_row_loss_fraction": 0.01,
         "incremental": {"max_changed_key_fraction": 0.3, "parity_sample_keys": 10, "reason": "fixture"}}
INPUTS = (("silver.a",), {}, "silver.a")
PINS = {"silver.a": "11"}


def snap(snapshot_id, parent, operation="append", added=1, **summary):
    return {"snapshot_id": snapshot_id, "parent_id": parent, "committed_at": "2026-01-01T00:00:00Z",
            "operation": operation, "summary": {"added-records": str(added), **summary}}


def gold(version):
    summary = {"total-records": "1000", rebuild.SOURCE_SNAPSHOTS_PROPERTY: json.dumps(PINS)}
    if version is not None:
        summary[code.PROPERTY] = version
    # A compaction after the build carries no record; the plan reads through it.
    return {"head": "91", "snapshots": [snap("90", None, "overwrite", 10, **summary),
                                        snap("91", "90", "replace", 10)], "row_count": 1000}


def silver(*ids):
    return {"silver.a": {"head": ids[-1], "snapshots": [snap(i, ids[n - 1] if n else None)
                                                        for n, i in enumerate(ids)]}}


PRODUCER = '''"""Doc."""
import helper

# The proof tables are not the contract's table, so admit_write treats them as staging (root ADR-0286).
CONTRACT = "gold.parcel_panel"


def main():
    from deep import f
    return f() + helper.LIMIT


def cli_only():
    return helper.other()


if __name__ == "__main__":
    main()
'''
HELPER = 'CONTRACT = "rules.contract.json"\nLIMIT = len(CONTRACT)\n\n\ndef other():\n    return 3\n'
DEEP = "def f():\n    return g()\n\n\ndef g():\n    return 1\n\n\ndef unused():\n    return 9\n"


class Tree:
    """A synthetic jobs directory and contracts directory."""

    def __init__(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name)
        self.jobs, self.contracts = self.root / "jobs", self.root / "contracts"
        self.jobs.mkdir()
        self.contracts.mkdir()

    def write(self, path, text):
        (self.root / path).write_text(text, encoding="utf-8")
        return self

    def version(self, plumbing=None, scoped=None, table="gold.t", inputs=("silver.a",), symbols=None):
        return code.value("producer", {"plumbing": plumbing or {}, "plumbing_symbols": symbols or {},
                                       "scoped": scoped or {}}, table, inputs,
                          jobs=self.jobs, contract_dirs=(self.contracts,), root=self.root)

    def parts(self, **kwargs):
        return set(json.loads(self.version(**kwargs))["parts"])


def fixture_tree(test):
    tree = (Tree().write("jobs/producer.py", PRODUCER).write("jobs/helper.py", HELPER).write("jobs/deep.py", DEEP)
            .write("jobs/planner.py", "X = 1\n").write("jobs/unrelated.py", "Y = 1\n")
            .write("contracts/rules.contract.json", '{"a": 1, "b": 2}'))
    test.addCleanup(tree.dir.cleanup)
    return tree


class Version(unittest.TestCase):
    def test_it_covers_the_reached_symbols_at_any_depth_and_the_contracts_they_name(self):
        parts = fixture_tree(self).parts()
        for reached in ("jobs/producer.py::<module>", "jobs/producer.py::main", "jobs/deep.py::f", "jobs/deep.py::g",
                        "jobs/helper.py::LIMIT", "jobs/helper.py::CONTRACT", "contracts/rules.contract.json"):
            self.assertIn(reached, parts)
        for unreached in ("jobs/producer.py::cli_only", "jobs/helper.py::other", "jobs/deep.py::unused"):
            self.assertNotIn(unreached, parts)
        self.assertFalse({p for p in parts if p.startswith(("jobs/unrelated.py", "jobs/planner.py"))})

    def test_a_refactor_that_cannot_change_a_row_is_not_a_code_change(self):
        tree = fixture_tree(self)
        before = tree.version()
        # Comments, docstrings, formatting, annotations, key order, a function nothing reaches, a new
        # function, and the body of another entry point of the same modules.
        tree.write("jobs/producer.py", PRODUCER.replace('"""Doc."""', '"""Other doc."""\n# why')
                   .replace("def main():", "def main() -> int:\n    \"\"\"Says what.\"\"\"")
                   .replace("return helper.other()", "return helper.other() + 1"))
        tree.write("jobs/helper.py", HELPER.replace("return 3", "return 4") + "\n\ndef added(x: int) -> int:\n    return x\n")
        tree.write("jobs/deep.py", DEEP.replace("return 9", "return 10").replace("def g():", "def g(  ):  # same"))
        tree.write("contracts/rules.contract.json", '{\n  "b": 2,\n  "a": 1\n}\n')
        self.assertTrue(code.same(before, tree.version()), code.changed_parts(before, tree.version()))
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(before), silver("11"),
                                code_version=lambda inputs: tree.version())
        self.assertEqual(decision["action"], "nothing_to_do", decision["reasons"])

    def test_a_version_records_its_rules_and_the_git_blob_of_every_file_it_read(self):
        tree = fixture_tree(self)
        recorded = json.loads(tree.version())
        files = {"jobs/producer.py", "jobs/helper.py", "jobs/deep.py", "contracts/rules.contract.json"}
        self.assertEqual(set(recorded["blobs"]), files)
        # `git hash-object` of the same bytes.
        data = (tree.root / "jobs/deep.py").read_bytes()
        self.assertEqual(recorded["blobs"]["jobs/deep.py"],
                         hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest())
        self.assertEqual(recorded["scheme"], code.scheme({"plumbing": {}, "plumbing_symbols": {}, "scoped": {}}))

    def test_a_change_to_the_rules_alone_is_not_a_code_change(self):
        # INTERIM (2026-11-18 15a4f570): leaving a field out of the hash changed the hash, and
        # gold.parcel_panel was rebuilt whole for changed_keys=0.
        tree = fixture_tree(self)
        wide = {"rules.contract.json": {"keep": ["a", "b"], "entries": {}, "reason": "fixture"}}
        narrow = {"rules.contract.json": {"keep": ["a"], "entries": {}, "reason": "fixture"}}
        before = tree.version(scoped=wide)
        after = tree.version(scoped=narrow)
        self.assertNotEqual(json.loads(before)["sha256"], json.loads(after)["sha256"])
        self.assertTrue(code.same(before, after))
        self.assertEqual(code.changed_parts(before, after), [])
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(before), silver("11"),
                                code_version=lambda inputs: after)
        self.assertEqual(decision["action"], "nothing_to_do", decision["reasons"])

    def test_new_rules_with_any_file_changed_compare_as_before(self):
        tree = fixture_tree(self)
        wide = {"rules.contract.json": {"keep": ["a", "b"], "entries": {}, "reason": "fixture"}}
        narrow = {"rules.contract.json": {"keep": ["a"], "entries": {}, "reason": "fixture"}}
        before = tree.version(scoped=wide)
        tree.write("jobs/deep.py", DEEP.replace("return 1", "return 2"))
        after = tree.version(scoped=narrow)
        self.assertFalse(code.same(before, after))
        self.assertIn("jobs/deep.py::g", code.changed_parts(before, after))
        # A file the new rules read and the recorded version did not is not known to be unchanged.
        tree.write("jobs/deep.py", DEEP)
        unread = tree.version(plumbing={"deep": "fixture"})
        self.assertNotIn("jobs/deep.py", json.loads(unread)["blobs"])
        self.assertFalse(code.same(unread, tree.version()))

    def test_a_version_recorded_without_blobs_is_compared_by_its_hash(self):
        tree = fixture_tree(self)
        wide = {"rules.contract.json": {"keep": ["a", "b"], "entries": {}, "reason": "fixture"}}
        narrow = {"rules.contract.json": {"keep": ["a"], "entries": {}, "reason": "fixture"}}
        before = json.loads(tree.version(scoped=wide))
        old = json.dumps({"sha256": before["sha256"], "parts": before["parts"]})
        self.assertFalse(code.same(old, tree.version(scoped=narrow)))
        self.assertTrue(code.same(old, tree.version(scoped=wide)))

    def test_a_change_at_any_depth_or_in_a_contract_changes_the_version_and_names_the_part(self):
        for path, text, changed in (("jobs/deep.py", DEEP.replace("return 1", "return 2"), "jobs/deep.py::g"),
                                    ("jobs/helper.py", HELPER.replace("len(CONTRACT)", "len(CONTRACT) + 1"),
                                     "jobs/helper.py::LIMIT"),
                                    ("contracts/rules.contract.json", '{"a": 1, "b": 3}', "contracts/rules.contract.json")):
            tree = fixture_tree(self)
            before = tree.version()
            tree.write(path, text)
            after = tree.version()
            self.assertFalse(code.same(before, after))
            self.assertEqual(code.changed_parts(before, after), [changed])

    def test_a_reached_class_counts_whole_and_a_module_used_as_a_value_counts_whole(self):
        tree = fixture_tree(self)
        tree.write("jobs/deep.py", DEEP + "\n\nclass Lane:\n    def build(self):\n        return 1\n\n"
                   "    def report(self):\n        return 2\n")
        tree.write("jobs/producer.py", PRODUCER.replace("return f()", "import unrelated\n    getattr(unrelated, 'Y')\n"
                                                                     "    from deep import Lane\n    return Lane().build() + f()"))
        before = tree.version()
        self.assertIn("jobs/unrelated.py::Y", json.loads(before)["parts"])
        tree.write("jobs/deep.py", DEEP + "\n\nclass Lane:\n    def build(self):\n        return 1\n\n"
                   "    def report(self):\n        return 3\n")
        self.assertEqual(code.changed_parts(before, tree.version()), ["jobs/deep.py::Lane"])

    def test_a_plumbing_module_is_left_out_and_its_change_rebuilds_nothing(self):
        tree = fixture_tree(self).write("jobs/helper.py", HELPER.replace("LIMIT = len(CONTRACT)",
                                                                         "import planner\nLIMIT = planner.X"))
        plumbing = {"planner": "decides; does not build rows"}
        self.assertFalse({p for p in tree.parts(plumbing=plumbing) if p.startswith("jobs/planner.py")})
        before = tree.version(plumbing)
        tree.write("jobs/planner.py", "X = 2\n")
        self.assertTrue(code.same(before, tree.version(plumbing)))
        self.assertIn("jobs/planner.py::X", tree.parts())

    def test_a_plumbing_symbol_and_what_only_it_reaches_are_left_out(self):
        # e.g. the incremental merge machinery: a full build never runs it.
        tree = fixture_tree(self)
        symbols = {"deep.f": "lands rows; builds none"}
        parts = tree.parts(symbols=symbols)
        self.assertFalse({"jobs/deep.py::f", "jobs/deep.py::g"} & parts)
        before = tree.version(symbols=symbols)
        tree.write("jobs/deep.py", DEEP.replace("return 1", "return 2"))
        self.assertTrue(code.same(before, tree.version(symbols=symbols)))

    def test_a_shared_registry_counts_only_at_the_entries_the_table_reads(self):
        registry = {"contracts": {"gold.t": 1, "silver.a": 2, "silver.other": 3}, "domains": 4, "prose": 5}
        lanes = {"by_pnu_lanes": {"t": {"x": 1}, "u": {"host": "parcel_by_pnu_gateway", "x": 2},
                                  "w": {"gold_table": "gold.w"}}}
        scoped = {"rules.contract.json": {"reason": "fixture", "keep": ["domains"], "entries": {"contracts": "tables"}},
                  "lanes.json": {"reason": "fixture", "entries": {"by_pnu_lanes": "lanes"}}}
        tree = fixture_tree(self).write("jobs/helper.py", HELPER.replace('"rules.contract.json"',
                                                                         '("rules.contract.json", "lanes.json")'))
        tree.write("contracts/rules.contract.json", json.dumps(registry)).write("contracts/lanes.json", json.dumps(lanes))
        before = tree.version(scoped=scoped)
        for path, document in (("contracts/rules.contract.json", {**registry, "prose": 6,
                                                                   "contracts": {**registry["contracts"], "silver.other": 9}}),
                               ("contracts/lanes.json", {"by_pnu_lanes": {**lanes["by_pnu_lanes"], "w": {"gold_table": "gold.w", "y": 1}}})):
            tree.write(path, json.dumps(document))
            self.assertTrue(code.same(before, tree.version(scoped=scoped)), path)
        tree.write("contracts/rules.contract.json", json.dumps(registry))
        tree.write("contracts/lanes.json", json.dumps(lanes))
        for path, document in (("contracts/rules.contract.json", {**registry, "contracts": {**registry["contracts"], "silver.a": 7}}),
                               ("contracts/rules.contract.json", {**registry, "domains": 8}),
                               ("contracts/lanes.json", {"by_pnu_lanes": {**lanes["by_pnu_lanes"], "t": {"x": 9}}})):
            tree.write(path, json.dumps(document))
            self.assertFalse(code.same(before, tree.version(scoped=scoped)), (path, document))
            tree.write("contracts/rules.contract.json", json.dumps(registry))
            tree.write("contracts/lanes.json", json.dumps(lanes))
        # A lane hosted on the panel is the panel's: gold.parcel_panel hosts every parcel_by_pnu_gateway kind.
        panel = tree.version(scoped=scoped, table="gold.parcel_panel")
        tree.write("contracts/lanes.json", json.dumps({"by_pnu_lanes": {**lanes["by_pnu_lanes"], "u": {"host": "parcel_by_pnu_gateway"}}}))
        self.assertFalse(code.same(panel, tree.version(scoped=scoped, table="gold.parcel_panel")))
        # A kind with its own producer is not: 2026-11-09 18:49Z, adding parcel-nearby rebuilt gold.parcel_panel whole.
        tree.write("contracts/lanes.json", json.dumps(lanes))
        own = {**lanes["by_pnu_lanes"], "v": {"host": "parcel_by_pnu_gateway", "producer": "v_silver_to_gold", "x": 3}}
        tree.write("contracts/lanes.json", json.dumps({"by_pnu_lanes": own}))
        self.assertTrue(code.same(panel, tree.version(scoped=scoped, table="gold.parcel_panel")))
        kind = tree.version(scoped=scoped, table="gold.v")
        tree.write("contracts/lanes.json", json.dumps({"by_pnu_lanes": {**own, "v": {**own["v"], "x": 4}}}))
        self.assertFalse(code.same(kind, tree.version(scoped=scoped, table="gold.v")))

    def test_a_row_neutral_lane_field_is_not_the_tables_code(self):
        # Root ADR-0564 §6-1: declaring a kind's versions table must not recompute its replaced table
        # (for gold.parcel_real_transaction, the full build killed 26 times on 2026-11-11).
        lanes = {"by_pnu_lanes": {"v": {"host": "parcel_by_pnu_gateway", "producer": "v_silver_to_gold", "x": 1}}}
        rule = {"reason": "fixture", "entries": {"by_pnu_lanes": "lanes"}}
        neutral = {"lanes.json": {**rule, "row_neutral_fields": {"versions_table": "another table's existence"}}}
        tree = fixture_tree(self).write("jobs/helper.py", HELPER.replace('"rules.contract.json"', '"lanes.json"'))
        tree.write("contracts/lanes.json", json.dumps(lanes))
        counted = tree.version(scoped={"lanes.json": rule}, table="gold.v")
        before = tree.version(scoped=neutral, table="gold.v")
        declared = {"by_pnu_lanes": {"v": {**lanes["by_pnu_lanes"]["v"], "versions_table": True}}}
        tree.write("contracts/lanes.json", json.dumps(declared))
        self.assertTrue(code.same(before, tree.version(scoped=neutral, table="gold.v")))
        self.assertFalse(code.same(counted, tree.version(scoped={"lanes.json": rule}, table="gold.v")))
        # Any other field of the line still is.
        tree.write("contracts/lanes.json", json.dumps({"by_pnu_lanes": {"v": {**declared["by_pnu_lanes"]["v"], "x": 2}}}))
        self.assertFalse(code.same(before, tree.version(scoped=neutral, table="gold.v")))
        self.assertIn("versions_table", code.settings(rebuild.load_contract())["scoped"]["r2-connections.contract.json"]
                      ["row_neutral_fields"])
        with self.assertRaises(ValueError):
            code.settings({"code_version": {"scoped_contracts": {"x.json": {**rule, "row_neutral_fields": {"f": " "}}}}})

    def test_a_field_only_some_code_reads_counts_once_the_producer_reaches_that_code(self):
        # 2026-11-13 (#1385): `current_rows_sql` was added to every versioned table contract for the Rust
        # and Dagster readers; gold.parcel_real_transaction, whose producer derives current rows from
        # `current_row_latest`, was rebuilt whole for it on 11-16 and 11-17 (the second Spark OOM-killed).
        tables = {"contracts": {"silver.a": {"x": 1}}}
        rule = {"reason": "fixture", "entries": {"contracts": "tables"}}

        def neutral(reader):
            return {"lanes.json": {**rule, "row_neutral_fields": {
                "current_rows_sql": {"reason": "rendered for other readers", "unless_reached": reader}}}}
        tree = fixture_tree(self).write("jobs/helper.py", HELPER.replace('"rules.contract.json"', '"lanes.json"'))
        tree.write("contracts/lanes.json", json.dumps(tables))
        unread, read = tree.version(scoped=neutral("deep.unused")), tree.version(scoped=neutral("deep.g"))
        rendered = {"contracts": {"silver.a": {"x": 1, "current_rows_sql": "SELECT 1"}}}
        tree.write("contracts/lanes.json", json.dumps(rendered))
        # deep.unused is not reached: the rendered text is not this producer's code.
        self.assertTrue(code.same(unread, tree.version(scoped=neutral("deep.unused"))))
        # deep.g is reached: the text is read, so it counts.
        self.assertFalse(code.same(read, tree.version(scoped=neutral("deep.g"))))
        declared = code.settings(rebuild.load_contract())["scoped"]["industrial_complex_lakehouse_contracts.json"]
        self.assertEqual(declared["row_neutral_fields"]["current_rows_sql"]["unless_reached"],
                         "platform_contracts.current_rows_sql")
        with self.assertRaises(ValueError):
            code.settings({"code_version": {"scoped_contracts": {"x.json": {**rule, "row_neutral_fields": {
                "f": {"reason": "r", "unless_reached": "no_such_module.f"}}}}}})

    def test_the_contract_names_only_existing_plumbing_modules_and_known_selectors_with_reasons(self):
        declared = code.settings(rebuild.load_contract())
        self.assertIn("gold_rebuild", declared["plumbing"])
        self.assertIn("r2-connections.contract.json", declared["scoped"])
        self.assertIn("gold_incremental.Outcome", declared["plumbing_symbols"])
        for bad in ({"plumbing_modules": {"no_such_module": "why"}}, {"plumbing_modules": {"gold_rebuild": " "}},
                    {"scoped_contracts": {"x.json": {"reason": "r", "entries": {"a": "everything"}}}},
                    {"scoped_contracts": {"x.json": {"entries": {"a": "tables"}}}},
                    {"plumbing_symbols": {"gold_incremental.no_such_symbol": "why"}},
                    {"plumbing_symbols": {"gold_incremental.Outcome": ""}}):
            with self.assertRaises(ValueError):
                code.settings({"code_version": bad})

    def test_every_producer_of_the_contract_has_a_version_starting_at_its_own_script(self):
        contract = rebuild.load_contract()
        config = code.settings(contract)
        for table, entry in contract["tables"].items():
            parts = json.loads(code.value(entry["producer"], config, table, ["silver.x"]))["parts"]
            self.assertIn(f"infra/lakehouse/spark/jobs/{entry['producer']}.py::<module>", parts)
            self.assertIn(f"infra/lakehouse/spark/jobs/{entry['producer']}.py::main", parts)
            self.assertFalse(set(config["plumbing"]) & {Path(p.split("::")[0]).stem for p in parts}, entry["producer"])
            named = {f"{Path(p.split('::')[0]).stem}.{p.split('::')[1]}" for p in parts if "::" in p}
            self.assertFalse(set(config["plumbing_symbols"]) & named, entry["producer"])

    def test_a_record_written_before_the_scheme_and_blobs_fields_reads_as_the_same_code(self):
        # 2026-11-20: #1518 added `scheme` and `blobs` beside the hash. A Gold's stored record from before
        # holds only `sha256` and `parts`; with the code unchanged it must read as the same code, or every
        # Gold would be rebuilt whole the day the change deploys (as 15a4f570 did on 2026-11-19).
        contract = rebuild.load_contract()
        config = code.settings(contract)
        for table, entry in contract["tables"].items():
            current = json.loads(code.value(entry["producer"], config, table, ["silver.x"]))
            stored = json.dumps({"sha256": current["sha256"], "parts": current["parts"]},
                                sort_keys=True, separators=(",", ":"))
            self.assertTrue(code.same(stored, json.dumps(current)), table)
            self.assertEqual(code.changed_parts(stored, json.dumps(current)), [], table)
            # The module that measures the code is no part of what it measures.
            self.assertFalse([p for p in current["parts"] if p.startswith("infra/lakehouse/spark/jobs/gold_code_version.py")], table)

    def test_a_test_runner_is_not_a_producer_and_records_no_version(self):
        self.assertIsNone(code.of_running_producer("gold.parcel_panel", PINS))
        with mock.patch.object(code.sys.modules["__main__"], "__file__",
                               str(code.JOBS / "parcel_panel_silver_to_gold.py"), create=True):
            written = code.of_running_producer("`r2`.`gold`.`parcel_panel`", PINS)
        self.assertTrue(code.same(written, code.value("parcel_panel_silver_to_gold",
                                                      code.settings(rebuild.load_contract()),
                                                      "gold.parcel_panel", PINS)))


class RowNeutral(unittest.TestCase):
    """Root ADR-0647: a gate's number, a description and a reason leave a contract without a rebuild."""

    def test_a_contract_is_compared_without_its_row_neutral_fields_and_what_they_alone_filled(self):
        rule = {"keys": {"$comment": "prose", "*_reason": "prose"}, "fields": {"c.json": {"gate.bound": "gate"}}}
        document = {"gate": {"$comment": "why", "bound": 0.5, "bound_reason": "why"},
                    "rule": {"limit": 3, "limit_reason": {"not": "prose"}}, "rows": [{"$comment": "x", "k": 1}]}
        self.assertEqual(code.without_row_neutral(document, rule, "c.json"),
                         {"rule": {"limit": 3, "limit_reason": {"not": "prose"}}, "rows": [{"k": 1}]})
        # Another contract's declared path is not this one's.
        self.assertIn("bound", code.without_row_neutral(document, rule, "other.json")["gate"])

    def test_declaring_a_field_row_neutral_moves_no_current_gold_version(self):
        # The proof the declaration is safe to deploy: every Gold's hash is the one it records now.
        contract = rebuild.load_contract()
        config = code.settings(contract)
        self.assertTrue(config["row_neutral"]["fields"])
        bare = {**config, "row_neutral": {}}
        held = set()
        for table, entry in contract["tables"].items():
            declared = json.loads(code.value(entry["producer"], config, table, ["silver.x"]))
            undeclared = json.loads(code.value(entry["producer"], bare, table, ["silver.x"]))
            self.assertEqual((declared["sha256"], declared["parts"]), (undeclared["sha256"], undeclared["parts"]), table)
            self.assertEqual(undeclared["row_parts"], {}, table)
            held |= set(declared["row_parts"])
        for name in config["row_neutral"]["fields"]:
            self.assertIn(f"infra/lakehouse/contracts/{name}", held)

    def test_removing_every_row_neutral_field_from_the_real_contracts_recomputes_no_gold(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            skip = shutil.ignore_patterns("__pycache__")
            for part in ("infra/lakehouse/spark/jobs", "infra/lakehouse/contracts", "config"):
                shutil.copytree(code.PLATFORM / part, root / part, ignore=skip)
            paths = {"jobs": root / "infra/lakehouse/spark/jobs",
                     "contract_dirs": (root / "infra/lakehouse/contracts", root / "config"), "root": root}
            contract = rebuild.load_contract()
            config = code.settings(contract, paths["jobs"], paths["contract_dirs"])
            before = {table: code.value(entry["producer"], config, table, ["silver.x"], **paths)
                      for table, entry in contract["tables"].items()}
            for directory_ in paths["contract_dirs"]:
                for path in directory_.glob("*.json"):
                    document = json.loads(path.read_text(encoding="utf-8"))
                    path.write_text(json.dumps(code.without_row_neutral(document, config["row_neutral"], path.name),
                                               ensure_ascii=False, indent=1), encoding="utf-8")
            # The fields leave with their declarations (settings refuses a declaration of a field gone).
            with self.assertRaises(ValueError):
                code.settings(contract, paths["jobs"], paths["contract_dirs"])
            left = {**config, "row_neutral": {**config["row_neutral"], "fields": {}}}
            moved = []
            for table, entry in contract["tables"].items():
                after = code.value(entry["producer"], left, table, ["silver.x"], **paths)
                moved += [table] if json.loads(after)["sha256"] != json.loads(before[table])["sha256"] else []
                self.assertTrue(code.same(before[table], after), (table, code.changed_parts(before[table], after)))
                # A version recorded before row_parts compares the contract as hashed: the second step
                # waits until every Gold has committed once with the declaration.
                legacy = {k: v for k, v in json.loads(before[table]).items() if k != "row_parts"}
                self.assertEqual(code.same(json.dumps(legacy), after), table not in moved, table)
            self.assertIn("gold.parcel_real_transaction", moved)
            self.assertIn("gold.parcel_panel", moved)
            # A number a row is computed by is no gate: changing it is the table's code.
            rt = paths["contract_dirs"][0] / "rt-molit-real-transaction.contract.json"
            document = json.loads(rt.read_text(encoding="utf-8"))
            document["place_inference"]["min_measured_rows"] += 1
            rt.write_text(json.dumps(document), encoding="utf-8")
            entry = contract["tables"]["gold.parcel_real_transaction"]
            after = code.value(entry["producer"], left, "gold.parcel_real_transaction", ["silver.x"], **paths)
            self.assertFalse(code.same(before["gold.parcel_real_transaction"], after))
            self.assertEqual(code.changed_parts(before["gold.parcel_real_transaction"], after),
                             ["infra/lakehouse/contracts/rt-molit-real-transaction.contract.json"])

    def test_declaring_the_promotions_check_decision_time_rebuilds_no_gold(self):
        # Root ADR-0647 3b: the parcel source's readiness numbers leave its contract after the check that
        # reads them (reached by every parcel Gold) is declared plumbing, and a Gold built since does not
        # hash its body. The declaration itself is the rules measuring differently: every file is the one
        # the recorded version read, so no Gold is rebuilt for it.
        contract = rebuild.load_contract()
        config = code.settings(contract)
        symbol = "vworld_parcel_editions.validate_promotions"
        self.assertIn(symbol, config["plumbing_symbols"])
        undeclared = {**config, "plumbing_symbols": {k: v for k, v in config["plumbing_symbols"].items() if k != symbol}}
        reached = []
        for table, entry in contract["tables"].items():
            before = code.value(entry["producer"], undeclared, table, ["silver.x"])
            after = code.value(entry["producer"], config, table, ["silver.x"])
            self.assertTrue(code.same(before, after), (table, code.changed_parts(before, after)))
            self.assertFalse([p for p in json.loads(after)["parts"] if p.endswith("::validate_promotions")], table)
            reached += [table] if [p for p in json.loads(before)["parts"] if p.endswith("::validate_promotions")] else []
        self.assertIn("gold.parcel_panel", reached)

    def test_a_row_neutral_declaration_names_existing_fields_with_reasons(self):
        rule = {"reason": "r", "keys": {"$comment": "prose"},
                "fields": {"rt-molit-real-transaction.contract.json": {"silver_load.max_rejected_share": "a gate"}}}
        self.assertTrue(code.settings({"code_version": {"row_neutral": rule}})["row_neutral"]["fields"])
        for bad in ({**rule, "reason": " "}, {**rule, "keys": {"$comment": ""}},
                    {**rule, "fields": {"no-such.contract.json": {"a": "why"}}},
                    {**rule, "fields": {"rt-molit-real-transaction.contract.json": {"silver_load.no_such": "why"}}}):
            with self.assertRaises(ValueError):
                code.settings({"code_version": {"row_neutral": bad}})


class Plan(unittest.TestCase):
    V1 = json.dumps({"sha256": "a", "parts": {"jobs/p.py::f": "1", "jobs/q.py::g": "2"}})
    V2 = json.dumps({"sha256": "b", "parts": {"jobs/p.py::f": "1", "jobs/q.py::g": "3"}})

    def test_same_code_and_pins_is_nothing_to_do(self):
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(self.V1), silver("11"), code_version=lambda inputs: self.V1)
        self.assertEqual(decision["action"], "nothing_to_do", decision["reasons"])
        self.assertTrue(decision["code_version_recorded"])
        self.assertIsNone(decision["publish"])

    def test_changed_code_recomputes_every_row_and_publishes_by_changed_keys(self):
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(self.V1), silver("11"), code_version=lambda inputs: self.V2)
        self.assertEqual((decision["action"], decision["mode"], decision["publish"]),
                         ("rebuild", "full", "changed_keys"), decision)
        self.assertEqual(decision["code_changed_parts"], ["jobs/q.py::g"])
        self.assertIn("jobs/q.py::g", decision["mode_reasons"][0])
        self.assertIsNone(decision["previous_source_snapshots"])
        flag = decision["producer_arguments"].index("--publish-changed-keys")
        self.assertEqual(decision["producer_arguments"][flag + 1], "0.3")

    def test_changed_code_with_an_input_change_is_published_by_key_too(self):
        self.assertEqual(rebuild.plan("gold.x", ENTRY, INPUTS, gold(self.V1), silver("11", "12"),
                                      code_version=lambda inputs: self.V1)["mode"], "incremental")
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(self.V1), silver("11", "12"), code_version=lambda inputs: self.V2)
        self.assertEqual((decision["mode"], decision["publish"]), ("full", "changed_keys"))

    def test_a_table_without_an_incremental_bound_merges_any_share_of_changed_keys(self):
        entry = {k: v for k, v in ENTRY.items() if k != "incremental"} | {"full_reason": "fixture"}
        decision = rebuild.plan("gold.x", entry, INPUTS, gold(self.V1), silver("11"), code_version=lambda inputs: self.V2)
        flag = decision["producer_arguments"].index("--publish-changed-keys")
        self.assertEqual(decision["producer_arguments"][flag + 1], "1.0")

    def test_a_gold_built_before_the_record_is_left_alone_while_its_inputs_do_not_move(self):
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(None), silver("11"), code_version=lambda inputs: self.V2)
        self.assertEqual(decision["action"], "nothing_to_do", decision["reasons"])
        self.assertFalse(decision["code_version_recorded"])

    def test_a_gold_built_before_the_record_is_rebuilt_whole_and_published_by_key_once_its_inputs_move(self):
        # Root ADR-0437: 2026-11-03..06 gold.parcel_panel recorded no code version, the incremental
        # parity sample found 1 of 20,258 unchanged PNUs built differently on every run, and the full
        # fallback after the incremental phases outran the 160-minute limit: nothing committed.
        decision = rebuild.plan("gold.x", ENTRY, INPUTS, gold(None), silver("11", "12"),
                                code_version=lambda inputs: self.V2)
        self.assertEqual((decision["action"], decision["mode"], decision["publish"]),
                         ("rebuild", "full", "changed_keys"), decision)
        self.assertFalse(decision["code_version_recorded"])
        self.assertIsNone(decision["code_changed_parts"])
        self.assertIn("records no code version", decision["mode_reasons"][0])
        self.assertIsNone(decision["previous_source_snapshots"])
        self.assertIn("--publish-changed-keys", decision["producer_arguments"])


class Commit(unittest.TestCase):
    def test_a_producer_commit_records_the_code_beside_the_pins(self):
        frame = mock.MagicMock()
        with mock.patch.object(code, "of_running_producer", return_value="V"):
            rebuild.write_gold_snapshot(frame, "t", "append", PINS, "ALL", contract_table="gold.parcel_panel")
            self.assertEqual(rebuild.pins_properties("t", PINS)[code.PROPERTY], "V")
        options = dict(call.args for call in frame.mock_calls if call[0].endswith("option"))
        self.assertEqual(options[rebuild.SNAPSHOT_PROPERTY_PREFIX + code.PROPERTY], "V")

    def test_a_shadow_write_goes_to_the_branch_and_records_the_tables_code(self):
        frame = mock.MagicMock()
        with mock.patch.object(code, "of_running_producer", return_value="V") as running:
            rebuild.write_gold_snapshot(frame, "`r2`.`gold`.`t`", "overwrite", PINS, "ALL", branch="audit",
                                         contract_table="gold.parcel_panel")
        frame.writeTo.assert_called_once_with("`r2`.`gold`.`t`.`branch_audit`")
        running.assert_called_once_with("`r2`.`gold`.`t`", PINS)


class Arguments(unittest.TestCase):
    def args(self, **overrides):
        values = {"publish_changed_keys": 0.3, "incremental_from_snapshots": None, "input_mode": "iceberg",
                  "write_mode": "iceberg", "iceberg_write_mode": "overwrite", "region_prefix": None}
        return SimpleNamespace(**{**values, **overrides})

    def test_publishing_by_key_is_a_whole_iceberg_overwrite_only(self):
        import gold_incremental

        self.assertIsNone(gold_incremental.validate_arguments(self.args(), ("silver.a",)))
        for bad in ({"publish_changed_keys": 0.0}, {"publish_changed_keys": 1.5},
                    {"incremental_from_snapshots": "pins.json"}, {"iceberg_write_mode": "append"},
                    {"region_prefix": "99999"}):
            with self.assertRaises(ValueError, msg=bad):
                gold_incremental.validate_arguments(self.args(**bad), ("silver.a",))


if __name__ == "__main__":
    unittest.main()
