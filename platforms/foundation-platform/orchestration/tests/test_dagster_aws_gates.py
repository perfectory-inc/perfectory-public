"""Each load's table carries the checks of the acceptance gates the gate list names it for (addendum
2026-12-09 on stage 5; foundation_dagster/lanes.py gate_specs): what a failed command reported of a gate stands. Every op gives
Dagster a result of each check it was asked for (definitions.in_selection): a check the step gave no verdict of is not
judged (a table's first version is judged against nothing; a contract run that changed no table), and a reported
verdict wins. Every check a lane declares has its reporter: the step itself, the run's summary, or the lane's command
(addendum 2026-12-11). The lanes are test_dagster_aws_collectors.py's `load`.
"""

import inspect
import pathlib
import re
import sys
import tempfile
import unittest
from unittest import mock

from fake_aws import fake_boto3

try:
    import dagster
except ImportError:  # pragma: no cover - the CI image has it
    dagster = None


REPOSITORY = pathlib.Path(__file__).resolve().parents[4]
PUBLISHER = REPOSITORY / "platforms" / "foundation-platform" / "services" / "foundation-outbox-publisher" / "src"


def reports(source, gate):
    """Whether `source` reports `gate` to Dagster, by the gate's id written out or as a constant of the file: Rust's
    `gate_verdict`, or a module a command starts as its child handing the verdict over (`relay_verdict`, which the
    command takes as its own: child_of_the_run)."""
    text = source.read_text(encoding="utf-8")
    names = {f'"{gate}"', *re.findall(r"const (\w+): &(?:'static )?str = \"" + re.escape(gate) + '";', text),
             *re.findall(r"^(\w+) = \"" + re.escape(gate) + '"$', text, re.MULTILINE)}
    given = [*re.findall(r"gate_verdict\(\s*([\w\"]+)", text),
             *re.findall(r"relay_verdict\(\s*([\w\"]+)", text)]
    return any(name in names for name in given)


def command_source(command):
    """The publisher's source that runs `command`: its variant in main.rs, then the first module of the program its
    dispatch calls."""
    main = (PUBLISHER / "main.rs").read_text(encoding="utf-8")
    variant = re.search(r'#\[command\(name = "' + re.escape(command) + r'"\)\]\s*(\w+)', main).group(1)
    modules = set(re.findall(r"^mod (\w+);", main, re.MULTILINE))
    dispatch = re.search(r"Command::" + variant + r"\b[^\n]*=>\s*(?:\{\s*)?([^\n]*)", main).group(1)
    return PUBLISHER / f"{next(name for name in re.findall(r'(\w+)::', dispatch) if name in modules)}.rs"


def load(**kwargs):
    from test_dagster_aws_collectors import load as collectors_load

    return collectors_load(**kwargs)


