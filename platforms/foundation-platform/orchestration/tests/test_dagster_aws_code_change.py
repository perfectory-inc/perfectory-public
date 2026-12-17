"""A load whose code changed (owner 2026-12-17, root ADR-0635 addendum of that day): it is held until the owner's
approved run, or, for a Gold that commits a 시도 at a time, probes one 시도 and settles when nothing moved. The run harness
is test_dagster_aws_collectors' (imported as a module, so its tests are not collected here twice)."""

import sys
import unittest
from unittest import mock

import test_dagster_aws_collectors as base


@unittest.skipIf(base.dagster is None, "Dagster is not installed here")
class ACodeChange(unittest.TestCase):
    run_lane = base.WhatARunReports.run_lane
    checks = base.WhatARunReports.checks
    materialized = base.WhatARunReports.materialized

    def test_a_load_under_new_code_is_held_until_approved_and_a_one_sido_run_settles_nothing(self):
        # Owner 2026-12-17: a code change alone never starts a national run. A load whose tables settled under another
        # code version asks nothing (no Pipes session, nothing materialized, no alarm) until a person's run carries
        # the approval; a run of one 시도 is no settled table.
        module, collect_lane = base.load(hosted=set())
        self.JOB = "industrial_land_sale_notice_silver"
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        instance = base.dagster.DagsterInstance.ephemeral()
        called = []

        def changed(*args, **kwargs):
            called.append(1)
            return base.ran("changed")

        def run(tags=None):
            with mock.patch.object(collect_lane, "collect", changed), \
                    mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"), \
                    mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
                return base.dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags)

        first, _ = self.run_lane(changed, instance)
        self.assertEqual(len(called), 1)
        held = run()
        self.assertTrue(held.success)
        self.assertEqual(len(called), 1, "the command did not run")
        self.assertEqual(self.materialized(held), set())
        self.assertEqual(self.checks(held), {"ready": True, "loaded": False, "within_time_limit": True,
                                             "not_stopped": True})
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {first.run_id})
        one = run({module.APPROVED_TAG: "one 시도 check", collect_lane.SIDO_TAG: "36"})
        self.assertTrue(one.success)
        self.assertEqual(len(called), 2)
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {first.run_id},
                         "one 시도 settles nothing")
        national = run({module.APPROVED_TAG: "cost estimate approved"})
        self.assertTrue(national.success)
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {national.run_id})

    def test_a_held_gold_that_commits_by_sido_probes_one_sido_and_settles_only_when_nothing_moved(self):
        # Owner 2026-12-17: a code change builds one 시도 first; the same result settles with no national run and the
        # build keeps the version the table was built under; another result stays on the January list.
        _, collect_lane = base.load(hosted=set())
        platform = collect_lane.contract()
        job_id = next(name for name, lane in sorted(platform["collect"]["lanes"].items())
                      if lane["command"] == "run-gold-versions"
                      and collect_lane.job(name).get("commits") == collect_lane.AS_IT_GOES)
        instance = base.dagster.DagsterInstance.ephemeral()
        envs = []

        def lane_run(module, outcome, summary=None, tags=None):
            asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                         and definition.node_def.name == job_id)

            def launcher(*args, **kwargs):
                def launch(argv, env):
                    envs.append(env)
                    return collect_lane.Report(outcome=outcome, summary=summary or {})
                return launch

            def collect(job_id, run_id, secrets, parameters, vendor, log, launch, **_):
                report = launch(["publisher"], {})
                return {**base.ran(outcome), "report": report}

            with mock.patch.object(module, "pipes_launcher", launcher), \
                    mock.patch.object(collect_lane, "collect", collect), \
                    mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
                result = base.dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags)
            self.assertTrue(result.success)
            return result, asset

        def settled(asset):
            return {module.alerts.settled(instance, each).run_id for each in asset.keys}

        def labels(result):
            [event, *_] = result.get_asset_materialization_events()
            return {name: value.value for name, value in event.materialization.metadata.items()}

        module, _ = base.load(hosted=set())
        first, _ = lane_run(module, "changed")
        partitions = f"{platform['collect']['lanes'][job_id]['env_prefix']}_PARTITIONS"
        sido = platform["collect"]["probe"]["sido"]
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"):
            module, _ = base.load(hosted=set())
            probe, asset = lane_run(module, "unchanged", {"base_code_version": "built-under"})
            self.assertEqual(envs[-1][partitions], sido)
            self.assertEqual(labels(probe)[module.PROBE], f"same in 시도 {sido}")
            self.assertEqual(labels(probe)[module.EFFECTIVE], "built-under")
            self.assertEqual(settled(asset), {probe.run_id})
            after, _ = lane_run(module, "unchanged")
            self.assertNotIn(partitions, envs[-1], "settled: no probe, no hold")
            self.assertEqual(envs[-1][collect_lane.CODE_VERSION_ENV], "built-under")
            self.assertEqual(labels(after)[module.EFFECTIVE], "built-under")
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "state-only-code"):
            # The probe's 시도 appended nothing but its state commit: a change by its outcome, the same by its diff.
            module, _ = base.load(hosted=set())
            state_only, asset = lane_run(module, "changed", {"base_code_version": "built-under", "diff": {
                "built": 7, "added": 0, "changed": 0, "removed": 0, "current_in_range": 7}})
            self.assertEqual(labels(state_only)[module.PROBE], f"same in 시도 {sido}")
            self.assertEqual(settled(asset), {state_only.run_id})
            after, _ = lane_run(module, "unchanged")
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "newer-code"):
            module, _ = base.load(hosted=set())
            differs, asset = lane_run(module, "changed")
            self.assertEqual(envs[-1][partitions], sido)
            self.assertEqual(labels(differs)[module.PROBE], f"differs in 시도 {sido}")
            self.assertEqual(settled(asset), {after.run_id}, "one 시도's run settles nothing")
        self.assertNotEqual(first.run_id, after.run_id)

    def test_a_held_bake_runs_told_its_unsettled_code_and_settles_when_it_patched_or_waits_for_a_full(self):
        # A by-PNU bake patches only what Gold changed: under new code it runs, told the code version, and only a full
        # generation the release asks for waits (its command says waiting) for the owner's approved national run.
        _, collect_lane = base.load(hosted=set())
        platform = collect_lane.contract()
        job_id = next(name for name, lane in sorted(platform["collect"]["lanes"].items())
                      if lane["command"] == "run-by-pnu-bake")
        held = f"{platform['collect']['lanes'][job_id]['env_prefix']}_CODE_FULL_HELD"
        instance = base.dagster.DagsterInstance.ephemeral()
        envs = []

        def lane_run(module, outcome):
            asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                         and definition.node_def.name == job_id)

            def launcher(*args, **kwargs):
                def launch(argv, env):
                    envs.append(env)
                    return collect_lane.Report(outcome=outcome, summary={})
                return launch

            def collect(job_id, run_id, secrets, parameters, vendor, log, launch, **_):
                report = launch(["publisher"], {})
                if outcome == collect_lane.WAITING:
                    raise collect_lane.NotReady("a full generation from the release waits", report)
                return {**base.ran(outcome), "report": report}

            with mock.patch.object(module, "pipes_launcher", launcher), \
                    mock.patch.object(collect_lane, "collect", collect), \
                    mock.patch.dict(sys.modules, {"boto3": mock.MagicMock()}):
                result = base.dagster.materialize([asset], instance=instance, raise_on_error=False)
            self.assertTrue(result.success)
            return result, asset

        def settled(asset):
            return {module.alerts.settled(instance, each).run_id for each in asset.keys}

        module, _ = base.load(hosted=set())
        first, _ = lane_run(module, "changed")
        self.assertNotIn(held, envs[-1])
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"):
            module, _ = base.load(hosted=set())
            _, asset = lane_run(module, collect_lane.WAITING)
            self.assertEqual(envs[-1][held], "new-code", "the held bake ran, told its code version")
            self.assertEqual(settled(asset), {first.run_id}, "a waiting full settles nothing")
            patched, asset = lane_run(module, "changed")
            self.assertEqual(settled(asset), {patched.run_id})

    def test_a_silver_refresh_under_new_code_is_not_held_as_it_rebuilds_nothing_it_loaded(self):
        # Its run loads a release no run loaded (silver_refresh decide_run): a hold would only keep the next one out.
        module, collect_lane = base.load(hosted=set())
        lanes = collect_lane.contract()["collect"]["lanes"]
        refresh = [lane for lane in lanes.values()
                   if lane["command"] == "run-silver-refresh" and collect_lane.started_by_inputs(lane)]
        self.assertTrue(refresh)
        for lane in refresh:
            self.assertIsNone(module.held(lane, {}, [("new-code", "old-code")]))
        gold = next(lane for lane in lanes.values() if lane["command"] == "run-gold-versions")
        self.assertEqual(module.held(gold, {}, [("new-code", "old-code")]), "new-code")


if __name__ == "__main__":
    unittest.main()
