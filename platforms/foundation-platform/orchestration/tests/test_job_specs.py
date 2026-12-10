"""The job list builds the DAGs the scheduler runs (root ADR-0122); these pin what it may say."""

import copy
import dataclasses
import datetime
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time
import unittest

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ORCHESTRATION / "dags"))

import job_specs  # noqa: E402
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import moved_off  # noqa: E402


def setUpModule():
    # The host's rules about the jobs the AWS move switched off stand until the host-removal PR (moved_off).
    moved_off.read_as_before_the_move()


def bake(jobs):
    return next(job for job in jobs["jobs"] if job["id"] == "by_pnu_serving_bake")


def enabled(jobs):
    """The first switched-on job of a group not yet switched (root ADR-0583): a stage past `airflow` is only
    a switched-on job's, and a switched group's jobs all stay at `dagster`."""
    return next(job for job in jobs["jobs"] if job["enabled"] and job["dagster_group"] not in switched_groups(jobs))


def switched_groups(jobs):
    """The groups whose switched-on jobs Dagster decides (root ADR-0583 §2: all of them or none)."""
    return {job["dagster_group"] for job in jobs["jobs"] if job["enabled"] and job.get("dagster_stage") == "dagster"}


def before_any_switch(jobs):
    """The job list as it was before a group switched: every job Dagster decides back at `shadow`, so a test
    can move one job alone (root ADR-0583 §1)."""
    for job in jobs["jobs"]:
        if job.get("dagster_stage") == "dagster":
            job["dagster_stage"] = "shadow"
    return jobs


def entry_script(spec):
    """The release path of the program a job's service runs: its ExecStart, through FLOOR's launcher."""
    unit = job_specs.service_unit_text(spec.systemd_service)
    exec_start = re.search(r"^ExecStart=(.+)$", unit, flags=re.MULTILINE).group(1)
    if "RuntimeDirectory=foundation-building-register-floor" in unit:
        # The runtime snapshot binds run AND cleanup to the physical release.
        launcher = re.search(r'exec "\$\$\{release\}/([^"]+)"', exec_start)
        assert launcher, "FLOOR's ExecStart names no release launcher"
        return job_specs.RELEASE_PREFIX + launcher.group(1)
    return exec_start.split()[0]


def reports_outcome(text):
    """Whether a program prints the run's `foundation-job-outcome` line: on a line that is not a comment, or as the
    publisher command it ends in (execs_a_reporting_command)."""
    return (any("foundation-job-outcome" in line and not line.lstrip().startswith("#") for line in text.splitlines())
            or execs_a_reporting_command(text))


# The publisher commands that print the line themselves, through foundation_publisher_core::pipes::outcome (the same
# report an AWS lane makes through Dagster Pipes, root ADR-0616 §2-1), and their modules (W101d: silver-refresh.sh
# execs run-silver-refresh, which prints it; the script printing it again would end the run with two; W123f:
# publish-outbox.sh execs publish-outbox-once the same way).
PUBLISHER_REPORTS = {
    "run-silver-refresh": "crates/publisher/foundation-publisher-silver/src/remote_lakehouse_job/silver_refresh.rs",
    "publish-outbox-once": "services/foundation-outbox-publisher/src/publisher_runtime.rs",
}


def execs_a_reporting_command(text):
    """Whether a program ends by exec'ing a publisher command whose module reports through pipes::outcome."""
    for command, module in PUBLISHER_REPORTS.items():
        if re.search(rf'^\s*exec "\$\{{PUBLISHER_BIN\}}" {re.escape(command)}\s*$', text, flags=re.MULTILINE):
            return "pipes::outcome(" in (job_specs.PLATFORM_ROOT / module).read_text(encoding="utf-8")
    return False


def changed_without_unchanged(text):
    """Whether a program can print `foundation-job-outcome changed` but has no `unchanged` to print."""
    code = [line for line in text.splitlines() if not line.lstrip().startswith("#")]
    return (any("foundation-job-outcome changed" in line for line in code)
            and not any("foundation-job-outcome unchanged" in line for line in code))


def own_lane_bakes():
    """The jobs that bake a by-PNU lane of their own (not the serving bake's `all`), read from the lane
    index the definitions generate (root ADR-0418 §8c): a new lane joins every count below by itself."""
    index = json.loads((job_specs.PLATFORM_ROOT / "config/by-pnu-lane-index.v1.json").read_text(encoding="utf-8"))
    return sorted({job["id"] for lane in index["lanes"] for job in lane["bake_jobs"]} - {"by_pnu_serving_bake"})


def publisher_gold_builds(jobs):
    """The Gold builds the publisher runs in the spark pool (root ADR-0564 §3), read from the job list by their
    unit: a new lane's build joins every count below by itself; one on a memory_claim holds no spark slot."""
    return sorted(job["id"] for job in jobs["jobs"] if job["pool"] == "spark"
                  and (job.get("systemd_service") or "").startswith("foundation-gold-versions@"))


def real_inputs():
    return (
        json.loads(job_specs.JOBS.read_text(encoding="utf-8")),
        json.loads(job_specs.GRAPH.read_text(encoding="utf-8")),
    )


class TheRenderedDependencies(unittest.TestCase):
    """Root ADR-0188: foundation-api serves the job dependencies job_specs derives, rendered, not re-derived."""

    def test_the_checked_in_file_is_what_job_specs_renders_from_the_real_files(self):
        self.assertEqual(
            job_specs.DEPENDENCIES.read_bytes().decode("utf-8"),
            job_specs.rendered_dependencies(),
            "stale: run python orchestration/dags/job_specs.py --write-dependencies",
        )

    def test_each_job_names_the_producers_and_datasets_the_dags_use(self):
        jobs, graph = real_inputs()
        document = job_specs.dependency_document(jobs, graph)
        specs = {spec.job_id: spec for spec in job_specs.load_specs(jobs, graph)}
        self.assertEqual([entry["id"] for entry in document["jobs"]], [job["id"] for job in jobs["jobs"]])
        for entry in document["jobs"]:
            spec = specs[entry["id"]]
            self.assertEqual(tuple(entry["producers"]), spec.producers, entry["id"])
            self.assertEqual(
                sorted({item["dataset"] for item in entry["reads"]}),
                sorted(job_specs.asset_uri(dataset) for dataset in spec.inputs),
                entry["id"],
            )
            self.assertEqual(
                sorted({item["dataset"] for item in entry["writes"]}),
                sorted(job_specs.asset_uri(dataset) for dataset in spec.outputs),
                entry["id"],
            )

    def test_a_changed_edge_makes_the_checked_in_file_stale(self):
        jobs, graph = real_inputs()
        changed = copy.deepcopy(jobs)
        bake(changed)["pipeline_graph_edges"] = bake(changed)["pipeline_graph_edges"][:1]
        floor = next(job for job in changed["jobs"] if job["id"] == "building_register_floor")
        floor["pipeline_graph_edges"] = list(bake(jobs)["pipeline_graph_edges"][:1])
        self.assertNotEqual(job_specs.rendered_dependencies(changed, graph), job_specs.rendered_dependencies(jobs, graph))


class TheUnpauseOrder(unittest.TestCase):
    """Root ADR-0179: a deploy unpauses every reader before the job whose outputs start it."""

    def test_the_real_list_unpauses_each_reader_before_its_producers(self):
        jobs = json.loads(job_specs.JOBS.read_text(encoding="utf-8"))
        graph = json.loads(job_specs.GRAPH.read_text(encoding="utf-8"))
        # The order is the job graph's whatever the host runs (root ADR-0625): read with every job in scope.
        jobs = dict(jobs, host_scope="all")
        order = job_specs.unpause_order(jobs, graph)
        feeds = job_specs.producers(jobs, graph)
        enabled = {job["id"]: job for job in jobs["jobs"] if job["enabled"]}
        self.assertEqual(sorted(order), sorted(enabled))
        for reader, job in enabled.items():
            if job_specs.started_by(job) != "inputs":
                continue
            for producer in feeds[reader]:
                if producer in enabled:
                    with self.subTest(reader=reader, producer=producer):
                        self.assertLess(order.index(reader), order.index(producer))
        # The pair that dropped the event on 2026-10-10.
        self.assertLess(order.index("by_pnu_serving_bake"), order.index("gold_panel_rebuild"))

    def test_a_deploy_unpauses_only_the_jobs_the_host_runs(self):
        # Root ADR-0625: a job the host_scope leaves out stays paused, whoever deploys.
        jobs = json.loads(job_specs.JOBS.read_text(encoding="utf-8"))
        graph = json.loads(job_specs.GRAPH.read_text(encoding="utf-8"))
        self.assertEqual(sorted(job_specs.unpause_order(jobs, graph)), sorted(job_specs.runs_on_host(jobs, graph)))


