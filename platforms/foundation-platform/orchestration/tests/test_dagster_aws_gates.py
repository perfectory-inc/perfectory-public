"""Each load's table carries the checks of the acceptance gates the gate list names it for (root ADR-0647, addendum
2026-12-09 on stage 5; aws/definitions.py gate_specs): what a failed command reported of a gate stands. Every op gives
Dagster a result of each check it was asked for (definitions.in_selection): a check the step gave no verdict of is not
judged (a table's first version is judged against nothing; a contract run that changed no table), and a reported
verdict wins. The lanes are test_dagster_aws_collectors.py's `load`.
"""

import contextlib
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))


@contextlib.contextmanager
def fake_boto3():
    """boto3 as a mock for the step's own import, and only it put back after: mock.patch.dict(sys.modules) would also
    drop the Dagster modules the run imported first, and their next import registers their serdes twice."""
    before = sys.modules.get("boto3")
    sys.modules["boto3"] = mock.MagicMock()
    try:
        yield
    finally:
        if before is None:
            sys.modules.pop("boto3", None)
        else:
            sys.modules["boto3"] = before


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
        gates = sorted(spec.name for spec in module.gate_specs([port]))
        self.assertTrue(gates)

        class Reported:
            def get_results(self, implicit_materializations):
                return [dagster.AssetCheckResult(asset_key=port, check_name=gates[0], passed=True)]

        def evaluations(report):
            @dagster.multi_asset(specs=[dagster.AssetSpec(port)], can_subset=True, check_specs=module.gate_specs([port]))
            def lane(context):
                yield from module.in_selection(module.step_results(report, [dagster.MaterializeResult(asset_key=port)],
                                                                   {}, lambda key: None), context, unjudged="first version")

            result = dagster.materialize([lane], raise_on_error=False)
            self.assertTrue(result.success)
            return {event.asset_check_evaluation_data.check_name: event.asset_check_evaluation_data
                    for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}

        unjudged = evaluations(None)
        self.assertEqual(sorted(unjudged), gates)
        for evaluation in unjudged.values():
            self.assertFalse(evaluation.passed)
            self.assertEqual(evaluation.severity, dagster.AssetCheckSeverity.WARN)
            self.assertEqual(evaluation.metadata[module.alerts.NOT_JUDGED].value, "first version")
        judged = evaluations(collect_lane.Report(record=Reported()))
        self.assertTrue(judged[gates[0]].passed)
        self.assertEqual({name for name, evaluation in judged.items() if not evaluation.passed}, set(gates[1:]))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryCheckAnOpIsAskedForHasAResult(unittest.TestCase):
    """W134 2026-12-10: the contract ops of AWS loads (parcel_boundaries_silver_contract and three more) gave no result
    when their run changed no table, and Dagster failed the step: "did not yield or return expected outputs"."""

    LANE = "parcel_boundaries_silver"

    def contract(self):
        module, collect_lane = load(hosted=set())
        platform, declaration = collect_lane.contract(), collect_lane.lakekeeper_declaration()
        check = module.contract_definitions(self.LANE, platform["collect"]["lanes"][self.LANE], platform, declaration)
        self.assertIsNotNone(check)
        return module, collect_lane, check

    def evaluations(self, module, check, succeeds=True):
        """The contract op run alone, as the lane's job runs it after the load (its tables are another op's)."""
        job = dagster.define_asset_job("contract_only", selection=dagster.AssetSelection.checks(*check.check_keys))
        defs = dagster.Definitions(assets=[dagster.AssetSpec(key.asset_key) for key in check.check_keys],
                                   asset_checks=[check], jobs=[job])
        with fake_boto3():
            result = defs.resolve_job_def("contract_only").execute_in_process(raise_on_error=False)
        self.assertEqual(result.success, succeeds)
        return {(event.asset_check_evaluation_data.asset_key, event.asset_check_evaluation_data.check_name):
                event.asset_check_evaluation_data
                for event in result.all_events if event.event_type_value == "ASSET_CHECK_EVALUATION"}

    def test_a_contract_run_that_changed_no_table_gives_each_check_not_judged(self):
        module, _, check = self.contract()
        found = self.evaluations(module, check)
        self.assertEqual(set(found), {(key.asset_key, key.name) for key in check.check_keys})
        for evaluation in found.values():
            self.assertFalse(evaluation.passed)
            self.assertEqual(evaluation.severity, dagster.AssetCheckSeverity.WARN)
            self.assertIn(module.alerts.NOT_JUDGED, evaluation.metadata)

    def test_a_contract_run_that_changed_its_tables_judges_every_check_and_a_verdict_stands(self):
        module, collect_lane, check = self.contract()
        keys = sorted(check.check_keys, key=lambda key: (key.asset_key.to_user_string(), key.name))
        self.assertGreater(len(keys), 1)
        first = keys[0]
        judged = [(".".join(first.asset_key.path[1:]), first.name, True, "ERROR", {})]
        # The run changed its tables (each latest materialization is at the run's id), and the catalog judged one check;
        # the op judges the rest itself (no such table: ERROR), and its blocking checks fail the step.
        with mock.patch.object(module, "version_of", return_value=mock.ANY), \
                mock.patch.object(collect_lane, "contract_checks", return_value=judged), \
                mock.patch.object(module, "latest_evaluations", return_value={}):
            found = self.evaluations(module, check, succeeds=False)
        self.assertTrue(found[(first.asset_key, first.name)].passed)
        for key in keys[1:]:
            evaluation = found[(key.asset_key, key.name)]
            self.assertFalse(evaluation.passed)
            self.assertEqual(evaluation.severity, dagster.AssetCheckSeverity.ERROR, key)