# A command that refuses an acceptance gate: it reports the gate's failed check on its table, then exits non-zero.
REFUSING_COMMAND = """
import base64, json, os, zlib

path = json.loads(zlib.decompress(base64.b64decode(os.environ["DAGSTER_PIPES_MESSAGES"])))["path"]
lines = [{"method": "opened", "params": {"extras": {}}},
         {"method": "report_asset_check", "params": {
             "asset_key": "iceberg/silver/port", "check_name": "data_go_kr_file_shrink", "passed": False,
             "severity": "ERROR", "metadata": {"rows": {"raw_value": 1, "type": "__infer__"}}}}]
with open(path, "a", encoding="utf-8") as messages:
    messages.write("".join(json.dumps({"__dagster_pipes_version": "0.1", **line}) + "\\n" for line in lines))
raise SystemExit("data_go_kr_file_shrink: 1 rows shrank past the 1000 rows before it")
"""


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class TheGatesAreChecksOfTheirTables(unittest.TestCase):
    """Each load's table carries the checks of the acceptance gates the
    gate list names it for, and what a failed command reported of a gate stands."""

    def test_each_lane_table_carries_the_gates_the_list_names_it_for(self):
        module, _ = load()
        from foundation_dagster import acceptance_gates

        specs = {(spec.asset_key, spec.name): spec for definition in module.defs.assets
                 for spec in getattr(definition, "check_specs", ()) if spec.name in acceptance_gates.gates()}
        tables = {key for definition in module.defs.assets for key in getattr(definition, "keys", ())
                  if key.path[0] == "iceberg"}
        named = {(dagster.AssetKey(["iceberg", *table.split(".", 1)]), gate)
                 for gate in acceptance_gates.gates() for table in acceptance_gates.tables(gate)}
        self.assertEqual(set(specs), {(key, gate) for key, gate in named if key in tables and module.commanded(gate)})
        port = dagster.AssetKey(["iceberg", "silver", "port"])
        self.assertTrue(specs[(port, "data_go_kr_file_shrink")].blocking, "a gate that refuses blocks")
        # Only the table health check judges it: no run of the lane could give it a verdict.
        real_transaction = dagster.AssetKey(["iceberg", "silver", "real_transaction"])
        self.assertIn(real_transaction, tables)
        self.assertNotIn((real_transaction, "parcel_source_resolution"), specs)

    def test_a_failed_run_s_own_verdict_stands_and_a_refused_gate_beside_it(self):
        module, collect_lane = load()
        port = dagster.AssetKey(["iceberg", "silver", "port"])

        class Reported:
            def get_results(self, implicit_materializations):
                return [dagster.AssetCheckResult(asset_key=port, check_name="data_go_kr_file_shrink", passed=False,
                                                 severity=dagster.AssetCheckSeverity.ERROR),
                        dagster.AssetCheckResult(asset_key=port, check_name=module.LOADED, passed=True),
                        dagster.MaterializeResult(asset_key=port)]

        own = dagster.AssetCheckResult(asset_key=port, check_name=module.LOADED, passed=False,
                                       severity=dagster.AssetCheckSeverity.ERROR)
        results = module.step_results(collect_lane.Report(failed="exited 1", record=Reported()), [own], {},
                                      decided=True)
        self.assertEqual([(type(result).__name__, result.check_name, result.passed) for result in results],
                         [("AssetCheckResult", "data_go_kr_file_shrink", False), ("AssetCheckResult", module.LOADED, False)])

    def test_a_command_that_fails_hands_back_the_gate_it_refused(self):
        module, collect_lane = load()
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
        refused = evaluations["data_go_kr_file_shrink"]
        self.assertFalse(refused.passed)
        self.assertEqual(refused.metadata["rows"].value, 1)

    def test_a_run_that_judged_no_gate_ends_with_each_not_judged_and_a_verdict_stands_over_it(self):
        """W135 2026-12-10: a first version is judged against nothing, so its command reports no gate; the step still
        gives Dagster every declared check, not judged (WARN, raises no alarm), and a reported verdict wins."""
        module, collect_lane = load()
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
        module, collect_lane = load()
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

    def test_a_contract_run_that_changed_no_table_skips_what_was_counted(self):
        # Coordinator 2026-12-16 (W144): a check that did not run because nothing changed gives no evaluation, so Dagster
        # records it skipped and the step still succeeds; a WARN is always a finding. So does one of a table whose rows
        # are held: it was not judged.
        module, collect_lane, check = self.contract()
        [key, *_] = check.check_keys
        held = [(".".join(key.asset_key.path[1:]), key.name, False, "WARN", {module.alerts.NOT_JUDGED: "held"})]
        with mock.patch.object(collect_lane, "contract_checks", return_value=held), \
                mock.patch.object(collect_lane, "settle_candidates", return_value=[]):
            self.assertEqual(self.evaluations(module, check), {})
        waits = collect_lane.NotReady("no catalog client")
        with mock.patch.object(collect_lane, "contract_checks", side_effect=waits), \
                mock.patch.object(collect_lane, "settle_candidates", side_effect=waits):
            self.assertEqual(self.evaluations(module, check), {})

    def test_a_contract_run_that_changed_its_tables_judges_every_check_and_a_verdict_stands(self):
        module, collect_lane, check = self.contract()
        keys = sorted(check.check_keys, key=lambda key: (key.asset_key.to_user_string(), key.name))
        self.assertGreater(len(keys), 1)
        first = keys[0]
        judged = [(".".join(first.asset_key.path[1:]), first.name, True, "ERROR", {})]
        # The run changed its tables (each latest materialization records its commit, changed_in), and the catalog
        # judged one check; the op judges the rest itself (no such table: ERROR), and its blocking checks fail the step.
        with mock.patch.object(module, "changed_in", return_value=True), \
                mock.patch.object(collect_lane, "contract_checks", return_value=judged), \
                mock.patch.object(module, "latest_evaluations", return_value=lambda wanted: {}), \
                mock.patch.object(module, "approved_first_build", return_value={}), \
                mock.patch.object(collect_lane, "settle_candidates", return_value=[]):
            found = self.evaluations(module, check, succeeds=False)
        self.assertTrue(found[(first.asset_key, first.name)].passed)
        for key in keys[1:]:
            evaluation = found[(key.asset_key, key.name)]
            self.assertFalse(evaluation.passed)
            self.assertEqual(evaluation.severity, dagster.AssetCheckSeverity.ERROR, key)


    def test_a_current_table_the_lane_writes_is_not_read_for_a_contract_it_does_not_have(self):
        # 2026-12-17: gold_search_name_versions_build loaded, then its contract step failed reading
        # gold.search_name__current.odcs.yaml: a current table has no contract; its parent's is judged.
        module, collect_lane = load()
        platform, declaration = collect_lane.contract(), collect_lane.lakekeeper_declaration()
        lane = "gold_search_name_versions_build"
        self.assertIn("gold.search_name__current", declaration["lanes"][lane]["write"])
        check = module.contract_definitions(lane, platform["collect"]["lanes"][lane], platform, declaration)
        asked = []
        with mock.patch.object(module, "changed_in", return_value=True), \
                mock.patch.object(collect_lane, "contract_checks",
                                  side_effect=lambda job_id, tables, *rest, **named: asked.append(tables) or []), \
                mock.patch.object(module, "latest_evaluations", return_value=lambda wanted: {}), \
                mock.patch.object(module, "approved_first_build", return_value={}), \
                mock.patch.object(collect_lane, "settle_candidates", return_value=[]):
            self.evaluations(module, check, succeeds=False)
        self.assertEqual(asked, [["gold.search_name"]])