class TheHostScope(unittest.TestCase):
    """Root ADR-0625, 2026-11-27: ai-server runs only collection and what it needs. The class of a job is
    computed from the job list and the pipeline graph, so the one switch (host_scope) decides it all."""

    @classmethod
    def setUpClass(cls):
        cls.jobs, cls.graph = real_inputs()
        cls.classes = job_specs.host_classes(cls.jobs, cls.graph)

    def test_every_collector_is_collection_and_what_collection_needs_is_kept(self):
        for job in self.jobs["jobs"]:
            if job["dagster_group"] == job_specs.COLLECTION_GROUP:
                self.assertEqual(self.classes[job["id"]], "collection", job["id"])
        kept = {job_id for job_id, kind in self.classes.items() if kind in ("collection_support", "service")}
        # The coordinator's list of 2026-11-27: the Silver the collectors read their owed work from, the
        # reconciler that judges the collectors, the outbox and the audit chain. The services are that list; the
        # Silver part is read from the job list and the graph, so a PR that moves a load or a collector to AWS edits
        # nothing here (W121d: a hand list of it was edited by every switch PR). An AWS-only job (`aws_jobs`, root
        # ADR-0623 note 2026-12-02) is on no host list and has no class here.
        services = {"asset_reconcile", "outbox_publish", "audit_digest", "audit_import"}
        self.assertLessEqual(services, kept)
        carried = job_specs.job_nodes(self.jobs, self.graph)
        collector_reads = {node for job in self.jobs["jobs"] if self.classes[job["id"]] == "collection"
                           for node in carried[job["id"]][0]}
        for job_id in kept - services:
            self.assertTrue(set(carried[job_id][1]) & collector_reads, f"{job_id} writes what a collector reads")
        for job in self.jobs["aws_jobs"]:
            self.assertNotIn(job["id"], self.classes, job["id"])
        self.assertEqual(self.classes["gold_panel_rebuild"], "derived")
        self.assertEqual(self.classes["silver_refresh_land_ownership"], "derived")

    def test_the_bronze_epoch_runs_here(self):
        # Root ADR-0626 §8 N2: the epoch moves Bronze and the host ledger's rows, which only this host reaches.
        # In the operations group it was derived and never started (2026-11-28 02:15Z); it writes Bronze, so collect.
        collection = dict(self.jobs, host_scope="collection")
        self.assertIn("bronze_epoch", job_specs.runs_on_host(collection, self.graph))

    def test_the_scope_decides_which_enabled_jobs_run_here(self):
        enabled = {job["id"] for job in self.jobs["jobs"] if job["enabled"]}
        everywhere = dict(self.jobs, host_scope="all")
        self.assertEqual(job_specs.runs_on_host(everywhere), enabled)
        collection = dict(self.jobs, host_scope="collection")
        here = job_specs.runs_on_host(collection, self.graph)
        self.assertEqual(here, {job_id for job_id in enabled if self.classes[job_id] != "derived"})
        specs = {spec.job_id: spec for spec in job_specs.load_specs(collection, self.graph)}
        self.assertEqual({job_id for job_id, spec in specs.items() if spec.runs_on_host}, here)

    def test_the_host_view_switches_off_what_the_scope_leaves_out(self):
        collection = dict(self.jobs, host_scope="collection")
        view = {job["id"]: job for job in job_specs.on_host(collection, self.graph)["jobs"]}
        self.assertFalse(view["gold_panel_rebuild"]["enabled"])
        self.assertTrue(view["gold_panel_rebuild"]["host_scope_off"])
        self.assertIn("host_scope collection", view["gold_panel_rebuild"]["disabled_reason"])
        self.assertNotIn("enabled_since", view["gold_panel_rebuild"])
        self.assertTrue(view["bronze_ledger_export"]["enabled"])
        self.assertNotIn("host_scope_off", view["bronze_ledger_export"])
        # The reconciler stays, its list as written, and the copy is still a valid job list: the
        # reconciler reads its job nodes from it (2026-11-27 06:30Z: an emptied list failed every tick).
        self.assertEqual(view["asset_reconcile"]["reconciles"],
                         next(job for job in self.jobs["jobs"] if job["id"] == "asset_reconcile")["reconciles"])
        job_specs.job_nodes(job_specs.on_host(collection, self.graph), self.graph)
        # A job that is off and derived is still out: an operator's run-now of it is refused.
        self.assertTrue(view["parcel_tile_bake"]["host_scope_off"])
        self.assertEqual(job_specs.on_host(dict(self.jobs, host_scope="all"))["jobs"],
                         dict(self.jobs, host_scope="all")["jobs"])

    def test_an_unknown_scope_is_refused(self):
        with self.assertRaises(job_specs.JobListError):
            job_specs.runs_on_host(dict(self.jobs, host_scope="ai"))

    def test_the_rendered_dependencies_say_each_jobs_class_and_whether_it_runs_here(self):
        document = job_specs.dependency_document(self.jobs, self.graph)
        here = job_specs.runs_on_host(self.jobs, self.graph)
        for entry in document["jobs"]:
            self.assertEqual(entry["host_class"], self.classes[entry["id"]])
            self.assertEqual(entry["runs_on_host"], entry["id"] in here)


class AnEventAPausedReaderMissedIsOwed(unittest.TestCase):
    """Root ADR-0337, 2026-10-28: a deploy held by_pnu_public_auction_bake paused 21:19-21:40 while
    gold_public_auction_rebuild ran; Airflow queued nothing for its 21:38 event (asset event 3912), and
    the bake waited 13 hours for its 10:45 fallback. The deploy asks owed_by_inputs once every DAG is
    unpaused; this pins that it answers for every reader the job list starts by its inputs. A reader
    Dagster decides has no DAG to miss the event (its sensor keeps it, decide.py), so the replay reads the
    job list as Airflow decided it: every job before its group's switch (root ADR-0583 §2)."""

    LAST_RUN = job_specs._instant("2026-10-28T21:04:08Z")
    EVENT = job_specs._instant("2026-10-28T21:38:23Z")

    @classmethod
    def setUpClass(cls):
        cls.specs = [dataclasses.replace(spec, dagster_stage="shadow") if spec.dagster_stage == "dagster" else spec
                     for spec in job_specs.load_specs()]
        # The incident's bake runs on AWS since B5 of the Basin move (W136, 2026-12-10), as every bake of a versions
        # table does (W129): it is replayed in the list as it was, switched on 2026-10-28.
        cls.specs = [dataclasses.replace(spec, enabled=True, enabled_since="2026-10-28T00:00:00Z")
                     if spec.job_id == "by_pnu_public_auction_bake" else spec for spec in cls.specs]
        cls.by_id = {spec.job_id: spec for spec in cls.specs}
        # An event after every job was switched on: a job switched on later (enabled_since, the time
        # its pull request merged) is owed nothing for an earlier change, which a later test pins.
        switched_on = max(job_specs._instant(spec.enabled_since) for spec in cls.specs if spec.enabled)
        cls.CHANGE = max(cls.EVENT, switched_on + datetime.timedelta(minutes=1))

    def test_the_incident_replayed(self):
        bake = self.by_id["by_pnu_public_auction_bake"]
        events = {"iceberg://gold.parcel_public_auction": self.EVENT}
        self.assertEqual(job_specs.owed_by_inputs(self.specs, events, {bake.dag_id: self.LAST_RUN}, set()),
                         ["by_pnu_public_auction_bake"])
        # Started after the change (its fallback, an operator, the event itself), or queued: nothing owed.
        later = job_specs._instant("2026-10-29T10:45:00Z")
        self.assertEqual(job_specs.owed_by_inputs(self.specs, events, {bake.dag_id: later}, set()), [])
        self.assertEqual(job_specs.owed_by_inputs(self.specs, events, {bake.dag_id: self.LAST_RUN}, {bake.dag_id}), [])

    def test_every_reader_is_owed_for_every_input_another_job_changes(self):
        # Derived from jobs.v1.json and the pipeline graph: each enabled `inputs` job, and each of its
        # starting inputs another job writes. No list of pairs is kept here.
        pairs = 0
        for reader in self.specs:
            if not reader.enabled or reader.started_by != "inputs":
                continue
            for producer in reader.producers:
                for dataset in set(self.by_id[producer].outputs) & set(reader.starting_inputs):
                    pairs += 1
                    with self.subTest(reader=reader.job_id, producer=producer, dataset=dataset):
                        events = {job_specs.asset_uri(dataset): self.CHANGE}
                        owed = job_specs.owed_by_inputs(self.specs, events, {reader.dag_id: self.LAST_RUN}, set())
                        self.assertIn(reader.job_id, owed)
        self.assertGreater(pairs, 0)

    def test_a_reader_never_run_is_owed_only_for_a_change_after_it_was_switched_on(self):
        bake = self.by_id["by_pnu_public_auction_bake"]
        events = {"iceberg://gold.parcel_public_auction": job_specs._instant(bake.enabled_since)}
        self.assertEqual(job_specs.owed_by_inputs(self.specs, events, {}, set()), [], "not after enabled_since")
        events = {"iceberg://gold.parcel_public_auction": self.EVENT}
        self.assertEqual(job_specs.owed_by_inputs(self.specs, events, {}, set()), ["by_pnu_public_auction_bake"])

    def test_its_own_output_a_scheduled_job_or_a_switched_off_one_is_owed_nothing(self):
        everything = {job_specs.asset_uri(dataset): self.CHANGE for spec in self.specs for dataset in spec.inputs}
        runs = {spec.dag_id: self.LAST_RUN for spec in self.specs}
        owed = set(job_specs.owed_by_inputs(self.specs, everything, runs, set()))
        self.assertEqual(owed, {spec.job_id for spec in self.specs if spec.enabled and spec.started_by == "inputs"})
        # A job that writes an input it reads (root ADR-0182) is owed nothing by its own event alone, and is owed
        # a run by any other input. The ones in the list are switched off, so one is switched on here.
        writer = dataclasses.replace(self.by_id["admin_boundary_release"], enabled=True, enabled_since=None)
        own = set(writer.inputs) & set(writer.outputs)
        self.assertTrue(own)
        events = {job_specs.asset_uri(dataset): self.CHANGE for dataset in own}
        self.assertEqual(job_specs.owed_by_inputs([writer], events, runs, set()), [])
        other = next(dataset for dataset in writer.inputs if dataset not in own)
        events[job_specs.asset_uri(other)] = self.CHANGE
        self.assertEqual(job_specs.owed_by_inputs([writer], events, runs, set()), ["admin_boundary_release"])

    def test_a_reader_dagster_decides_is_owed_nothing_by_the_deploy(self):
        everything = {job_specs.asset_uri(dataset): self.CHANGE for spec in self.specs for dataset in spec.inputs}
        runs = {spec.dag_id: self.LAST_RUN for spec in self.specs}
        decided = [dataclasses.replace(spec, dagster_stage="dagster") for spec in self.specs]
        self.assertEqual(job_specs.owed_by_inputs(decided, everything, runs, set()), [])


def whole_pool_job(jobs):
    """Plants the job FLOOR was in the spark pool until root ADR-0599 (3 slots, tier 100, 240 + 10)."""
    heavy = {**copy.deepcopy(job(jobs, "building_register_floor")), "id": "a_whole_pool_job", "pool": "spark",
             "pool_slots": 3, "priority_weight": 100, "time_limit_minutes": 240, "retries": 1}
    heavy.pop("memory_claim", None)
    jobs["jobs"].append(heavy)
    return heavy


