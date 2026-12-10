"""Each load's table carries the checks of the acceptance gates the gate list names it for (root ADR-0647, addendum
2026-12-09 on stage 5; aws/definitions.py gate_specs and unjudged_gates): what a failed command reported of a gate
stands, and a run that judged no gate (a table's first version is judged against nothing) gives each as not judged.
The lanes are test_dagster_aws_collectors.py's `load`.
"""

import pathlib
import sys
import tempfile
import unittest

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))


def load(**kwargs):
    from test_dagster_aws_collectors import load as collectors_load

    return collectors_load(**kwargs)


# A command that refuses an acceptance gate: it reports the gate's failed check on its table, then exits non-zero.
REFUSING_COMMAND = """
import base64, json, os, zlib

path = json.loads(zlib.decompress(base64.b64decode(os.environ["DAGSTER_PIPES_MESSAGES"])))["path"]
lines = [{"method": "opened", "params": {"extras": {}}},
         {"method": "report_asset_check", "params": {
             "asset_key": "iceberg/silver/port", "check_name": "data_go_kr_file_rows", "passed": False,
             "severity": "ERROR", "metadata": {"rows": {"raw_value": 1, "type": "__infer__"}}}}]
with open(path, "a", encoding="utf-8") as messages:
    messages.write("".join(json.dumps({"__dagster_pipes_version": "0.1", **line}) + "\\n" for line in lines))
raise SystemExit("data_go_kr_file_rows: 1 rows is under the floor")
"""


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheGatesAreChecksOfTheirTables(unittest.TestCase):
    """Root ADR-0647, addendum 2026-12-09 on stage 5: each load's table carries the checks of the acceptance gates the
    gate list names it for, and what a failed command reported of a gate stands."""

    def test_each_lane_table_carries_the_gates_the_list_names_it_for(self):
        module, _ = load(hosted=set())
        import acceptance_gates

        specs = {(spec.asset_key, spec.name): spec for definition in module.defs.assets
                 for spec in getattr(definition, "check_specs", ()) if spec.name in acceptance_gates.gates()}
        tables = {key for definition in module.defs.assets for key in getattr(definition, "keys", ())
                  if key.path[0] == "iceberg"}
        named = {(dagster.AssetKey(["iceberg", *table.split(".", 1)]), gate)
                 for gate in acceptance_gates.gates() for table in acceptance_gates.tables(gate)}
        self.assertEqual(set(specs), {(key, gate) for key, gate in named if key in tables})
        port = dagster.AssetKey(["iceberg", "silver", "port"])
        self.assertTrue(specs[(port, "data_go_kr_file_rows")].blocking, "a gate that refuses blocks")
        self.assertFalse(specs[(dagster.AssetKey(["iceberg", "silver", "real_transaction"]),
                                "parcel_source_resolution")].blocking, "a warning only shows")

    def test_a_failed_run_s_own_verdict_stands_and_a_refused_gate_beside_it(self):
        module, collect_lane = load(hosted=set())
        port = dagster.AssetKey(["iceberg", "silver", "port"])

        class Reported:
            def get_results(self, implicit_materializations):
                return [dagster.AssetCheckResult(asset_key=port, check_name="data_go_kr_file_rows", passed=False,
                                                 severity=dagster.AssetCheckSeverity.ERROR),
                        dagster.AssetCheckResult(asset_key=port, check_name=module.LOADED, passed=True),
                        dagster.MaterializeResult(asset_key=port)]

        own = dagster.AssetCheckResult(asset_key=port, check_name=module.LOADED, passed=False,
                                       severity=dagster.AssetCheckSeverity.ERROR)
        results = module.step_results(collect_lane.Report(failed="exited 1", record=Reported()), [own], {},
                                      decided=True)
        self.assertEqual([(type(result).__name__, result.check_name, result.passed) for result in results],
                         [("AssetCheckResult", "data_go_kr_file_rows", False), ("AssetCheckResult", module.LOADED, False)])

    def test_a_command_that_fails_hands_back_the_gate_it_refused(self):
        module, collect_lane = load(hosted=set())
        platform = collect_lane.contract()
        port = dagster.AssetKey(["iceberg", "silver", "port"])
        with tempfile.TemporaryDirectory() as scratch:
            command = pathlib.Path(scratch) / "refuses.py"
            command.write_text(REFUSING_COMMAND, encoding="utf-8")

            @dagster.multi_asset(specs=[dagster.AssetSpec(port)], can_subset=True, check_specs=module.gate_specs([port]))
            def lane(context):
                report = module.pipes_launcher(context, platform, port, module.LOADED)([sys.executable, str(command)], {})
                yield from module.step_results(report, [], {}, decided=True)
                raise dagster.Failure(report.failed)

            result = dagster.materialize([lane], raise_on_error=False)
        self.assertFalse(result.success)
        evaluations = {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                       for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}
        refused = evaluations["data_go_kr_file_rows"]
        self.assertFalse(refused.passed)
        self.assertEqual(refused.metadata["rows"].value, 1)

    def test_a_run_that_judged_no_gate_ends_with_each_not_judged_and_a_verdict_stands_over_it(self):
        """W135 2026-12-10: a first version is judged against nothing, so its command reports no gate; the step still
        gives Dagster every declared check, not judged (WARN, raises no alarm), and a reported verdict wins."""
        module, collect_lane = load(hosted=set())
        port = dagster.AssetKey(["iceberg", "silver", "port"])
        gates = {spec.name for spec in module.gate_specs([port])}
        self.assertTrue(gates)

        @dagster.multi_asset(specs=[dagster.AssetSpec(port)], can_subset=True, check_specs=module.gate_specs([port]))
        def lane(context):
            yield from module.step_results(None, [dagster.MaterializeResult(asset_key=port),
                                                  *module.unjudged_gates([port], "first version")], {},
                                           lambda key: None)

        result = dagster.materialize([lane], raise_on_error=False)
        self.assertTrue(result.success)
        evaluations = {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                       for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}
        self.assertEqual(set(evaluations), gates)
        for evaluation in evaluations.values():
            self.assertFalse(evaluation.passed)
            self.assertEqual(evaluation.severity, dagster.AssetCheckSeverity.WARN)
            self.assertEqual(evaluation.metadata[module.alerts.NOT_JUDGED].value, "first version")
        gate = sorted(gates)[0]

        class Reported:
            def get_results(self, implicit_materializations):
                return [dagster.AssetCheckResult(asset_key=port, check_name=gate, passed=True)]

        results = module.step_results(collect_lane.Report(record=Reported()), module.unjudged_gates([port], "x"), {})
        self.assertEqual([result.passed for result in results if result.check_name == gate], [True])
