"""A load whose code changed (owner 2026-12-17): it is held until the owner's
approved run, or, for a Gold that commits a 시도 at a time, probes one 시도 and settles when nothing moved. The run harness
is test_dagster_aws_collectors' (imported as a module, so its tests are not collected here twice)."""

import unittest
from unittest import mock

import test_dagster_aws_collectors as base
from fake_aws import fake_boto3
from foundation_dagster import prod_check
from foundation_dagster import task_lane


# The jobs of a load that run under new code with no approval, by what their name ends in: why.
UNHELD = {
    "_rehearsal": "a person alone starts it, and it commits nothing",
    "_rollback": "a person alone starts it, and it names what an earlier bake published",
    "_inputs": "a tile lane's read of catalog metadata",
    "_manifest": "it names the releases already served",
    "_address": "the same tiles under another address: held, the map would be empty the day the address changes",
}


@unittest.skipIf(base.dagster is None, "Dagster is not installed here")
class ACodeChange(unittest.TestCase):
    run_lane = base.WhatARunReports.run_lane
    checks = base.WhatARunReports.checks
    materialized = base.WhatARunReports.materialized

    def test_a_load_under_new_code_is_held_until_approved_and_a_one_sido_run_settles_nothing(self):
        # Owner 2026-12-17: a code change alone never starts a national run. A load whose tables settled under another
        # code version asks nothing (no Pipes session, nothing materialized, no alarm) until a person's run carries
        # the approval; a run of one 시도 is no settled table.
        module, collect_lane = base.load()
        self.JOB = "industrial_land_sale_notice_silver"
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        instance = base.dagster.DagsterInstance.ephemeral()
        called = []

        def changed(*args, **kwargs):
            called.append(1)
            return base.ran_current(self.JOB, "changed")

        def run(tags=None, sido=""):
            with mock.patch.object(collect_lane, "collect", changed), \
                    mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"), \
                    fake_boto3():
                return base.dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags,
                                                run_config={"ops": {self.JOB: {"config": {"sido": sido}}}})

        first, _ = self.run_lane(changed, instance)
        self.assertEqual(len(called), 1)
        held = run()
        self.assertTrue(held.success)
        self.assertEqual(len(called), 1, "the command did not run")
        self.assertEqual(self.materialized(held), set())
        self.assertEqual(self.checks(held), {"ready": True, "loaded": False, "within_time_limit": True,
                                             "not_stopped": True, "within_retry_budget": True})
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {first.run_id})
        one = run({module.APPROVED_TAG: "one 시도 check"}, sido="36")
        self.assertTrue(one.success)
        self.assertEqual(len(called), 2)
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {first.run_id},
                         "one 시도 settles nothing")
        national = run({module.APPROVED_TAG: "cost estimate approved"})
        self.assertTrue(national.success)
        self.assertEqual({module.alerts.settled(instance, each).run_id for each in asset.keys}, {national.run_id})
        self.assertEqual(prod_check.UNSETTLING_LABELS, (module.sido_partitions.ONE_SIDO, module.alerts.CANDIDATE))

    def test_no_job_of_a_load_under_new_code_launches_anything_without_its_approval(self):
        # Every kind of lane, found from the definitions: a new kind is held here or names itself in UNHELD. As the
        # approved plan asks for a lane below an approved one, and a lane cut into 시도 for the probe's.
        module, collect_lane = base.load()
        platform = collect_lane.contract()
        loads = {name for name, lane in base.switched(collect_lane, platform["collect"]["lanes"]).items()
                 if module.code_change.rebuilds(lane)}
        repository = module.defs.get_repository_def()
        jobs = [job for job in map(repository.get_job, repository.job_names)
                if job.run_tags.get(collect_lane.LANE_TAG) in loads and not job.name.endswith(tuple(UNHELD))]
        self.assertEqual({job.run_tags[collect_lane.LANE_TAG] for job in jobs}, loads)
        instance, launched = base.dagster.DagsterInstance.ephemeral(), []

        def launch(*args, **kwargs):
            launched.append(1)
            raise RuntimeError("the command ran")

        # A merge judges the prefixes there are.
        dynamic = {job.partitions_def.name for job in jobs
                   if isinstance(job.partitions_def, base.dagster.DynamicPartitionsDefinition)}
        sido = platform["collect"]["probe"]["sido"]
        for name in dynamic:
            instance.add_dynamic_partitions(name, [sido])

        def run(job, tag):
            partition = sido if job.partitions_def is not None else None
            launched.clear()
            result = job.execute_in_process(instance=instance, partition_key=partition, tags={tag: "given"},
                                            raise_on_error=False)
            return result.success, len(launched), len(result.get_asset_materialization_events())

        before = ["the code before"]
        with mock.patch.object(module, "settled_code_version", lambda *a, **k: before[0]), \
                mock.patch.object(collect_lane, "collect", launch), \
                mock.patch.object(task_lane, "run", launch), fake_boto3():
            for job in jobs:
                with self.subTest(job=job.name):
                    self.assertEqual(run(job, collect_lane.PLAN_TAG), (False, 0, 0), "the plan must not take it for done")
            before[0] = None
            for name in ("by_pnu_parcel_bake_job", "zoning_tile_bake_prefixes", "silver_refresh_land_use_plan_editions",
                         "search_name_index_sync_job"):
                with self.subTest(never_built=name):
                    self.assertEqual(run(repository.get_job(name), "given-by-nobody")[1:], (0, 0))
                    self.assertEqual(run(repository.get_job(name), collect_lane.APPROVED_TAG), (False, 1, 0))

    def test_the_approved_plan_s_run_may_fill_a_large_table_first_and_still_waits_under_new_code(self):
        # A load whose own code stands is asked for by the plan alone: nothing else hands it the owner's approval.
        module, collect_lane = base.load()
        self.JOB = "industrial_land_sale_notice_silver"
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        instance, asked, given = base.dagster.DagsterInstance.ephemeral(), [], module.first_build_environment
        code_version = collect_lane.asset_code_version

        def approval(*args):
            asked.append(module.FIRST_BUILD_ENV in given(*args))
            return given(*args)

        def run(tags=None, code=code_version):
            with mock.patch.object(collect_lane, "collect", lambda *a, **k: base.ran_current(self.JOB, "changed")), \
                    mock.patch.object(module, "first_build_environment", approval), \
                    mock.patch.object(collect_lane, "asset_code_version", code), \
                    fake_boto3():
                return base.dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags).success

        plan = {collect_lane.PLAN_TAG: f"{self.JOB}@0"}
        self.assertFalse(run(plan), "one never built waits for its own approval")
        self.assertEqual(asked, [])
        self.assertTrue(run({module.APPROVED_TAG: "a first build"}))
        self.assertTrue(run())
        self.assertTrue(run(plan))
        self.assertEqual(asked, [True, False, True])
        self.assertFalse(run(plan, code=lambda *a, **k: "new-code"))
        self.assertEqual(len(asked), 3, "its own new code still waits for its own approval")

    def test_a_run_that_built_nothing_ends_as_a_failure_in_the_approved_plan_alone(self):
        # The plan takes a run's success for its lane rebuilt (approved_rebuilds.owed). 2026-12-29: a build whose input
        # held no rows succeeded in a minute, as it does outside the plan, where the waiting tick asks for it again.
        _, collect_lane = base.load()
        self.JOB = "industrial_land_sale_notice_silver"
        instance = base.dagster.DagsterInstance.ephemeral()

        def waits(*args, **kwargs):
            raise collect_lane.NotReady("silver.example, which holds no rows", base.ran_current(self.JOB, "waiting")["report"])

        def held(*args, **kwargs):  # an input's current table is not built, or a rollback holds the lane
            return base.ran_current(self.JOB, "held")

        def says_it_waits(*args, **kwargs):  # for a table that has no snapshot yet, with no check of it (parcel_registry_load.rs)
            return base.ran_current(self.JOB, "waiting")

        # The plan asks once more for the lane that switches the edition: its own run may wait for the edition's parts.
        switches = collect_lane.contract()["collect"]["serving_edition_lane"]
        for command, planned, succeeds in ((waits, None, True), (held, None, True), (waits, self.JOB, False), (held, self.JOB, False),
                                           (waits, switches, True), (held, switches, False),
                                           (says_it_waits, None, True), (says_it_waits, self.JOB, False)):
            with self.subTest(command=command.__name__, planned=planned):
                result, _ = self.run_lane(command, instance, tags={collect_lane.PLAN_TAG: f"{planned}@0"} if planned else None)
                self.assertEqual(result.success, succeeds)
                tags = instance.get_run_by_id(result.run_id).tags
                self.assertEqual(collect_lane.NO_RUN_RETRY.items() <= tags.items(), not succeeds, "nothing starts it again")

    def test_an_approved_run_that_reports_unchanged_under_new_code_settles_nothing_and_the_lane_stays_held(self):
        # Coordinator 2026-12-18 (A): a command that wrote nothing under the version it was asked to rebuild for did
        # not read it (code_change.outcome), so the version is not settled: no alarm, held again, on the January list.
        module, collect_lane = base.load()
        self.JOB = "industrial_land_sale_notice_silver"
        asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                     and definition.node_def.name == self.JOB)
        instance = base.dagster.DagsterInstance.ephemeral()
        said, called = ["changed"], []

        def command(*args, **kwargs):
            called.append(1)
            return base.ran_current(self.JOB, said[0])

        def run(tags=None):
            with mock.patch.object(collect_lane, "collect", command), \
                    mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"), \
                    fake_boto3():
                return base.dagster.materialize([asset], instance=instance, raise_on_error=False, tags=tags,
                                                run_config={"ops": {self.JOB: {"config": {"sido": ""}}}})

        def settled():
            return {module.alerts.settled(instance, each).run_id for each in asset.keys}

        first, _ = self.run_lane(command, instance)
        said[0] = "unchanged"
        unread = run({module.APPROVED_TAG: "cost estimate approved"})
        self.assertFalse(unread.success, "whoever approved it would take its success for a rebuild")
        self.assertEqual(len(called), 2)
        [event, *_] = unread.get_asset_materialization_events()
        self.assertEqual(event.materialization.metadata["outcome"].value, module.code_change.NOT_REBUILT)
        self.assertFalse(self.checks(unread)["loaded"])
        self.assertEqual(settled(), {first.run_id}, "the new version is not settled")
        self.assertTrue(run().success)
        self.assertEqual(len(called), 2, "held again without the owner's approval")
        # A command that read the version and found it owed nothing to write names it (code_change.REBUILT_UNDER).
        owed_nothing = dict(base.ran("unchanged"))
        owed_nothing["report"] = collect_lane.Report(outcome="unchanged",
                                                     summary={module.code_change.REBUILT_UNDER: "new-code"})
        with mock.patch.object(base, "ran_current", lambda _job, _word: owed_nothing):
            read = run({module.APPROVED_TAG: "cost estimate approved"})
        self.assertEqual(settled(), {read.run_id}, "it read the version, which owed nothing to write")

    def test_a_held_gold_that_commits_by_sido_probes_one_sido_and_settles_only_when_nothing_moved(self):
        # Owner 2026-12-17: a code change builds one 시도 first (its partition, sido_partitions); the same result lets
        # every other 시도 build under the version the table was built under; another result keeps them held for the
        # January list.
        _, collect_lane = base.load()
        platform = collect_lane.contract()
        job_id = next(name for name, lane in sorted(platform["collect"]["lanes"].items())
                      if lane["command"] == "run-gold-versions"
                      and collect_lane.job(name).get("commits") == collect_lane.AS_IT_GOES)
        instance = base.dagster.DagsterInstance.ephemeral()
        envs = []
        sido = platform["collect"]["probe"]["sido"]
        other, never = [code for code in platform["collect"]["sido_partitions"]["codes"] if code != sido][:2]

        def lane_run(module, outcome, partition, summary=None, tags=None, on=None):
            asset = next(definition for definition in module.defs.assets if getattr(definition, "node_def", None)
                         and definition.node_def.name == job_id)

            def launcher(context, *args, **kwargs):
                def launch(argv, env):
                    envs.append(env)
                    # As open_pipes_session: the step owes a result of every asset it was asked for.
                    context.set_requires_typed_event_stream()
                    return base.ran_current(job_id, outcome)["report"]._replace(summary=summary or {})
                return launch

            def collect(job_id, run_id, secrets, parameters, vendor, log, launch, **_):
                report = launch(["publisher"], {})
                return {**base.ran_current(job_id, outcome), "report": report}

            before = len(envs)
            with mock.patch.object(module, "pipes_launcher", launcher), \
                    mock.patch.object(collect_lane, "collect", collect), \
                    fake_boto3():
                result = base.dagster.materialize([asset], instance=on or instance, raise_on_error=False,
                                                  partition_key=partition, tags=tags)
            self.assertEqual(result.success, collect_lane.PLAN_TAG not in (tags or {}))
            return result, asset, envs[-1] if len(envs) > before else None

        def settled(asset, partition):
            return {module.alerts.settled(instance, each, partition).run_id for each in asset.keys}

        def labels(result):
            [event, *_] = result.get_asset_materialization_events()
            return {name: value.value for name, value in event.materialization.metadata.items()}

        module, _ = base.load()
        partitions = f"{platform['collect']['lanes'][job_id]['env_prefix']}_PARTITIONS"
        unbuilt, _, env = lane_run(module, "changed", sido)
        self.assertIsNone(env, "a first build is not a probe: it waits for its approval")
        self.assertEqual(self.materialized(unbuilt), set())
        approved = {collect_lane.APPROVED_TAG: "a first build"}
        first, _, env = lane_run(module, "changed", sido, tags=approved)
        self.assertEqual(env[partitions], sido, "a run builds its partition's 시도")
        several = dict(zip(collect_lane.PARTITION_RANGE_TAGS, ("11", "27"), strict=True))
        _, _, env = lane_run(module, "changed", None, tags=several)
        self.assertIsNone(env, "a run of several waits for its approval too, and none of them speaks for the others")
        _, _, env = lane_run(module, "changed", None, tags=approved | several, on=base.dagster.DagsterInstance.ephemeral())
        self.assertEqual(env[partitions], "11,12,26,27")
        lane_run(module, "changed", other, tags=approved)
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"):
            module, _ = base.load()
            held, asset, env = lane_run(module, "changed", other)
            self.assertIsNone(env, "another 시도 holds until the probe's settled")
            self.assertEqual(self.materialized(held), set())
            planned, _, env = lane_run(module, "changed", sido, tags={collect_lane.PLAN_TAG: "a-lane-above@approved"})
            self.assertIsNone(env, "below an approved lane, one not approved itself does not probe either")
            self.assertEqual(self.materialized(planned), set())
            probe, asset, env = lane_run(module, "unchanged", sido, {"base_code_version": "built-under"})
            self.assertEqual(env[partitions], sido)
            self.assertNotIn(collect_lane.CODE_VERSION_ENV, env)
            self.assertEqual(labels(probe)[module.PROBE], f"same in 시도 {sido}")
            self.assertEqual(labels(probe)[module.EFFECTIVE], "built-under")
            self.assertEqual(settled(asset, sido), {probe.run_id})
            after, _, env = lane_run(module, "unchanged", other)
            self.assertEqual((env[partitions], env[collect_lane.CODE_VERSION_ENV]), (other, "built-under"))
            self.assertEqual(labels(after)[module.EFFECTIVE], "built-under")
            self.assertEqual(settled(asset, other), {after.run_id})
            under = [module.code_environment(instance, min(asset.keys), [("v", "v")], parts)
                     for parts in ([sido, other], [sido, other, never])]
            self.assertEqual(under, [{collect_lane.CODE_VERSION_ENV: "built-under"}, {}],
                             "a run of several builds under the version all of them were built under")
            _, _, env = lane_run(module, "changed", never)
            self.assertIsNone(env, "a 시도 never built does not build on the probe's word")
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "state-only-code"):
            # The probe's 시도 appended nothing but its state commit: a change by its outcome, the same by its diff.
            module, _ = base.load()
            state_only, asset, _ = lane_run(module, "changed", sido, {"base_code_version": "built-under", "diff": {
                "built": 7, "added": 0, "changed": 0, "removed": 0, "current_in_range": 7}})
            self.assertEqual(labels(state_only)[module.PROBE], f"same in 시도 {sido}")
            self.assertEqual(settled(asset, sido), {state_only.run_id})
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "newer-code"):
            module, _ = base.load()
            differs, asset, env = lane_run(module, "changed", sido)
            self.assertEqual(env[partitions], sido)
            self.assertEqual(labels(differs)[module.PROBE], f"differs in 시도 {sido}")
            self.assertEqual(settled(asset, sido), {differs.run_id}, "the probe's 시도 is built under the new code")
            _, _, env = lane_run(module, "changed", other)
            self.assertIsNone(env, "the others stay held for the owner's approved run")
            self.assertEqual(settled(asset, other), {after.run_id})
        self.assertNotEqual(first.run_id, after.run_id)

    def test_one_run_of_every_sido_under_new_code_builds_the_probe_s_alone_and_the_next_one_the_rest(self):
        # The day's one start of a lane cut into 시도 asks for all of them; what is held is not made, so it is asked again.
        module, collect_lane = base.load()
        platform = collect_lane.contract()
        job, table = "gold_parcel_factories_versions_build", "gold.parcel_factory"
        key, sido = module.table_key(table), platform["collect"]["probe"]["sido"]
        codes = platform["collect"]["sido_partitions"]["codes"]
        every, instance, envs = collect_lane.every_sido(platform), base.dagster.DagsterInstance.ephemeral(), []

        def run(word, summary=None, on=instance):
            def collect(job_id, run_id, secrets, parameters, vendor, log, launch, **_):
                return base.ran(word, committed=[table] if word == "changed" else (), summary=summary)

            real = module.sido_partitions.environment
            with mock.patch.object(module.sido_partitions, "environment",
                                   lambda lane, parts, *asked: envs.append(parts) or real(lane, parts, *asked)):
                result, *_ = base.ran_through_its_contract(job, collect, instance=on, tags=every)
            self.assertTrue(result.success)
            return result, envs[-1]

        def settled():
            return {each: module.alerts.settled(instance, key, each).run_id for each in codes}

        before, built = run("changed")
        self.assertEqual((built, set(settled().values())), (codes, {before.run_id}))
        self.assertEqual(list(module.finished(instance, [table], "another")), [table])
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "new-code"):
            probe, built = run("changed", {"base_code_version": "built-under", "diff": {"added": 0, "changed": 0, "removed": 0}})
            self.assertEqual(built, [sido])
            self.assertEqual(settled(), {**dict.fromkeys(codes, before.run_id), sido: probe.run_id})
            self.assertEqual(module.finished(instance, [table], "another"), {}, "its 시도 are of two code versions")
            rest, built = run("changed")
            self.assertEqual((built, set(settled().values())), (codes, {rest.run_id}))
            self.assertEqual(module.finished(instance, [table], "another"), {table: "built-under"},
                             "new code that changed no row leaves the rows under the version that built them")
        with mock.patch.object(collect_lane, "asset_code_version", lambda *a, **k: "newer-code"):
            differs, built = run("changed", {"base_code_version": "built-under", "diff": {"added": 1, "changed": 0, "removed": 0}})
            self.assertEqual(built, [sido])
            again, built = run("unchanged")
            self.assertEqual(built, [sido], "the others wait for the owner's approved run; the one built goes on")
            self.assertEqual(settled(), {**dict.fromkeys(codes, rest.run_id), sido: again.run_id})
        self.assertNotEqual(differs.run_id, again.run_id)

if __name__ == "__main__":
    unittest.main()