class TheRealJobList(unittest.TestCase):
    def setUp(self):
        self.specs = job_specs.load_specs()

    def test_the_job_list_loads_well_inside_the_dag_import_timeout(self):
        # Airflow parses foundation_jobs.py, and so load_specs, under dagbag_import_timeout (30 s by
        # default, not overridden). #749 alone took over 20 minutes and every DAG failed to import.
        started = time.perf_counter()
        job_specs.load_specs()
        self.assertLess(time.perf_counter() - started, 5, "loading the job list nears Airflow's DAG import timeout")

    def test_every_job_builds_a_dag_with_lineage(self):
        self.assertTrue(self.specs, "the job list builds no DAG")
        for spec in self.specs:
            with self.subTest(spec.dag_id):
                # A job listed off with no edge is one whose producer was taken over, kept for the one
                # release that retires it (job_specs.job_nodes): it reads nothing.
                self.assertTrue(spec.inputs or not (spec.enabled or spec.outputs), "a job must report what it reads")

    def test_every_job_declares_whether_a_deploy_may_interrupt_it(self):
        # Root ADR-0301: a deploy stops interruptible jobs at step 0 instead of waiting hours for
        # them, so a long non-critical job never holds the deploy and pauses collection (2026-10-26:
        # the by-PNU bake held #867 for 1.5 h and collection sat paused 2 h). Every job must say so,
        # and a job that commits only at the end must not be interruptible — stopping it loses the
        # whole run (the 2026-10-26 onbid timeout). Which jobs commit at the end is each job's own
        # declared `commits`, not a list kept here (ADR-0308 review): a new collector must say.
        jobs = real_inputs()[0]["jobs"]
        for job in jobs:
            with self.subTest(job["id"]):
                self.assertIn("interruptible", job, "a job must declare interruptible (ADR-0301)")
                self.assertIsInstance(job["interruptible"], bool, "interruptible must be a boolean")
                self.assertIn(job.get("commits"), ("at_end", "as_it_goes"),
                              "a job must declare when it commits: at_end or as_it_goes (jobs.v1.json commits_means)")
                if job["commits"] == "at_end":
                    self.assertFalse(job["interruptible"], "a job that commits at the end must not be interruptible")
        self.assertTrue([job for job in jobs if job["commits"] == "at_end"], "the collectors that commit at the end say so")

    def test_floor_cycle_owns_one_complete_job_and_only_its_real_edge(self):
        jobs, _ = real_inputs()
        floor = next(job for job in jobs["jobs"] if job["id"] == "building_register_floor")
        # The load is the AWS lane of the same id since the Basin move (root ADR-0635 addendum, W121g); the
        # host's unit stays switched off until its removal (the cleanup ledger).
        self.assertFalse(floor["enabled"])
        self.assertIn("AWS", floor["disabled_reason"])
        # Root ADR-0599, ADR-0605: no Spark; a run of the duckdb pool, admitted by its unit's memory.
        self.assertEqual(floor["pool"], "duckdb")
        self.assertNotIn("pool_slots", floor)
        self.assertEqual(floor["memory_claim"], {"units": [floor["systemd_service"]]})
        self.assertEqual(floor["pipeline_graph_edges"], [
            "source-building-hub-bulk-to-silver-building-register-floors"
        ])
        release = (job_specs.PLATFORM_ROOT / "scripts/deploy/foundation-release.sh").read_text()
        self.assertIn('"${release_root}"/current/infra/systemd/*.service', release)
        self.assertTrue(job_specs.service_unit_file(floor["systemd_service"]).is_file())
        unit = job_specs.service_unit_file(floor["systemd_service"]).read_text()
        self.assertIn("User=foundation-platform\n", unit)
        for environment_file in [
            "/etc/foundation-platform/recovery.env",
            "/etc/foundation-platform/source-sweep.env",
            "/etc/foundation-platform/map-edit-fold.env",
            "/etc/foundation-platform/lakehouse-reader.env",
        ]:
            self.assertIn(f"EnvironmentFile={environment_file}\n", unit)
        self.assertIn("ProtectSystem=strict\n", unit)
        self.assertNotRegex(unit, r"(?m)^ReadWritePaths=", "the installer owns the dedicated namespace policy")
        self.assertIn("UMask=0007\n", unit)
        self.assertIn("RuntimeDirectory=foundation-building-register-floor\n", unit)
        self.assertIn("RuntimeDirectoryMode=0700\n", unit)
        self.assertNotIn("LoadCredential=", unit)
        self.assertNotIn("EnvironmentFile=/opt/foundation-platform/current/", unit)
        self.assertIn('building-register-floor-cycle.sh" cleanup\'', unit)
        self.assertIn("TimeoutStopSec=120\n", unit)

    def test_a_job_runs_in_exactly_one_place(self):
        # ADR-0122 §4: an enabled job's systemd timer no longer ships; a job still on systemd keeps
        # its timer. Otherwise it would run twice, or nowhere.
        timers = {path.name for path in job_specs.SYSTEMD.glob("*.timer")}
        for spec in self.specs:
            if spec.systemd_timer is None:
                # No timer: Airflow runs it, or (disabled_reason) nothing does until a deploy turns it on.
                if not spec.enabled:
                    job = next(job for job in real_inputs()[0]["jobs"] if job["id"] == spec.job_id)
                    self.assertTrue(job.get("disabled_reason"), f"{spec.dag_id} runs nowhere and says nothing")
                continue
            with self.subTest(spec.dag_id):
                self.assertEqual(
                    spec.systemd_timer in timers,
                    not spec.enabled,
                    "enabled in Airflow and still a systemd timer, or neither",
                )

    def test_a_shipped_timer_starts_the_service_its_job_names(self):
        for spec in self.specs:
            if spec.systemd_timer is None:
                continue
            timer = job_specs.SYSTEMD / spec.systemd_timer
            if not timer.is_file():
                continue
            with self.subTest(spec.dag_id):
                units = re.findall(r"^Unit=(\S+)$", timer.read_text(encoding="utf-8"), flags=re.MULTILINE)
                self.assertEqual(units, [spec.systemd_service])

    def test_a_scheduled_start_may_wait_and_a_run_does_not(self):
        # Root ADR-0270 §2b: the scheduler gives a start its wait, its run and its grace; the deploy's
        # own start of a unit never waits, so it takes the run's limit alone.
        job = {"id": "j", "time_limit_minutes": 60, "stop_grace_minutes": 5, "wait_limit_minutes": 45}
        self.assertEqual(job_specs.scheduler_timeout_minutes(job), 110)
        self.assertEqual(job_specs.run_limit_minutes(job), 65)
        self.assertEqual(job_specs.scheduler_timeout_minutes({**job, "wait_limit_minutes": 0}), 65)
        for bad in ({k: v for k, v in job.items() if k != "wait_limit_minutes"}, {**job, "wait_limit_minutes": -1},
                    {**job, "wait_limit_minutes": "45"}, {**job, "wait_limit_minutes": True}):
            with self.subTest(bad=bad), self.assertRaises(job_specs.JobListError):
                job_specs.scheduler_timeout_minutes(bad)

    def test_the_timeout_outlasts_the_service_own_limit(self):
        # Airflow stopping a job systemd would still let finish turns a slow success into a failure.
        for spec in self.specs:
            unit = job_specs.service_unit_text(spec.systemd_service)
            limit = re.search(r"^TimeoutStartSec=(\d+)(m|h)$", unit, flags=re.MULTILINE)
            with self.subTest(spec.dag_id):
                self.assertIsNotNone(limit, "the service states its own time limit")
                minutes = int(limit.group(1)) * (60 if limit.group(2) == "h" else 1)
                self.assertGreater(spec.timeout_minutes, minutes)

    def test_what_each_service_runs_is_executable_in_the_repository(self):
        # systemd answers 203/EXEC when ExecStart is not executable. The stewardship cycle shipped
        # without its executable bit on 2026-09-30 and never ran once; the timer hid it until
        # Airflow showed the failure (2026-10-01). Read from git, so a Windows checkout cannot pass
        # a file that a Linux host would refuse to execute.
        release = job_specs.RELEASE_PREFIX
        for spec in self.specs:
            exec_start = entry_script(spec)
            with self.subTest(spec.dag_id):
                self.assertTrue(exec_start.startswith(release), f"{exec_start} is not in the release")
                relative = exec_start[len(release):]
                listed = subprocess.run(
                    ["git", "ls-files", "-s", "--", relative],
                    cwd=job_specs.PLATFORM_ROOT, capture_output=True, text=True, check=True,
                ).stdout.split()
                self.assertTrue(listed, f"{relative} is not tracked")
                self.assertEqual(listed[0], "100755", f"{relative} is not executable in git")

    def test_dag_ids_are_unique(self):
        ids = [spec.dag_id for spec in self.specs]
        self.assertEqual(len(ids), len(set(ids)))


class WhatTheJobListMayNotSay(unittest.TestCase):
    def refused(self, mutate):
        jobs, graph = real_inputs()
        jobs = copy.deepcopy(jobs)
        mutate(jobs)
        with self.assertRaises(job_specs.JobListError):
            job_specs.load_specs(jobs, graph)

    def test_an_edge_the_pipeline_graph_does_not_have(self):
        self.refused(lambda jobs: jobs["jobs"][0]["pipeline_graph_edges"].append("no-such-edge"))

    def test_a_job_that_names_no_edge(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(pipeline_graph_edges=[]))

    def test_a_dag_id_prefix_that_is_missing_or_not_a_name(self):
        self.refused(lambda jobs: jobs.pop("dag_id_prefix"))
        self.refused(lambda jobs: jobs.update(dag_id_prefix="Foundation-"))

    def test_a_pool_the_scheduler_does_not_have(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(pool="big"))

    def test_a_pool_without_slots_or_a_reason(self):
        self.refused(lambda jobs: jobs["pools"]["spark"].update(slots=0))
        self.refused(lambda jobs: jobs["pools"]["spark"].update(description=" "))
        self.refused(lambda jobs: jobs["pools"].update(default_pool={"slots": 1, "description": "x"}))

    def test_the_bake_is_not_retried_and_takes_no_turns(self):
        # A retried bake would hold its slot for another 21 hours; a turn-taking one defers to the
        # heavier Silver loads and lineage between runs (start-scheduled-job.sh).
        spec = next(spec for spec in job_specs.load_specs() if spec.job_id == "by_pnu_serving_bake")
        self.assertEqual(spec.retries, 0)
        # Root ADR-0605: the bake runs in the two-slot duckdb pool, so FLOOR and lineage no longer wait behind
        # it and it takes no turns (the mechanism goes with the host path, root ADR-0583's last PR).
        self.assertNotIn("takes_turns", bake(real_inputs()[0]))
        weights = {spec.job_id: spec.priority_weight for spec in job_specs.load_specs() if spec.pool == "spark"}
        self.assertGreater(weights["rt_molit_real_transaction_silver"],
                           max(weights["map_edit_fold_admin"], weights["map_edit_fold_complex"]))
        # Lineage names no tier: its place is just above the Gold rebuilds that read what it writes
        # (root ADR-0558). It writes the code change table the placing Silvers read and reads those Silvers
        # (their edges since W109g, root ADR-0624 A1). Since the root switch it is the pairing alone (the derive and
        # the queue are lineage_derive's, root ADR-0635), upstream of rt_molit's placing: one above it.
        self.assertGreater(weights["lineage_stewardship"], weights["rt_molit_real_transaction_silver"])
        self.assertGreater(weights["lineage_stewardship"], weights["gold_panel_rebuild"])

    def test_invalid_retries_weight_or_turn_taking(self):
        self.refused(lambda jobs: bake(jobs).update(retries=4))
        self.refused(lambda jobs: bake(jobs).update(priority_weight=0))
        self.refused(lambda jobs: bake(jobs).update(takes_turns="yes"))
        self.refused(lambda jobs: bake(jobs).update(takes_turns=True))

    def test_a_job_or_a_claimant_that_states_a_slot_count(self):
        # A run takes one slot, as Dagster's pools count it (root ADR-0605): a count no reader reads is refused.
        self.refused(lambda jobs: bake(jobs).update(pool_slots=1))
        self.refused(lambda jobs: jobs["capacity_claimants"]["by_pnu_lane_cutover"].update(pool_slots=1))

    def test_a_schedule_the_starvation_check_cannot_read(self):
        with self.assertRaises(job_specs.JobListError):
            job_specs.shortest_interval_minutes("*/5 * * * *")
        self.assertEqual(job_specs.shortest_interval_minutes("0,30 * * * *"), 30)
        self.assertEqual(job_specs.shortest_interval_minutes("15 10 * * *"), 1440)
        self.assertEqual(job_specs.shortest_interval_minutes("0 1,23 * * *"), 120)


    def test_a_service_the_release_does_not_ship(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(systemd_service="foundation-no-such-job.service"))

    def test_a_service_name_outside_the_platform(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(systemd_service="ssh.service"))

    def test_two_jobs_on_one_service(self):
        self.refused(lambda jobs: jobs["jobs"][1].update(systemd_service=jobs["jobs"][0]["systemd_service"]))

    def test_a_check_service_the_release_does_not_ship_or_another_job_owns(self):
        # Root ADR-0277: the scheduler is granted exactly the services the list names.
        self.refused(lambda jobs: jobs["jobs"][0].update(check_service="foundation-no-such-check.service"))
        self.refused(lambda jobs: jobs["jobs"][0].update(check_service="ssh.service"))
        self.refused(lambda jobs: jobs["jobs"][0].update(check_service=jobs["jobs"][1]["systemd_service"]))

    def test_an_enabled_flag_that_is_not_a_boolean(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(enabled="yes"))

    def test_a_job_that_both_moves_data_and_reads_the_contracts(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(reads_data_contracts=True))

    def test_a_duplicate_job_id(self):
        self.refused(lambda jobs: jobs["jobs"].append(copy.deepcopy(jobs["jobs"][0])))

    def test_a_disabled_job_without_a_timer_that_does_not_say_why(self):
        self.refused(lambda jobs: switch_off(bake(jobs), disabled_reason="  "))
        self.refused(lambda jobs: switch_off(bake(jobs)))

    def test_an_enabled_job_that_still_carries_a_disabled_reason(self):
        self.refused(lambda jobs: next(entry for entry in jobs["jobs"] if entry["enabled"])
                     .update(disabled_reason="stale"))


