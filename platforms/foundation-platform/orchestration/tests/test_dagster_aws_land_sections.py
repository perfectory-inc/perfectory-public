"""The sections of the land document are assets of their own: each starts on the tables its folder reads, is made at its
folder's code version, waits for an approval and is refused by itself (lanes.py, collect_lane.sections). The run harness is
test_dagster_aws_collectors' (imported as a module, so its tests are not collected here twice)."""

import unittest
from unittest import mock

import test_dagster_aws_collectors as base
from fake_aws import fake_boto3

JOB = "land_sections_sync"
SIDOS = ["11", "12", "26"]


@unittest.skipIf(base.dagster is None, "Dagster is not installed here")
class ASectionIsAnAssetOfItsOwn(unittest.TestCase):
    def setUp(self):
        self.module, self.collect_lane = base.load()
        self.platform = self.collect_lane.contract()
        self.lane = self.platform["collect"]["lanes"][JOB]
        self.asset = next(each for each in self.module.defs.assets
                          if getattr(each, "node_def", None) and each.node_def.name == JOB)
        self.instance = base.dagster.DagsterInstance.ephemeral()

    def key(self, name):
        return base.dagster.AssetKey(["collect", JOB, name])

    def stood(self, *names, version=None, sidos=SIDOS):
        """Sections `names` were last made in `sidos` under `version`, by default the one they have now."""
        for name in names:
            tags = {"dagster/data_version": "1",
                    "dagster/code_version": version or self.asset.code_versions_by_key[self.key(name)]}
            for sido in sidos:
                self.instance.report_runless_asset_event(
                    base.dagster.AssetMaterialization(self.key(name), partition=sido, tags=tags))

    def run_of(self, *names, held=(), says=None, tags=None, sidos=SIDOS):
        """A run of sections `names` in `sidos` whose command refuses `held` ((section, 시도)) or raises `says`; and what the
        command was given, None when it was not started."""
        given = []

        def launcher(context, *_):
            def launch(_argv, env):
                given.append(env)
                # As open_pipes_session: the step owes an output of every asset it was asked for.
                context.set_requires_typed_event_stream()
            return launch

        def collect(_job, _run, _secrets, _parameters, _vendor, _log, launch, **_):
            launch(["publisher"], {})
            if says is not None:
                raise says
            return base.ran("changed", summary={"sidos": sidos, "held": [
                {"section": section, "sido": sido, "why": f"{section} of {sido} has too few lands"} for section, sido in held]})

        asked = {"partition_key": sidos[0]} if len(sidos) == 1 else {}
        several = {} if asked else dict(zip(self.collect_lane.PARTITION_RANGE_TAGS, (sidos[0], sidos[-1]), strict=True))
        with mock.patch.object(self.module, "pipes_launcher", launcher), \
                mock.patch.object(self.collect_lane, "collect", collect), fake_boto3():
            run = base.dagster.materialize([self.asset], selection=[self.key(name) for name in names], instance=self.instance,
                                           raise_on_error=False, tags={**several, **(tags or {})}, **asked)
        return run, given[0] if given else None

    def made(self, run):
        return {(event.asset_key.path[-1], event.partition) for event in run.get_asset_materialization_events()}

    def verdicts(self, run, check):
        """{(section, 시도): whether `check` passed} as the run said it."""
        return {(said.asset_key.path[-1], said.partition): said.passed for event in run.all_events
                if event.event_type_value == "ASSET_CHECK_EVALUATION"
                and (said := event.asset_check_evaluation_data).check_name == check}

    def asked_for(self, env):
        return dict(pair.split("=") for pair in env[f"{self.lane['env_prefix']}_SECTIONS"].split(","))

    def test_it_starts_on_the_tables_its_folder_reads_and_holds_its_own_checks(self):
        folders = {path.parent.name for path in (base.PLATFORM / "datasets" / self.lane["sections"]).glob("*/document.sql")}
        self.assertEqual({key.path[-1] for key in self.asset.keys}, folders)
        starts = {key.path[-1]: {dep.to_user_string() for dep in deps} for key, deps in self.asset.asset_deps.items()}
        gas = "iceberg/silver/building_energy_monthly_gas"
        self.assertEqual({name for name, deps in starts.items() if gas in deps}, {"energy"})
        for name, deps in starts.items():
            self.assertLessEqual({"iceberg/gold/place_id_registry", "collect/parcel_places_sync"}, deps, name)
            self.assertFalse([dep for dep in deps if dep.endswith("_collect")], "its rows are the tables', not the collector's")
            self.assertEqual({key.name for key in self.asset.check_keys if key.asset_key == self.key(name)}, {
                self.module.READY, self.module.LOADED, self.module.NOT_STOPPED, self.module.WITHIN_BUDGET,
                self.module.sido_partitions.CHECK, self.module.findings.LOAD_CLEAN}, name)
        [switch] = (each for each in self.module.defs.assets
                    if getattr(each, "node_def", None) and each.node_def.name == "serving_edition_switch")
        self.assertLessEqual(set(self.asset.keys), {dep for deps in switch.asset_deps.values() for dep in deps},
                             "what puts an edition in service waits for every section")

    def test_a_run_makes_the_sections_it_was_asked_for_each_at_its_own_version(self):
        self.stood("energy", "deals")
        for sidos in (SIDOS, ["36"]):
            self.stood("energy", "deals", sidos=sidos)
            run, env = self.run_of("energy", "deals", sidos=sidos)
            self.assertTrue(run.success)
            self.assertEqual(self.asked_for(env), {
                name: self.asset.code_versions_by_key[self.key(name)] for name in ("energy", "deals")})
            self.assertEqual(env[f"{self.lane['env_prefix']}_PARTITIONS"], ",".join(sidos))
            self.assertNotIn(self.module.code_change.REBUILD_ENV, env)
            self.assertEqual(self.made(run), {(name, sido) for name in ("energy", "deals") for sido in sidos})

    def test_one_whose_code_waits_for_an_approval_steps_aside_for_the_others(self):
        self.stood("energy", version="an older folder's")
        self.stood("deals")
        run, env = self.run_of("energy", "deals")
        self.assertTrue(run.success)
        self.assertEqual(set(self.asked_for(env)), {"deals"})
        self.assertEqual(self.made(run), {("deals", sido) for sido in SIDOS})
        self.assertEqual(set(self.verdicts(run, self.module.READY).values()), {True}, "no waiting tick asks for it again")
        alone, env = self.run_of("energy")
        self.assertTrue(alone.success)
        self.assertEqual((env, self.made(alone)), (None, set()))
        # Approved, it is made with the others, and the command is told the one version the approval is of.
        both, env = self.run_of("energy", "deals", tags={self.module.APPROVED_TAG: "priced"})
        self.assertEqual(set(self.asked_for(env)), {"energy", "deals"})
        self.assertEqual(env[self.module.code_change.REBUILD_ENV], self.collect_lane.code_version(self.lane))
        self.assertEqual(len(self.made(both)), 2 * len(SIDOS))

    def test_an_approval_is_of_the_lane_s_one_version_however_many_sections_wait(self):
        whole, one = self.collect_lane.code_version(self.lane), self.asset.code_versions_by_key[self.key("energy")]
        self.stood("deals")
        for version, approved in ((whole, "priced"), (one, "")):
            platform = {"checks": {"code_changed": {"approved": {JOB: {"version": version, "approved": "priced"}}}}}
            for names in (["energy"], ["energy", "deals"], ["energy", "factories"]):
                versions = self.module.settled_versions(self.instance, self.lane, [self.key(name) for name in names], "11")
                self.assertEqual(self.module.code_change.approval(platform, JOB, {}, versions), approved, names)
        plans = []
        job = next(each for each in self.module.defs.jobs if each.name == self.module.lane_job_name(JOB))
        for version in (whole, one):
            changed = {**self.platform["checks"]["code_changed"], "approved": {
                JOB: {"version": version, "approved": "priced", "max_cost_usd": 1}}, "approved_stop_usd": 1}
            platform = {**self.platform, "checks": {**self.platform["checks"], "code_changed": changed}}
            plans.append(len(self.module.approved_rebuilds.sensors(
                {JOB: job}, [self.asset], platform, None, self.collect_lane.lakekeeper_declaration(), {}, {})))
        self.assertEqual(plans, [1, 0])

    def test_one_refused_in_a_sido_stays_as_it_was_there_alone_and_fails_the_run(self):
        every = {(name, sido) for name in ("energy", "deals") for sido in SIDOS}
        self.stood("energy", "deals")
        for held in ({("energy", "12")}, {("energy", sido) for sido in SIDOS}):
            run, _ = self.run_of("energy", "deals", held=held)
            self.assertFalse(run.success)
            self.assertEqual(self.made(run), every - held)
            self.assertEqual({of for of, passed in self.verdicts(run, self.module.NOT_STOPPED).items() if not passed}, held)
            self.assertEqual(self.verdicts(run, self.module.findings.LOAD_CLEAN), {("energy", None): False, ("deals", None): True})
        run, _ = self.run_of("energy", "deals", held=every)
        self.assertFalse(run.success)
        self.assertEqual(self.made(run), set())

    def test_each_of_a_run_that_waits_is_asked_for_again(self):
        self.stood("energy", "deals")
        waits = self.collect_lane.NotReady("gold.place_id_registry", self.collect_lane.Report(waiting="gold.place_id_registry"))
        run, _ = self.run_of("energy", "deals", says=waits)
        self.assertEqual(self.verdicts(run, self.module.READY), {
            (name, sido): False for name in ("energy", "deals") for sido in SIDOS})


if __name__ == "__main__":
    unittest.main()