@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryCheckALaneDeclaresHasItsReporter(unittest.TestCase):
    """W134 2026-12-10 (W129 found it): every run of lineage_stewardship failed after its work with "did not yield or
    return expected outputs {...legal_dong_pairing_land_polygons}": the lane declared a gate its command never reported
    (the pairing's rules judged it as a child without the Pipes session). Since #2222 such a check is not judged on
    every run instead, which hides it the same. A lane declares a check only where something reports it: the step
    itself in every path, the run's summary, or the lane's command."""

    def test_every_check_a_lane_declares_has_its_reporter(self):
        module, collect_lane = load()
        from foundation_dagster import acceptance_gates, contract_rules

        lanes = collect_lane.contract()["collect"]["lanes"]
        step = {module.READY, module.LOADED, module.COLLECTED, module.UNFETCHED, module.WITHIN_TIME_LIMIT,
                module.NOT_STOPPED, module.WITHIN_BUDGET}
        findings = module.findings
        bake = command_source(findings.COMMAND).read_text(encoding="utf-8")
        versions = command_source(findings.VERSIONS_COMMAND).read_text(encoding="utf-8")
        profiles = (PUBLISHER / "industrial_complex_gold_profile_export.rs").read_text(encoding="utf-8")
        builds = (PUBLISHER / "kind_versions_build.rs").read_text(encoding="utf-8")
        passes = (PUBLISHER / "silver_load_lane.rs").read_text(encoding="utf-8")
        roster = command_source(findings.ROSTER_COMMAND).read_text(encoding="utf-8")
        accounts = (REPOSITORY / "platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/"
                    "lakehouse_data_commit/row_account.rs").read_text(encoding="utf-8")
        children = {command: command_source(command).read_text(encoding="utf-8")
                    for command in (findings.FACTS_COMMAND, findings.PAPERS_COMMAND)}
        contract_step = inspect.getsource(collect_lane.contract_checks)
        declared, unreported = set(), set()
        # A lane's load step, and its contract step, whose rules contract_judge judges and which reports load_clean.
        for definition in [*module.defs.assets, *module.defs.asset_checks]:
            job_id = (getattr(getattr(definition, "node_def", None), "name", None) or "").removesuffix("_contract")
            if job_id not in lanes:
                continue
            lane = lanes[job_id]
            for spec in definition.check_specs:
                if spec.name.startswith(contract_rules.PREFIX):
                    continue
                declared.add(spec.name)
                if spec.name in step or spec.name in lane.get("summary_checks", {}):
                    continue
                if spec.name in acceptance_gates.gates():
                    sources = acceptance_gates.gate(spec.name)["implementation"]["evaluatedBy"]
                    if any(reports(REPOSITORY / source, spec.name) for source in sources):
                        continue
                elif spec.name == findings.SERVED_CURRENT and lane["command"] == findings.COMMAND \
                        and "pipes::Findings" in bake:
                    continue
                elif spec.name == findings.HEADS_WARM and lane["command"] == findings.COMMAND \
                        and "heads_unwarmed" in bake:
                    continue
                elif spec.name == findings.LOAD_CLEAN and lane["command"] in findings.LOAD_COMMANDS \
                        and '"to_see": found' in passes:
                    continue
                elif spec.name == findings.LOAD_ON_TIME and lane["command"] in findings.LOAD_COMMANDS \
                        and '"late": late' in passes:
                    continue
                elif spec.name == findings.VALUES_READ and lane["command"] in findings.VALUE_COMMANDS \
                        and "UNREAD_VALUES: self.cells" in accounts:
                    continue
                elif spec.name == findings.LOAD_CLEAN and lane["command"] == findings.ROSTER_COMMAND \
                        and '"to_see": missing_offices(' in roster:
                    continue
                elif spec.name == findings.LOAD_CLEAN and lane["command"] in children \
                        and '"to_see": unreachable' in children[lane["command"]]:
                    continue
                elif spec.name == findings.LOAD_CLEAN and collect_lane.cut_into_sido(job_id, lane) \
                        and '"held": held' in builds:
                    continue
                elif spec.name == findings.FIRST_SIDO_HELD and lane["command"] == findings.COMMAND \
                        and "findings.first_sido = Some(" in bake:
                    continue
                elif spec.name == findings.SERVED_MATCHES_GOLD and lane["command"] == findings.COMMAND \
                        and "findings.served_vs_gold = Some(" in bake:
                    continue
                elif spec.name == findings.SERVED_MATCHES_GOLD and lane["command"] == findings.PROFILE_COMMAND \
                        and '"served_vs_gold": verified' in profiles:
                    continue
                elif spec.name == findings.BASE_PINS_HELD and lane["command"] == findings.VERSIONS_COMMAND \
                        and '"lost_base_pins"' in versions and "with_findings(" in versions:
                    continue
                elif spec.name == module.sido_partitions.CHECK \
                        and lane["command"] == findings.VERSIONS_COMMAND and '"sidos": sidos' in builds:
                    # The collector judges it from the build's summary `sidos` (sido_partitions.results).
                    continue
                elif spec.name == module.court_sale_days.CHECK and "court_sale_days.check(read, publish)" in contract_step:
                    continue
                unreported.add((job_id, spec.name))
        self.assertIn("legal_dong_pairing_land_polygons", declared)
        self.assertIn(findings.SERVED_CURRENT, declared)
        self.assertIn(findings.BASE_PINS_HELD, declared)
        self.assertIn("newest_edition_served", declared)
        self.assertEqual(unreported, set())

    def test_the_pairing_s_gate_is_relayed_to_the_command_that_starts_its_rules(self):
        from foundation_dagster import acceptance_gates

        (rules,) = acceptance_gates.gate("legal_dong_pairing_land_polygons")["implementation"]["evaluatedBy"]
        self.assertTrue(reports(REPOSITORY / rules, "legal_dong_pairing_land_polygons"))
        lane = command_source("run-lineage-stewardship").read_text(encoding="utf-8")
        # The rules run in the publisher's own pairing commands, the lane command's children, whose relayed
        # verdicts the command takes as its own.
        self.assertRegex(lane, r"fn publisher\([^)]*\)[^{]*\{[^}]*child\(command,")
        self.assertRegex(lane, r"fn child\([^)]*\)[^{]*\{[^}]*pipes::child_of_the_run\(")

    def test_a_price_vintage_s_history_gate_is_relayed_to_the_command_that_starts_it(self):
        lane = command_source("build-unit-official-price-versions").read_text(encoding="utf-8")
        self.assertIn("pipes::child_of_the_run(&mut child)", lane)
        self.assertRegex(lane, r"gates\s*\.take\(\)")