def switch_off(entry, **fields):
    """A planted switch-off: off, and so without the time it was switched on (root ADR-0239) and back
    with Airflow (a switched-off job runs nowhere, root ADR-0431)."""
    entry.pop("enabled_since", None)
    entry.pop("dagster_stage", None)
    entry.update(enabled=False, **fields)


def job(jobs, job_id):
    return next(entry for entry in jobs["jobs"] if entry["id"] == job_id)


def silver_refresh_lanes(*instances):
    """The Silver refresh lanes of the job list, read from their host unit (foundation-silver-refresh@<lane>), those
    whose lane starts with one of `instances` when given. Read, not listed: a list of them was edited by every PR that
    moved one (W121d, the class of test_jobs_moved_to_aws.py's lists)."""
    found = []
    for entry in real_inputs()[0]["jobs"]:
        lane = re.fullmatch(r"foundation-silver-refresh@(.+)\.service", entry.get("systemd_service") or "")
        if lane and (not instances or lane.group(1).startswith(instances)):
            found.append(entry["id"])
    return found


# Every Silver refresh lane (root ADR-0169, ADR-0355, ADR-0551), and the VWorld land lanes of root ADR-0169 step 3.
ALL_LANES = silver_refresh_lanes()
LAND_LANES = silver_refresh_lanes("land-", "real-estate-broker-")


class JobsStartedByTheirInputs(unittest.TestCase):
    """Jobs chained by what their runs changed, read from the edges they carry out (root ADR-0171)."""

    def refused(self, mutate, expected):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        mutate(jobs)
        with self.assertRaises(job_specs.JobListError) as raised:
            job_specs.load_specs(jobs, graph)
        self.assertIn(expected, str(raised.exception))

    def test_the_chain_from_source_to_serving(self):
        specs = {spec.job_id: spec for spec in job_specs.load_specs()}
        jobs, graph = real_inputs()
        written_on_aws = job_specs.written_on_aws(jobs, graph)
        for lane in ALL_LANES:
            self.assertEqual(specs[lane].started_by, "inputs")
            # The AWS sweep lanes land their Bronze (W123k: the host sweep is gone); the code tables' writers
            # place their PNUs (W109g edges: the 시군구 crosswalk and the 시도 list, root ADR-0624 A1), on AWS
            # too. The one host producer left is the stewardship cycle; a lane with no new input of its own skips.
            self.assertEqual(specs[lane].producers, ("lineage_stewardship",), lane)
            self.assertTrue(written_on_aws & set(job_specs.datasets(jobs, graph)[lane][0]), lane)
        self.assertIn("building_register_floor", specs["gold_panel_rebuild"].producers)
        self.assertLessEqual({"silver_refresh_building_register_titles", "silver_refresh_building_register_units",
                              "silver_refresh_building_register_unit_areas"},
                             set(specs["gold_panel_rebuild"].producers))
        # The bake serves the panels and the panel-section kinds; the kinds follow the panels (root
        # ADR-0193 §9). The own-producer public-auction kind bakes in its own job (root ADR-0303),
        # so gold_public_auction_rebuild feeds that job, not this one; so do the ownership kind's
        # (root ADR-0361) and the court auction kind's (root ADR-0353).
        self.assertEqual(specs["by_pnu_serving_bake"].producers,
                         ("gold_panel_rebuild", "gold_kind_rebuild"))
        self.assertEqual(specs["by_pnu_parcel_ownership_bake"].producers, ("gold_parcel_ownership_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_regulation_zones_bake"].producers,
                         ("gold_parcel_regulation_zones_rebuild",))
        self.assertEqual(specs["by_pnu_parcel_sub_parcels_bake"].producers,
                         ("gold_parcel_sub_parcels_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_energy_bake"].producers, ("gold_parcel_energy_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_factories_bake"].producers, ("gold_parcel_factories_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_register_masters_bake"].producers,
                         ("gold_parcel_register_masters_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_building_permits_bake"].producers,
                         ("gold_parcel_building_permits_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_nearby_bake"].producers, ("gold_parcel_nearby_rebuild",))
        self.assertEqual(specs["by_pnu_parcel_demolitions_bake"].producers, ("gold_parcel_demolitions_versions_build",))
        self.assertEqual(specs["by_pnu_parcel_real_transaction_bake"].producers,
                         ("gold_parcel_real_transaction_versions_build",))
        self.assertEqual(specs["by_pnu_public_auction_bake"].producers, ("gold_public_auction_versions_build",))
        self.assertEqual(specs["by_pnu_court_auction_bake"].producers, ("gold_court_auction_versions_build",))
        self.assertEqual(specs["gold_kind_rebuild"].producers, ("gold_panel_rebuild",))
        # The unit prices are their own lane's (root ADR-0317 2026-12-10 addendum): the Gold rebuild
        # only reads them, and a new vintage starts it.
        gold = specs["gold_panel_rebuild"]
        unit_price = ("iceberg", "silver.unit_official_price")
        self.assertIn(unit_price, gold.starting_inputs)
        self.assertNotIn(unit_price, gold.outputs)
        self.assertIn("silver_unit_official_price_versions_build", gold.producers)
        self.assertNotIn("gold_panel_rebuild", gold.producers)
        # What the outside world or staff drive stays on the clock.
        for root in ["outbox_publish", "map_edit_fold_admin", "map_edit_fold_complex",
                     "lineage_stewardship", "data_quality"]:
            self.assertEqual(specs[root].started_by, "schedule", root)

    def test_a_lane_is_off_only_until_its_supervised_first_run(self):
        # A lane is switched on once its first supervised run on the data host has loaded or
        # confirmed the newest release (runbook silver-refresh.md); until then it says so.
        jobs, _ = real_inputs()
        for lane in ALL_LANES:
            entry = job(jobs, lane)
            instance = lane.removeprefix("silver_refresh_").replace("_", "-")
            self.assertEqual(entry["systemd_service"], f"foundation-silver-refresh@{instance}.service")
            if entry["enabled"]:
                continue
            aws_lanes = json.loads((ORCHESTRATION.parent / "config" / "aws-platform.contract.json").read_text(
                encoding="utf-8"))["collect"]["lanes"]
            if lane in aws_lanes:
                # Off on the host because its AWS lane runs it (root ADR-0635 §2: the HUB titles load).
                self.assertIn("AWS lane", entry["disabled_reason"], lane)
                continue
            self.assertIn("supervised", entry["disabled_reason"], lane)
            if lane in LAND_LANES:
                # A land lane refuses a run while an object it could load is unmeasured (ADR-0169 §1).
                self.assertIn("bronze-object-members.sh", entry["disabled_reason"], lane)

    def test_an_enabled_job_says_since_when_and_a_disabled_one_does_not(self):
        # Root ADR-0239: a job switched on today was called late for yesterday's slot (2026-10-14).
        on = lambda jobs: next(j for j in jobs["jobs"] if j["enabled"])
        off = lambda jobs: next(j for j in jobs["jobs"] if not j["enabled"])
        self.refused(lambda jobs: on(jobs).pop("enabled_since"), "states enabled_since")
        self.refused(lambda jobs: on(jobs).update(enabled_since="2026-10-14"), "states enabled_since")
        self.refused(lambda jobs: off(jobs).update(enabled_since="2026-10-14T00:00:00Z"), "a disabled job has no enabled_since")

    def test_started_by_is_stated_and_known(self):
        self.refused(lambda jobs: jobs["jobs"][0].pop("started_by"), "started_by must be one of")
        self.refused(lambda jobs: jobs["jobs"][0].update(started_by="upstream"), "started_by must be one of")

    def test_a_job_no_listed_job_feeds_is_refused(self):
        # Started by its inputs with nothing writing them, only its fallback would ever start it.
        self.refused(lambda jobs: job(jobs, "outbox_publish").update(started_by="inputs"),
                     "outbox_publish: started by its inputs, but no job in the list writes any of them")

    def test_an_enabled_job_whose_feeders_are_all_off_is_refused(self):
        def bake_without_gold(jobs):
            for name in ("gold_panel_rebuild", "gold_kind_rebuild", "gold_public_auction_rebuild"):
                switch_off(job(jobs, name), disabled_reason="planted")
        self.refused(bake_without_gold, "by_pnu_serving_bake: enabled and started by its inputs, but every job "
                                        "that writes them (gold_panel_rebuild, gold_kind_rebuild) is switched off and "
                                        "no AWS-only job writes one")

    def test_an_enabled_job_whose_host_feeders_are_off_is_fed_by_the_aws_only_jobs(self):
        # An enabled job started by its inputs whose host writers are all off and whose inputs nothing on AWS writes
        # would only start on its fallback schedule (W123k). The job is read from the list, as the Basin move keeps
        # changing which jobs the host runs (W121e: the HUB units load this named moved): one whose writers are host
        # jobs and no lane, since a lane's job switched off is a writer on AWS (job_specs.on_aws, W121d).
        jobs, graph = real_inputs()
        lanes = json.loads(job_specs.AWS_CONTRACT.read_text(encoding="utf-8"))["collect"]["lanes"]
        feeders = job_specs.producers(jobs, graph)
        subject = next(job["id"] for job in jobs["jobs"]
                       if job["enabled"] and job_specs.started_by(job) == "inputs" and feeders[job["id"]]
                       and not set(feeders[job["id"]]) & set(lanes))

        def writers_off(jobs):
            for job in jobs["jobs"]:
                if job["id"] in feeders[subject]:
                    job.update(enabled=False, enabled_since=None, disabled_reason="switched off by the test",
                               dagster_stage="airflow", systemd_timer=None)
            inputs = set(job_specs.datasets(jobs, graph)[subject][0])
            jobs["aws_jobs"] = [entry for entry in jobs["aws_jobs"]
                                if not job_specs.written_on_aws({"aws_jobs": [entry]}, graph) & inputs]
        self.refused(writers_off, f"{subject}: enabled and started by its inputs, but every job that writes them")

    def test_a_job_is_never_started_by_what_it_writes(self):
        # The Gold rebuild writes the unit prices it then reads (root ADR-0182); the fold reads the
        # edit ledger it writes. Neither run may start the next one of the same job.
        jobs, graph = real_inputs()
        job(jobs, "map_edit_fold_admin").update(started_by="inputs")
        for spec in job_specs.load_specs(jobs, graph):
            with self.subTest(job=spec.job_id):
                self.assertFalse(set(spec.starting_inputs) & set(spec.outputs))
                self.assertNotIn(spec.job_id, spec.producers)

    def test_jobs_that_start_each_other_in_a_circle_are_refused(self):
        def circle(jobs):
            # FLOOR writes a Gold input; planted, Gold writes FLOOR's hub source. Both started by
            # their inputs, each changed run would start the other, forever.
            job(jobs, "building_register_floor")["started_by"] = "inputs"
            job(jobs, "gold_panel_rebuild")["pipeline_graph_edges"].append(
                "daily-source-sweep-to-source-building-hub-bulk")
            # A job that writes a source is no Gold-only job the reconciler can compare (root ADR-0333 §7, stage 2).
            job(jobs, "asset_reconcile")["reconciles"].remove("gold_panel_rebuild")
        self.refused(circle, "jobs start each other in a circle: building_register_floor -> gold_panel_rebuild "
                             "-> building_register_floor")



