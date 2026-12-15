"""The data contracts' machine rules are Dagster asset checks the quality job reports (root ADR-0609 §2).

contract_checks.py declares them from the contract files on the graph node of each contract's table;
only the quality job's run takes them from its unit's journal, on tables others write, at the severity
the unit gives. Tables, columns and values in the synthetic cases are made up.
"""

from __future__ import annotations

import pathlib
import sys
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster"))
sys.path.insert(0, str(PLATFORM / "orchestration" / "dags"))

try:
    import dagster  # noqa: F401
except ImportError:  # the default runner; CI runs these in the code location's image
    dagster = None

GRAPH = {"nodes": [
    {"id": "silver-example", "table_name": "silver.example"},
    {"id": "example-surface"},
]}
CONTRACT = """id: "silver.example"
schema:
  - physicalName: "silver.example"
    properties:
      - name: "pnu"
      - name: "kind"
        quality:
          - metric: "invalidValues"
            arguments:
              validValues: ["a", "b"]
"""


@unittest.skipIf(dagster is None, "needs Dagster")
class TheContractsDeclareTheChecks(unittest.TestCase):
    def rules(self, *texts):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        for index, text in enumerate(texts):
            (pathlib.Path(directory.name) / f"c{index}.odcs.yaml").write_text(text, encoding="utf-8")
        import contract_checks

        return contract_checks.contract_rules(pathlib.Path(directory.name))

    def test_a_contract_declares_its_columns_and_one_check_per_allowed_values_rule(self):
        self.assertEqual(self.rules(CONTRACT), {"silver.example": ["contract_columns_present",
                                                                   "contract_allowed_values_kind",
                                                                   "contract_region_codes_paired"]})

    def test_only_a_silver_table_keyed_by_pnu_carries_the_region_rule(self):
        # A Gold table is already under the served codes; a Silver table with no `pnu` has no code to pair.
        gold = CONTRACT.replace("silver.example", "gold.example")
        unkeyed = CONTRACT.replace('      - name: "pnu"\n', "")
        for text, table in ((gold, "gold.example"), (unkeyed, "silver.example")):
            self.assertNotIn("contract_region_codes_paired", self.rules(text)[table])

    def test_the_checks_land_on_the_node_of_the_contract_s_table_and_never_block(self):
        import contract_checks
        import observe_assets

        keys = observe_assets.node_keys(GRAPH)
        declared = contract_checks.declared(GRAPH, keys, self.rules(CONTRACT))
        self.assertEqual([(item.key().to_user_string(), item.check, item.kind, item.blocking) for item in declared], [
            ("iceberg/silver/example", "contract_columns_present", "contract_columns_present", False),
            ("iceberg/silver/example", "contract_allowed_values_kind", "contract_allowed_values", False),
            ("iceberg/silver/example", "contract_region_codes_paired", "contract_region_codes_paired", False)])

    def test_a_contract_whose_table_no_node_names_is_refused(self):
        import contract_checks
        import observe_assets

        with self.assertRaisesRegex(observe_assets.job_specs.JobListError, "silver.nowhere"):
            contract_checks.declared(GRAPH, observe_assets.node_keys(GRAPH),
                                     self.rules(CONTRACT.replace("silver.example", "silver.nowhere")))

    def test_two_contracts_of_one_table_are_refused(self):
        import observe_assets

        with self.assertRaisesRegex(observe_assets.job_specs.JobListError, "two contracts"):
            self.rules(CONTRACT, CONTRACT)

    def test_a_column_s_rules_are_one_check_and_a_rule_without_its_values_is_none(self):
        twice = CONTRACT.replace('''              validValues: ["a", "b"]
''', '''              validValues: ["a", "b"]
          - metric: "invalidValues"
            arguments:
              validValues: ["c"]
          - metric: "invalidValues"
            arguments:
              pattern: "^x"
''')
        self.assertEqual(self.rules(twice), {"silver.example": ["contract_columns_present",
                                                                "contract_allowed_values_kind",
                                                                "contract_region_codes_paired"]})

    def test_a_definition_may_not_declare_a_contract_s_check(self):
        import asset_checks
        import observe_assets

        _, graph = observe_assets.contracts()
        with self.assertRaisesRegex(observe_assets.job_specs.JobListError, "contract"):
            asset_checks.declared(graph, {"g": [{"asset": "gold-unit-price-panel",
                                                 "check": "contract_columns_present", "blocking": False}]})

    def test_the_quality_job_names_every_real_check_as_the_code_location_does(self):
        # The unit cannot import the code location: its asset keys and check names are its own copy, and
        # a report the op does not know fails the run (systemd_pipes.check_evaluations).
        import importlib.util

        import contract_checks
        import observe_assets

        sys.path.insert(0, str(PLATFORM / "scripts" / "ops"))
        spec = importlib.util.spec_from_file_location("data_quality_check", PLATFORM / "scripts/ops/data-quality-check.py")
        script = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(script)
        _, graph = observe_assets.contracts()
        keys = observe_assets.node_keys(graph)
        declared = {(item.key().to_user_string(), item.check) for item in contract_checks.declared(graph, keys)}
        reported = set()
        for path in sorted(observe_assets.job_specs.CONTRACTS.glob("*.odcs.yaml")):
            _, table, physical = script.contract_of(path)
            if table.get("properties"):
                reported.add(("/".join(script.asset_key(physical)), script.COLUMNS_PRESENT))
            reported |= {("/".join(script.asset_key(physical)), script.allowed_values_check(field))
                         for field in script.allowed_values(table)}
            if script.has_region_rule(table):
                reported.add(("/".join(script.asset_key(physical)), script.REGION_CODES_PAIRED))
            reported |= {("/".join(script.asset_key(physical)), check) for check in script.health_rules(table)}
        self.assertEqual(reported, declared)

    def test_every_real_contract_is_a_check_of_the_code_location(self):
        import asset_checks
        import contract_checks
        import observe_assets

        _, graph = observe_assets.contracts()
        rules = contract_checks.contract_rules()
        self.assertTrue(rules, "the release's contracts are read")
        specs = {(spec.asset_key, spec.name): spec for check in asset_checks.build(graph) for spec in check.check_specs}
        keys = observe_assets.node_keys(graph)
        nodes = {node["table_name"]: node["id"] for node in graph["nodes"] if node.get("table_name")}
        for table, checks in rules.items():
            for check in checks:
                spec = specs[(keys[nodes[table]], check)]
                self.assertFalse(spec.blocking, (table, check))


@unittest.skipIf(dagster is None, "needs Dagster")
class OnlyTheQualityJobReportsThem(unittest.TestCase):
    def test_the_quality_job_reports_every_contract_check_at_the_severity_its_unit_gives(self):
        import contract_checks
        import observe_assets
        import run_jobs

        _, graph = observe_assets.contracts()
        reported = run_jobs.reported_checks([], graph, job_id=contract_checks.REPORTER)
        contract = {key: severity for key, severity in reported.items() if contract_checks.kind_of(key[1])}
        self.assertEqual(len(contract), sum(len(checks) for checks in contract_checks.contract_rules().values()))
        self.assertEqual(set(contract.values()), {None})

    def test_no_other_job_reports_a_contract_check(self):
        import contract_checks
        import observe_assets
        import run_jobs

        _, graph = observe_assets.contracts()
        # Even asked for every dataset there is, a job that is not the quality job reports none.
        everything = list(observe_assets.node_keys(graph).values())
        reported = run_jobs.reported_checks(everything, graph, job_id="gold_panel_rebuild")
        self.assertFalse([key for key in reported if contract_checks.kind_of(key[1])])


if __name__ == "__main__":
    unittest.main()