class ThePoolsByResource(unittest.TestCase):
    """The pools are cut by what they guard (root ADR-0605): the Spark containers one run at a time, the
    in-process DuckDB work two, the GPU one. A run takes one slot; how long a job waits is measured
    (FoundationJobQueueWaitOverBudget), not computed from the list."""

    def test_the_pools_are_the_resources(self):
        jobs = real_inputs()[0]
        self.assertEqual(job_specs.declared_pools(jobs), {"spark": 1, "duckdb": 2, "gpu": 1})
        pools = {entry["id"]: entry["pool"] for entry in jobs["jobs"]}
        for lane in ALL_LANES:
            self.assertEqual(pools[lane], "duckdb", lane)
        for job_id in ("building_register_floor", "by_pnu_serving_bake", *publisher_gold_builds(jobs), *own_lane_bakes()):
            self.assertEqual(pools[job_id], "duckdb", job_id)
        self.assertEqual({job_id for job_id, pool in pools.items() if pool == "gpu"},
                         {"intelligence_document_text", "intelligence_document_fact"})
        for job_id in ("lineage_stewardship", "gold_panel_rebuild", "map_edit_fold_admin", "map_edit_fold_complex"):
            self.assertEqual(pools[job_id], "spark", job_id)

    def test_every_duckdb_run_is_admitted_by_the_memory_of_its_own_unit(self):
        # The memory guard counts no cap for these (the pool holds two of the largest at 16G each, past the
        # 24.68g the caps leave): the host's available memory admits each, its claim on its own unit.
        jobs = real_inputs()[0]
        for entry in jobs["jobs"]:
            if entry["pool"] == "duckdb":
                self.assertEqual(entry["memory_claim"]["units"], [entry["systemd_service"]], entry["id"])
                # A bake's spark-small step is its side container, counted while it runs (root ADR-0605 §3).
                self.assertEqual(entry["memory_claim"].get("beside"),
                                 "2560m" if entry["id"].startswith("by_pnu_") else None, entry["id"])
        self.assertEqual(set(jobs["memory_claims"]["static_reserve"]), {"spark", "gpu"})
        job_specs.memory_claims(jobs)
        # Planted: a claimed unit name that is no service name.
        broken = copy.deepcopy(jobs)
        job(broken, ALL_LANES[0])["memory_claim"] = {"units": ["foundation-silver-refresh@.service"]}
        with self.assertRaises(job_specs.JobListError):
            job_specs.memory_claims(broken)

    def test_a_job_fed_every_hour_may_be_started_by_its_inputs(self):
        # Until root ADR-0605 a job started by inputs that change hourly counted its wait in hourly cycles,
        # and the served-parcel Gold build (#1609) and the real-transaction Gold build (#1629) were put on
        # the clock to pass that bound. Nothing in the list computes a wait now.
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        self.assertEqual(job(jobs, "gold_parcel_boundary_served_versions_build")["started_by"], "inputs")
        for lane in ALL_LANES[:3]:
            job(jobs, lane)["started_by"] = "inputs"
        job(jobs, "lineage_stewardship")["schedule"] = "40 * * * *"
        self.assertTrue(job_specs.load_specs(jobs, graph))


class EveryJobSaysItsOutcome(unittest.TestCase):
    """Root ADR-0260 §4: a job whose program never prints its run's outcome is refused here.

    The host runner is what fails such a run in production; this catches it in the pull request.
    """

    def test_every_jobs_program_prints_an_outcome_line(self):
        for spec in job_specs.load_specs():
            program = job_specs.PLATFORM_ROOT / entry_script(spec)[len(job_specs.RELEASE_PREFIX):]
            with self.subTest(spec.job_id):
                self.assertTrue(reports_outcome(program.read_text(encoding="utf-8")),
                                f"{program.name} never prints `foundation-job-outcome ...`")

    # A program jobs run with different arguments may print the line in one mode only, which the text
    # check above cannot see (2026-10-28: gold-panel-rebuild.sh printed it for `all` and `kinds`, not for
    # the one table gold_public_auction_rebuild runs). Each such program's own test runs every registered
    # job's arguments and reads the run's last line.
    RUN_FOR_EVERY_JOB = {"gold-panel-rebuild.sh": "test_gold_panel_rebuild.py",
                         "by-pnu-serving-bake.sh": "test_by_pnu_serving_bake.py",
                         "data-go-kr-file-data-cycle.sh": "test_data_go_kr_file_data_command.py",
                         "registered-factory-cycle.sh": "test_registered_factory_command.py"}

    def test_a_program_jobs_run_in_several_modes_is_run_in_each(self):
        modes = {}
        for spec in job_specs.load_specs():
            # A template's `%i` is one mode with the instance as its argument, not one mode per instance.
            unit = job_specs.service_unit_file(spec.systemd_service).read_text(encoding="utf-8")
            words = re.search(r"^ExecStart=(.+)$", unit, flags=re.MULTILINE).group(1).split()
            modes.setdefault(pathlib.PurePosixPath(words[0]).name, set()).add(tuple(words[1:]))
        for program, arguments in modes.items():
            if len(arguments) > 1:
                with self.subTest(program):
                    self.assertIn(program, self.RUN_FOR_EVERY_JOB, f"jobs run {program} as {sorted(arguments)}")
                    test = (pathlib.Path(__file__).parent / self.RUN_FOR_EVERY_JOB[program]).read_text(encoding="utf-8")
                    self.assertIn("def test_every_registered_job_of_this_script_ends_with_one_outcome_line", test)

    def test_a_program_that_only_mentions_the_line_is_refused(self):
        self.assertTrue(reports_outcome("run\nprintf 'foundation-job-outcome changed\\n'\n"))
        self.assertTrue(reports_outcome('    print("foundation-job-outcome unchanged")\n'))
        self.assertFalse(reports_outcome("# ends with `foundation-job-outcome changed`\nexec run\n"))
        self.assertFalse(reports_outcome("exec run\n"))
        self.assertTrue(reports_outcome('exec "${PUBLISHER_BIN}" run-silver-refresh\n'))
        self.assertFalse(reports_outcome('exec "${PUBLISHER_BIN}" run-something-else\n'))

    def test_a_program_that_can_say_changed_can_also_say_unchanged(self):
        # `changed` starts the readers, so it has to rest on evidence of a write. A program with no
        # `unchanged` branch says `changed` on every no-op: 2026-10-27 the floor job did on
        # `already_retained ... persisted_row_count=0`, as did the outbox tick and the lineage cycle.
        for spec in job_specs.load_specs():
            program = job_specs.PLATFORM_ROOT / entry_script(spec)[len(job_specs.RELEASE_PREFIX):]
            with self.subTest(spec.job_id):
                self.assertFalse(changed_without_unchanged(program.read_text(encoding="utf-8")),
                                 f"{program.name} can say `changed` but never `unchanged`")

    def test_a_program_that_always_says_changed_is_refused(self):
        self.assertTrue(changed_without_unchanged("run\nprintf 'foundation-job-outcome changed\\n'\n"))
        self.assertFalse(changed_without_unchanged(
            "[ \"$n\" = 0 ] && echo foundation-job-outcome unchanged && exit 0\necho foundation-job-outcome changed\n"))
        self.assertFalse(changed_without_unchanged("# foundation-job-outcome changed\necho foundation-job-outcome failed x\n"))


class TheRunOutcome(unittest.TestCase):
    """A run's last `foundation-job-outcome` line decides whether its outputs start anything."""

    def test_changed_and_unchanged(self):
        self.assertEqual(job_specs.job_outcome(b"loaded\nfoundation-job-outcome changed\nresult=success\n"), "changed")
        self.assertEqual(job_specs.job_outcome(b"nothing to do\nfoundation-job-outcome unchanged\n"), "unchanged")
        self.assertEqual(job_specs.job_outcome("foundation-job-outcome unchanged\r\n"), "unchanged")

    def test_waiting_and_failed_carry_a_reason_and_withhold_the_events(self):
        # Root ADR-0260: a wait is not a failure, and a failure is not a success that exited 0.
        self.assertEqual(job_specs.job_outcome(
            b"foundation-job-outcome waiting edition 202610 awaits its contract entry\n"), "waiting")
        self.assertEqual(job_specs.job_outcome(b"foundation-job-outcome failed gate crashed\r\n"), "failed")
        for outcome in ("unchanged", "waiting", "failed"):
            self.assertIn(outcome, job_specs.WITHHOLDS_EVENTS)
        self.assertNotIn("changed", job_specs.WITHHOLDS_EVENTS)

    def test_no_line_counts_as_changed(self):
        for output in [b"", None, b"silver-refresh-outcome lane=x outcome=unchanged\n",
                       b"foundation-job-outcome maybe\n", b"note: foundation-job-outcome unchanged\n",
                       b"foundation-job-outcome unchanged but more\n", b"foundation-job-outcome waiting\n",
                       b"foundation-job-outcome failed \n"]:
            with self.subTest(output=output):
                self.assertEqual(job_specs.job_outcome(output), "changed")

    def test_the_last_line_decides_and_only_the_tail_is_read(self):
        self.assertEqual(job_specs.job_outcome(
            b"foundation-job-outcome unchanged\nfoundation-job-outcome changed\n"), "changed")
        early = b"foundation-job-outcome unchanged\n" + b"x" * job_specs.OUTCOME_TAIL_BYTES
        self.assertEqual(job_specs.job_outcome(early), "changed")

    def test_an_asset_is_the_dataset_the_run_reports(self):
        for spec in job_specs.load_specs():
            for dataset in spec.inputs + spec.outputs:
                namespace, name = dataset
                self.assertEqual(job_specs.asset_uri(dataset), f"{namespace}://{name}")
        uris = {job_specs.asset_uri(dataset) for spec in job_specs.load_specs() for dataset in spec.inputs + spec.outputs}
        datasets = {dataset for spec in job_specs.load_specs() for dataset in spec.inputs + spec.outputs}
        self.assertEqual(len(uris), len(datasets), "two datasets share an asset")


class ThePoolsTheSchedulerHas(unittest.TestCase):
    """jobs.v1.json `pools` is the one list: the runtime creates them, compose leaves room for them."""

    def test_the_dagster_run_queue_admits_the_pools_a_default_load_a_proxied_run_and_a_check(self):
        # A proxied job's run is a Dagster run (root ADR-0431 §5) Airflow's parallelism bounds. Seven runs at
        # once: the pools' slots, one default-pool load beside full pools, a proxied run and a check run. No
        # more of a pool's runs than its slots is Dagster's own pools' work (root ADR-0605). No tag limit:
        # Dagster counts a run its full pool holds back against every tag limit it carries, so one starved
        # every run behind Gold's queued spark runs (root ADR-0612; test_dagster_observe.py runs it).
        compose = (job_specs.PLATFORM_ROOT / "compose.orchestration.yml").read_text(encoding="utf-8")
        queue = (job_specs.PLATFORM_ROOT / "orchestration/dagster/dagster.yaml").read_text(encoding="utf-8")
        [most] = re.findall(r"max_concurrent_runs: (\d+)", queue)
        pools = job_specs.declared_pools(real_inputs()[0])
        self.assertEqual(int(most), sum(pools.values()) + 3)
        self.assertNotIn("tag_concurrency_limits", queue)
        # The code server's cap counts every run (compose.orchestration.yml): 100 + 2 x 169 + runs x 169.
        [cap] = re.findall(r"(?m)^  dagster-code-server:\n(?:    .*\n)*?    mem_limit: (\d+)m$", compose)
        self.assertGreaterEqual(int(cap), 100 + 2 * 169 + int(most) * 169)
        self.assertRegex(queue, r"(?m)^concurrency:\n  pools:\n    granularity: run\n    default_limit: 1$")
        self.assertRegex(queue, r"(?m)^  free_slots_after_run_end_seconds: \d+$")

    def test_parallelism_leaves_a_slot_for_default_pool_jobs(self):
        compose = (job_specs.PLATFORM_ROOT / "compose.orchestration.yml").read_text(encoding="utf-8")
        [parallelism] = re.findall(r'AIRFLOW__CORE__PARALLELISM: "(\d+)"', compose)
        slots = sum(job_specs.declared_pools(real_inputs()[0]).values())
        # Every declared pool full at once, and outbox_publish (default_pool) still starts.
        self.assertGreaterEqual(int(parallelism), slots + 1)

    def test_the_small_spark_differs_from_spark_only_in_its_cap_and_name(self):
        # compose.lakehouse.yml cannot share a service through extends or anchors
        # (check-container-runtime-policy.sh), so the fold's Spark is written out in full. It must
        # stay the same Spark: only the memory cap the host budget counts and the name may differ.
        compose = (job_specs.PLATFORM_ROOT / "compose.lakehouse.yml").read_text(encoding="utf-8")
        def block(name):
            body = re.search(rf"(?ms)^  {re.escape(name)}:\n(.*?)(?=^\S|^  \S)", compose).group(1)
            return [line for line in body.splitlines()
                    if line.strip() and not line.lstrip().startswith("#")
                    and not line.startswith(("    mem_limit:", "    container_name:"))]
        self.assertEqual(block("spark-small"), block("spark"))
        self.assertRegex(compose, r"(?m)^  spark-small:\n(?:    .*\n)*?    mem_limit: \d+[mg]$")

    def test_the_runtime_creates_the_declared_pools_and_no_others(self):
        runtime = (job_specs.PLATFORM_ROOT / "scripts/deploy/airflow-runtime.sh").read_text(encoding="utf-8")
        self.assertNotRegex(runtime, r"pools set [a-z]", "a pool named in the script is a second list")
        self.assertIn('json.load(open(sys.argv[1]))["pools"]', runtime)


class EveryBakedSurfaceHasAJob(unittest.TestCase):
    """A serving surface made by a bake is produced by a registered job, or exempt with a reason."""

    def test_the_real_lists_pass(self):
        self.assertEqual(job_specs.baked_surfaces_without_a_job(), [])

    def test_the_by_pnu_bakes_are_registered_jobs(self):
        jobs, graph = real_inputs()
        edges = {edge["id"]: edge["to"] for edge in graph["edges"]}
        produced = {edges[edge]: job["id"] for job in jobs["jobs"] for edge in job["pipeline_graph_edges"]}
        self.assertEqual(produced["parcel-by-pnu-serving"], "by_pnu_serving_bake")
        self.assertEqual(produced["building-by-pnu-serving"], "by_pnu_serving_bake")

    def problems(self, mutate_jobs=lambda jobs: None, mutate_graph=lambda graph: None):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        mutate_jobs(jobs)
        mutate_graph(graph)
        return job_specs.baked_surfaces_without_a_job(jobs, graph)

    def test_a_planted_baked_surface_without_a_job_is_refused(self):
        def plant(graph):
            graph["nodes"].append({"id": "planted-by-pnu-serving", "type": "serving_surface",
                                   "surface_kind": "r2_baked_documents"})
            graph["edges"].append({"id": "gold-parcel-panel-to-planted-by-pnu-serving",
                                   "from": "gold-parcel-panel", "to": "planted-by-pnu-serving"})
        self.assertEqual(self.problems(mutate_graph=plant), [
            "baked serving surface 'planted-by-pnu-serving' has no producing job in jobs.v1.json and no exemption"])

    def test_a_planted_tile_unit_without_a_job_is_refused(self):
        def plant(graph):
            graph["nodes"].append({"id": "planted-tiles", "type": "serving_surface", "surface_kind": "tiles"})
        self.assertEqual(len(self.problems(mutate_graph=plant)), 1)

    def test_removing_a_bake_job_exposes_its_surface(self):
        def drop(jobs):
            bake(jobs)["pipeline_graph_edges"].remove("gold-building-panel-to-building-by-pnu-serving")
        self.assertEqual(self.problems(mutate_jobs=drop), [
            "baked serving surface 'building-by-pnu-serving' has no producing job in jobs.v1.json and no exemption"])

    def test_a_stale_unknown_or_unreasoned_exemption_is_refused(self):
        for surface, reason, expected in [
            ("parcel-by-pnu-serving", "kept by hand", "is stale"),
            ("no-such-surface", "kept by hand", "is not a baked serving surface"),
            ("gongzzang-panel", "kept by hand", "is not a baked serving surface"),
        ]:
            with self.subTest(surface=surface):
                problems = self.problems(mutate_jobs=lambda jobs: jobs["serving_surfaces_without_a_job"].append(
                    {"surface": surface, "reason": reason}))
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(expected, problems[0])
        def unreasoned(jobs):
            # Every baked surface has a job now; take the parcel tile bake's edge away to need one.
            bake = next(job for job in jobs["jobs"] if job["id"] == "parcel_tile_bake")
            bake["pipeline_graph_edges"].remove("gold-parcel-boundary-served-versions-to-parcel-tiles")
            jobs["serving_surfaces_without_a_job"].append({"surface": "parcel-tiles", "reason": ""})
        self.assertEqual(self.problems(mutate_jobs=unreasoned), ["exemption 'parcel-tiles' gives no reason"])


class EveryDatasetSaysHowItIsMade(unittest.TestCase):
    """A lakehouse dataset is written by a job, or its graph node says why not (root ADR-0234)."""

    def test_the_real_lists_pass(self):
        self.assertEqual(job_specs.datasets_without_a_job(), [])

    def problems(self, mutate_jobs=lambda jobs: None, mutate_graph=lambda graph: None):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        mutate_jobs(jobs)
        mutate_graph(graph)
        return job_specs.datasets_without_a_job(jobs, graph)

    @staticmethod
    def node(graph, node_id):
        return next(node for node in graph["nodes"] if node["id"] == node_id)

    @staticmethod
    def unwritten(jobs):
        # The industrial-complex Silver load was the last dataset made by hand (until 2026-11-22): taking its
        # job's edges away makes it one again, the case these refusals are about.
        job(jobs, "silver_industrial_complexes")["pipeline_graph_edges"].clear()
        job(jobs, "silver_industrial_complexes")["reads_data_contracts"] = True

    def test_a_dataset_that_says_nothing_is_refused(self):
        problems = self.problems(mutate_jobs=self.unwritten)
        self.assertEqual(problems, [
            "dataset 'silver-industrial-complexes' has no job in jobs.v1.json and does not say why (unscheduled)"])

    def test_removing_a_job_edge_exposes_its_dataset(self):
        def drop(jobs):
            # The derive's edges are the AWS-only job lineage_derive's since the root switch (root ADR-0635).
            next(entry for entry in jobs["aws_jobs"] if entry["id"] == "lineage_derive")["pipeline_graph_edges"].clear()
        self.assertTrue(any("silver-parcel-lineage" in problem for problem in self.problems(mutate_jobs=drop)))

    def test_a_declaration_a_job_made_stale_is_refused(self):
        def plant(graph):
            self.node(graph, "silver-land-use-zone-code")["unscheduled"] = "needs_job"
        problems = self.problems(mutate_graph=plant)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("but job silver_refresh_land_use_zone_code writes it", problems[0])

    def test_an_unknown_value_a_missing_runbook_or_a_wrong_node_is_refused(self):
        for node_id, change, expected in [
            ("silver-industrial-complexes", {"unscheduled": "sometimes"}, "not one of"),
            ("silver-industrial-complexes", {"runbook_ref": "no/such/runbook.md"}, "names no file"),
            ("gongzzang-panel", {"unscheduled": "on_event"}, "is not a lakehouse dataset"),
            ("silver-complex-parcel-memberships", {"unscheduled": "needs_job"}, "is not a lakehouse dataset"),
        ]:
            with self.subTest(node=node_id):
                ours = node_id == "silver-industrial-complexes"
                planted = {"unscheduled": "on_event", **change} if ours else change
                problems = self.problems(
                    mutate_jobs=self.unwritten if ours else lambda jobs: None,
                    mutate_graph=lambda graph, node_id=node_id, planted=planted: self.node(graph, node_id).update(planted))
                self.assertEqual(len(problems), 1, problems)
                self.assertIn(expected, problems[0])


class FloorCycleOutcome(unittest.TestCase):
    """`changed` needs evidence of a write: the cycle's persisted rows (2026-10-27: the floor job said
    `changed` on `action=already_retained ... persisted_row_count=0`, and could start Gold for nothing)."""

    def run_cycle(self, printed):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            script, release = FloorCycleAdapter().release_wrapper(root, "#!/bin/sh\nprintf '%s\\n' '" + printed + "'\n")
            env = {
                "PATH": os.environ["PATH"], "DATABASE_URL": "postgres://fixture/fixture",
                "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT": str(release),
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_HISTORY_PATH": "/fixture/history.json",
                "FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE": "sha256:" + "a" * 64,
                "FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT": "/fixture/state",
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_DUCKDB_ROOT": "/fixture/duckdb",
            }
            result = subprocess.run(["bash", str(script)], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            return result.stdout.splitlines()[-1]

    def test_an_already_retained_edition_is_unchanged(self):
        self.assertEqual(self.run_cycle(
            "remote-lakehouse-job-ok job=building_register_floors_pipeline_full action=already_retained "
            "retained_row_count=21 persisted_row_count=0 audit_recorded=false"), "foundation-job-outcome unchanged")

    def test_persisted_rows_are_a_change(self):
        self.assertEqual(self.run_cycle(
            "remote-lakehouse-job-ok job=building_register_floors_pipeline_full contract=floor row_count=21 "
            "persisted_row_count=21"), "foundation-job-outcome changed")

    def test_no_job_line_is_not_a_change(self):
        self.assertEqual(self.run_cycle("ran"),
                         "foundation-job-outcome failed the cycle printed no remote-lakehouse-job-ok line")


class FloorCycleAdapter(unittest.TestCase):
    # The host layout (root ADR-0134): the read-only source under releases/<sha>, its trusted
    # build output under artifacts/<sha>, and FLOOR's configuration under config/<sha>.
    RELEASE_ID = "e" * 40

    def release_wrapper(self, root, publisher_source, release_id=RELEASE_ID):
        release = root / "releases" / release_id
        ops = release / "scripts/ops"
        ops.mkdir(parents=True)
        for name in ["building-register-floor-cycle.sh", "runtime-database-url.py", "admitted-writer-runtime.sh"]:
            (ops / name).write_bytes((job_specs.PLATFORM_ROOT / "scripts/ops" / name).read_bytes())
        artifacts = root / "artifacts" / release_id
        artifacts.mkdir(parents=True)
        binary = artifacts / "foundation-outbox-publisher"
        binary.write_text(publisher_source)
        binary.chmod(0o555)
        (artifacts / "build.json").write_text(json.dumps({"source": release_id, "publisher_image": "sha256:" + "a" * 64, "tippecanoe_image": "sha256:" + "d" * 64, "files": {
            "foundation-outbox-publisher": hashlib.sha256(publisher_source.encode()).hexdigest(),
            "jars/fixture.jar": "0" * 64}}))
        return ops / "building-register-floor-cycle.sh", release

    @staticmethod
    def floor_config(release):
        config = release.parent.parent / "config" / release.name / "building-register-floor.env"
        config.parent.mkdir(parents=True, exist_ok=True)
        return config

    def test_run_and_cleanup_use_the_same_captured_configuration_after_current_switches(self):
        unit = (job_specs.SYSTEMD / "foundation-building-register-floor.service").read_text()
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            releases = [root / "releases" / (name * 40) for name in ["a", "b"]]
            for release in releases:
                wrapper = release / "scripts/ops/building-register-floor-cycle.sh"
                wrapper.parent.mkdir(parents=True)
                wrapper.write_text('#!/bin/sh\nprintf "%s:%s" "' + release.name + '" "${1:-run}"\n')
                wrapper.chmod(0o755)
            current = root / "current"
            current.symlink_to(releases[0], target_is_directory=True)
            runtime = root / "runtime"
            runtime.mkdir()
            for release in releases:
                self.floor_config(release).write_text(
                    "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT=" + str(release) + "\n")
                # Nothing inside the release is read: admission refuses any file it does not hold.
                (release / ".foundation-floor.env").write_text(
                    "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT=/not-the-config\n")
            invocation = "a" * 32
            environment = {"PATH": os.environ["PATH"], "RUNTIME_DIRECTORY": str(runtime),
                           "INVOCATION_ID": invocation}
            for phase, expected in [("ExecStart", releases[0].name + ":run"),
                                    ("ExecStopPost", releases[0].name + ":cleanup")]:
                command = re.search(r"^" + phase + r"=/bin/bash -ec '(.+)'$", unit, flags=re.MULTILINE)
                self.assertIsNotNone(command)
                script = command.group(1).replace("$$", "$").replace(
                    "/opt/foundation-platform/current", str(current))
                result = subprocess.run(["bash", "-ec", script], env=environment,
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout, expected)
                current.unlink()
                current.symlink_to(releases[1], target_is_directory=True)
            snapshot = runtime / (invocation + ".env")
            captured = snapshot.read_bytes()
            start = re.search(r"^ExecStart=/bin/bash -ec '(.+)'$", unit, re.MULTILINE).group(1)
            start = start.replace("$$", "$").replace("/opt/foundation-platform/current", str(current))
            collision = subprocess.run(["bash", "-ec", start], env=environment, capture_output=True)
            self.assertNotEqual(collision.returncode, 0)
            self.assertEqual(collision.stdout, b"")
            self.assertEqual(snapshot.read_bytes(), captured)
            snapshot.unlink()
            stop = re.search(r"^ExecStopPost=/bin/bash -ec '(.+)'$", unit, re.MULTILINE).group(1).replace("$$", "$")
            missing = subprocess.run(["bash", "-ec", stop], env=environment, capture_output=True)
            self.assertNotEqual(missing.returncode, 0)
            self.assertEqual(missing.stdout, b"")
            snapshot.symlink_to(self.floor_config(releases[1]))
            linked = subprocess.run(["bash", "-ec", stop], env=environment, capture_output=True)
            self.assertNotEqual(linked.returncode, 0)
            self.assertEqual(linked.stdout, b"")
            snapshot.unlink()
            # A copied config must not redirect this invocation away from the captured current.
            self.floor_config(releases[1]).write_text(
                "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT=" + str(releases[0]) + "\n")
            redirected = subprocess.run(["bash", "-ec", start], env=environment, capture_output=True)
            self.assertNotEqual(redirected.returncode, 0)
            self.assertEqual(redirected.stdout, b"")
            self.assertFalse(snapshot.exists(), "failed start must not redirect ExecStopPost either")
            # A link in place of the configuration is not read either.
            config = self.floor_config(releases[1])
            config.unlink()
            config.symlink_to(self.floor_config(releases[0]))
            linked = subprocess.run(["bash", "-ec", start], env=environment, capture_output=True)
            self.assertNotEqual(linked.returncode, 0)
            self.assertEqual(linked.stdout, b"")
            self.assertFalse(snapshot.exists())

    def test_compose_connection_is_projected_without_copying_credentials(self):
        source_url = "postgres://reader:encoded%40password@postgres:5433/catalogue?sslmode=disable"
        config = {"services": {
            "foundation-api": {"environment": {"DATABASE_URL": source_url}},
            "postgres": {"ports": [{"host_ip": "127.0.0.1", "published": "15439", "target": 5433, "protocol": "tcp"}]},
        }}
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            docker = root / "docker"
            docker.write_text("#!/bin/sh\ncat <<'JSON'\n" + json.dumps(config) + "\nJSON\n")
            docker.chmod(0o755)
            script, release = self.release_wrapper(root, '#!/bin/sh\nprintf "%s\\n" "$DATABASE_URL"\n')
            env = {
                "PATH": str(root) + os.pathsep + os.environ["PATH"],
                "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT": str(release),
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_HISTORY_PATH": "/fixture/history.json",
                "FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE": "sha256:" + "a" * 64,
                "FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT": "/fixture/state",
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_DUCKDB_ROOT": "/fixture/duckdb",
            }
            result = subprocess.run(["bash", str(script)], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            # The cycle's own output, then the run's outcome once it exited 0 (root ADR-0260); this
            # stand-in reports no job, which is not taken for a change (FloorCycleOutcome).
            self.assertEqual(result.stdout.splitlines(), [
                source_url.replace("postgres:5433", "127.0.0.1:15439"), "foundation-job-outcome failed the cycle printed no remote-lakehouse-job-ok line"])
            self.assertEqual(result.stderr, "")
            # A failed Compose command must not be masked by a successful JSON consumer.
            docker.write_text(docker.read_text() + "exit 19\n")
            result = subprocess.run(["bash", str(script)], env=env, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "")
            self.assertNotIn("password", result.stderr)

    def test_publisher_is_the_release_artifact_for_run_and_cleanup(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            _, release = self.release_wrapper(root, '#!/bin/sh\nprintf "%s\\n" "$1"\n')
            (root / "current").symlink_to(release, target_is_directory=True)
            # The shared binary production ran before root ADR-0134, and the old override.
            stale = root / "bin/foundation-outbox-publisher"
            stale.parent.mkdir()
            stale.write_text('#!/bin/sh\nprintf stale\n')
            stale.chmod(0o755)
            env = {
                "PATH": os.environ["PATH"], "INVOCATION_ID": "a" * 32,
                "DATABASE_URL": "postgres://fixture/fixture",
                "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT": str(release),
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_HISTORY_PATH": "/fixture/history.json",
                "FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE": "sha256:" + "a" * 64,
                "FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT": str(root / "state"),
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_DUCKDB_ROOT": str(root / "duckdb"),
                "FOUNDATION_BUILDING_REGISTER_FLOOR_PUBLISHER_BIN": str(stale),
                "PUBLISHER_BIN": str(stale),
            }
            script = root / "current/scripts/ops/building-register-floor-cycle.sh"
            for args, lines in [([], ["run-building-register-floor-cycle", "foundation-job-outcome failed the cycle printed no remote-lakehouse-job-ok line"]),
                                (["cleanup"], ["stop-building-register-floor-cycle"])]:
                result = subprocess.run(["bash", str(script), *args], env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), lines)
            # A substituted artifact is refused before it runs, for cleanup as well.
            binary = root / "artifacts" / release.name / "foundation-outbox-publisher"
            binary.chmod(0o755)
            binary.write_text('#!/bin/sh\nprintf substituted\n')
            binary.chmod(0o555)
            for args in [[], ["cleanup"]]:
                result = subprocess.run(["bash", str(script), *args], env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 65)
                self.assertEqual(result.stdout, "")
                self.assertIn("publisher sha256 differs", result.stderr)

    def test_cleanup_needs_only_invocation_and_rejects_unknown_arguments(self):
        with tempfile.TemporaryDirectory() as directory:
            script, _ = self.release_wrapper(pathlib.Path(directory), '#!/usr/bin/env bash\n[[ "$#" == 1 && "$1" == stop-building-register-floor-cycle ]] || exit 99\nprintf cleaned\n')
            env = {"PATH": os.environ["PATH"], "INVOCATION_ID": "a" * 32}
            result = subprocess.run(["bash", str(script), "cleanup"], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "cleaned")
            for args in [["unknown"], ["cleanup", "extra"], ["run", "extra"]]:
                result = subprocess.run(["bash", str(script), *args], env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 64)
                self.assertEqual(result.stdout, "")
            del env["INVOCATION_ID"]
            result = subprocess.run(["bash", str(script), "cleanup"], env=env, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, "")

    def test_required_environment_and_child_exit_are_preserved(self):
        required = {
            "DATABASE_URL": "postgres://fixture/fixture",
            "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_HISTORY_PATH": "/fixture/history.json",
            "FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE": "sha256:" + "a" * 64,
            "FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT": "/fixture/state",
            "FOUNDATION_PLATFORM_BUILDING_REGISTER_FLOOR_DUCKDB_ROOT": "/fixture/duckdb",
        }
        with tempfile.TemporaryDirectory() as directory:
            script, release = self.release_wrapper(pathlib.Path(directory), '#!/usr/bin/env bash\n[[ "$#" == 1 && "$1" == run-building-register-floor-cycle ]] || exit 99\nprintf "%s" "$DATABASE_URL"\nexit 23\n')
            required["FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT"] = str(release)
            env = {"PATH": os.environ["PATH"], **required}
            result = subprocess.run(["bash", str(script)], env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 23)
            self.assertEqual(result.stdout, required["DATABASE_URL"])
            for name in required:
                with self.subTest(name=name):
                    missing = {key: value for key, value in env.items() if key != name}
                    result = subprocess.run(["bash", str(script)], env=missing, capture_output=True, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertEqual(result.stdout, "")
            redirected = subprocess.run(["bash", str(script)], env={**env,
                "FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT": "/not-the-running-release"}, capture_output=True, text=True)
            self.assertNotEqual(redirected.returncode, 23)
            self.assertNotEqual(redirected.returncode, 0)
            self.assertEqual(redirected.stdout, "")


class ProducersAtASourceGroup(unittest.TestCase):
    """W121 and W101c 2026-12-02: a source group with more than one collector starts each load only from the
    collectors that land the Bronze it reads; an edge that names no slugs meets any (today's behaviour)."""

    @staticmethod
    def inputs(parcel_slugs=("vworldkr__parcel",), sweep_slugs=None):
        nodes = [{"id": "parcel-collection", "type": "serving_surface"}, {"id": "daily-sweep", "type": "serving_surface"},
                 {"id": "source-v", "type": "source_group"},
                 {"id": "silver-parcels", "type": "silver_table", "table_name": "silver.parcels"},
                 {"id": "silver-zoning", "type": "silver_table", "table_name": "silver.zoning"}]
        edges = [{"id": "parcel-collection-to-source-v", "from": "parcel-collection", "to": "source-v",
                  "relation": "schedules"},
                 {"id": "daily-sweep-to-source-v", "from": "daily-sweep", "to": "source-v", "relation": "schedules"},
                 {"id": "source-v-to-silver-parcels", "from": "source-v", "to": "silver-parcels", "relation": "feeds",
                  "source_slugs": ["vworldkr__parcel"]},
                 {"id": "source-v-to-silver-zoning", "from": "source-v", "to": "silver-zoning", "relation": "feeds",
                  "source_slugs": ["vworldkr__zoning"]}]
        if parcel_slugs is not None:
            edges[0]["source_slugs"] = list(parcel_slugs)
        if sweep_slugs is not None:
            edges[1]["source_slugs"] = list(sweep_slugs)
        jobs = {"jobs": [{"id": job_id, "enabled": True, "pipeline_graph_edges": [edge]} for job_id, edge in (
            ("parcel_collect", "parcel-collection-to-source-v"), ("sweep", "daily-sweep-to-source-v"),
            ("parcels_load", "source-v-to-silver-parcels"), ("zoning_load", "source-v-to-silver-zoning"))]}
        return jobs, {"nodes": nodes, "edges": edges}

    def test_a_collector_that_names_its_bronze_feeds_only_the_loads_that_read_it(self):
        feeders = job_specs.producers(*self.inputs())
        self.assertEqual(feeders["parcels_load"], ["parcel_collect", "sweep"])
        self.assertEqual(feeders["zoning_load"], ["sweep"], "the parcel collector lands none of the zoning files")

    def test_an_edge_that_names_no_slugs_meets_any(self):
        self.assertEqual(job_specs.producers(*self.inputs(parcel_slugs=None))["zoning_load"], ["parcel_collect", "sweep"])
        feeders = job_specs.producers(*self.inputs(sweep_slugs=["vworldkr__zoning"]))
        self.assertEqual((feeders["parcels_load"], feeders["zoning_load"]), (["parcel_collect"], ["sweep"]))


if __name__ == "__main__":
    unittest.main()


class EveryJobWritesInsideItsSandbox(unittest.TestCase):
    """Root ADR-0266: a job's state paths are its jobs.v1.json `state_paths`, and no state root comes
    from an EnvironmentFile. Rendering the units' ReadWritePaths from them, and refusing a unit that
    differs or jobs sharing a unit with other paths, is the crate foundation-jobs (root ADR-0270 §1)."""

    def test_the_real_lists_pass(self):
        self.assertEqual(job_specs.state_path_problems(), [])

    def problems(self, mutate_jobs=lambda jobs: None, files=None):
        jobs = json.loads(job_specs.JOBS.read_text(encoding="utf-8"))
        mutate_jobs(jobs)
        files = files or {}
        return job_specs.state_path_problems(
            jobs=jobs, read=lambda path: files.get(path.name, path.read_text(encoding="utf-8")))

    def test_a_state_root_taken_from_an_environment_file_is_refused(self):
        # The 2026-10-16 failure: map-edit-fold.env sets FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT.
        script = (job_specs.PLATFORM_ROOT / "scripts/ops/parcel-registry-cycle.sh").read_text(encoding="utf-8")
        planted = script.replace("${FOUNDATION_PARCEL_REGISTRY_LAKEHOUSE_ROOT:-",
                                 "${FOUNDATION_PLATFORM_LAKEHOUSE_STATE_ROOT:-", 1)
        self.assertNotEqual(planted, script)
        problems = self.problems(files={"parcel-registry-cycle.sh": planted})
        self.assertTrue(any("parcel_registry" in p and "EnvironmentFile" in p for p in problems), problems)

    def test_a_literal_default_outside_what_the_unit_may_write_is_refused(self):
        script = (job_specs.PLATFORM_ROOT / "scripts/ops/parcel-number-change-collect.sh").read_text(encoding="utf-8")
        planted = 'OTHER_STATE_ROOT="${FOUNDATION_SYNTHETIC_STATE_ROOT:-/var/lib/foundation-platform/elsewhere}"\n' + script
        problems = self.problems(files={"parcel-number-change-collect.sh": planted})
        self.assertTrue(any("parcel_number_change_history" in p and "/var/lib/foundation-platform/elsewhere" in p
                            for p in problems), problems)


class TheDagsterStage(unittest.TestCase):
    """Root ADR-0431: which orchestrator decides and runs a job, and the order the families move in."""

    def refused(self, mutate, expected):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        mutate(jobs)
        with self.assertRaises(job_specs.JobListError) as raised:
            job_specs.load_specs(jobs, graph)
        self.assertIn(expected, str(raised.exception))

    def test_a_switched_on_job_is_born_in_the_dual_run(self):
        # 2026-11-13: 24 switched-on jobs had no stage; Airflow alone decided them and no comparison was kept.
        self.refused(lambda jobs: enabled(jobs).pop("dagster_stage"), "in the dual run from its first release")
        stages = {job["id"]: job.get("dagster_stage", "airflow") for job in real_inputs()[0]["jobs"] if job["enabled"]}
        self.assertNotIn("airflow", stages.values())

    def test_an_unknown_stage(self):
        self.refused(lambda jobs: jobs["jobs"][0].update(dagster_stage="both"), "must be one of")

    def test_a_proxied_job_runs_in_dagster_by_its_name_with_its_queue_tags(self):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        job = enabled(jobs)
        job["dagster_stage"] = "proxied"
        spec = next(spec for spec in job_specs.load_specs(jobs, graph) if spec.job_id == job["id"])
        self.assertEqual(spec.dagster_stage, "proxied")
        self.assertEqual(spec.dagster_job, f"foundation_job__{job['id']}")
        value = jobs["priority_classes"][job.get("priority_class", "default")]["value"]
        self.assertEqual(spec.dagster_tags("triggered"), {"foundation/run-kind": "triggered", "foundation/run": "job",
                                                          # The class and nothing else (root ADR-0605).
                                                          "dagster/priority": str(value),
                                                          # Root ADR-0565 §9: run monitoring fails a run whose
                                                          # process died once its scheduled start's limit passed.
                                                          "dagster/max_runtime_seconds": str(60 * spec.timeout_minutes)})
        for kind in ("", "triggered", "requested 11111111-1111-4111-8111-111111111111"):
            self.assertTrue(job_specs.RUN_KIND.fullmatch(kind), kind)
        for kind in (" triggered", "triggered; reboot", "requested x", "check"):
            self.assertFalse(job_specs.RUN_KIND.fullmatch(kind), kind)

    def test_a_job_past_shadow_needs_the_dagster_that_runs_it(self):
        # 2026-11-06..09 the code location did not load while the deploy said "observing" (#1204); with
        # the observer off nothing would launch a proxied job's run at all.
        def proxied_without_dagster(jobs):
            enabled(jobs).update(dagster_stage="proxied")
            jobs["observers"]["dagster"]["enabled"] = False
        self.refused(proxied_without_dagster, "observers.dagster.enabled leaves off")

    def test_a_switched_off_job_stays_with_airflow(self):
        self.refused(lambda jobs: switch_off(bake(jobs), dagster_stage="shadow", disabled_reason="off"),
                     "stays at dagster_stage airflow")

    def test_every_job_names_its_group(self):
        # Root ADR-0583 §2: a switched-off job too, so it is born where its group is when switched on.
        specs = job_specs.load_specs()
        self.assertEqual({spec.dagster_group for spec in specs}, set(job_specs.DAGSTER_GROUPS))
        self.refused(lambda jobs: jobs["jobs"][0].pop("dagster_group"), "dagster_group must be one of")
        self.refused(lambda jobs: switch_off(bake(jobs), dagster_group="serving", disabled_reason="off"),
                     "dagster_group must be one of")

    def test_the_groups_move_downstream_first(self):
        # Root ADR-0583 §1: switching the groups to `dagster` in their order leaves no Airflow job started by
        # the outputs of a job Dagster decides, at every step. The reconciler moves last, with its group.
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        feeders = job_specs.producers(jobs, graph)
        for group in job_specs.DAGSTER_GROUPS:
            for job in jobs["jobs"]:
                if job["enabled"] and job["dagster_group"] == group:
                    job["dagster_stage"] = "dagster"
            self.assertEqual(job_specs.dagster_order(jobs, feeders), [], group)
            self.assertEqual(job_specs.dagster_groups(jobs), [], group)

    def test_a_dagster_job_feeds_only_dagster_jobs(self):
        jobs, graph = (copy.deepcopy(value) for value in real_inputs())
        before_any_switch(jobs)
        feeders = job_specs.producers(jobs, graph)
        by_id = {job["id"]: job for job in jobs["jobs"]}
        consumer = next(job_id for job_id, found in feeders.items()
                        if found and job_specs.started_by(by_id[job_id]) == "inputs"
                        and by_id[job_id]["enabled"] and by_id[found[0]]["enabled"])
        by_id[feeders[consumer][0]]["dagster_stage"] = "dagster"

        def waits_on_its_producer():
            return any(problem.startswith(f"{consumer}: started by the outputs")
                       for problem in job_specs.dagster_order(jobs, feeders))
        self.assertTrue(waits_on_its_producer())
        by_id[consumer]["dagster_stage"] = "dagster"
        self.assertFalse(waits_on_its_producer())
