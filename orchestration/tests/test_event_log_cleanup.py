"""The daily cleanup of Dagster's event log (foundation_dagster/event_log_cleanup.py).

What failing this prevents: a kind of event deleted that a sensor, an alert or Dagster itself still reads, so a failed
partition looks never tried and its lane runs again; a run that deletes before the coordinator read the count; rows of a
run still going deleted; a cleanup that deletes more than it counted and says it passed.
"""

import copy
import datetime
import json
import pathlib
import re
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from foundation_dagster import collect_lane, event_log_cleanup  # noqa: E402

try:
    import dagster
except ImportError:  # the code location's own tests run with it; the rest run anywhere
    dagster = None

PLATFORM = collect_lane.contract()
SETTINGS = PLATFORM["dagster"]["event_log_cleanup"]
NOW = datetime.datetime(2027, 1, 31, 3, tzinfo=datetime.timezone.utc)
PACKAGE = pathlib.Path(event_log_cleanup.__file__).parent
# The guide's list (docs.dagster.io, database-tuning, step 1.2).
GUIDE = {"ASSET_MATERIALIZATION_PLANNED", "ENGINE_EVENT", "HANDLED_OUTPUT", "LOADED_INPUT", "PIPELINE_CANCELING",
         "PIPELINE_ENQUEUED", "PIPELINE_STARTING", "RESOURCE_INIT_FAILURE", "RESOURCE_INIT_STARTED",
         "RESOURCE_INIT_SUCCESS", "STEP_INPUT", "STEP_OUTPUT", "STEP_WORKER_STARTED", "STEP_WORKER_STARTING"}


class Database:
    """Answers the module's statements from counts: `goes` of the ENGINE_EVENT rows go."""

    def __init__(self, goes=30, lost=0):
        self.goes, self.lost, self.sent = goes, lost, []

    def __call__(self, sql, parameters):
        self.sent.append((sql, parameters))
        if sql.startswith("SELECT COALESCE(min(id)"):
            return [{"first": 1, "last": 45000}]
        if sql == event_log_cleanup.COUNT:
            return [{"kind": "ENGINE_EVENT", "rows": 100 + self.goes, "deletable": self.goes, "deletable_bytes": self.goes * 10,
                     "bytes": 1000},
                    {"kind": "ASSET_MATERIALIZATION", "rows": 7 - self.lost * (self.goes == 0), "deletable": 0,
                     "deletable_bytes": 0, "bytes": 70}]
        if sql == event_log_cleanup.DELETE:
            gone, self.goes = self.goes, 0
            return gone
        return []

    def named(self, sql):
        return [parameters for each, parameters in self.sent if each == sql]


class TheAllowList(unittest.TestCase):
    def test_it_is_the_guide_s_less_the_planned_materialization(self):
        self.assertEqual(GUIDE - set(SETTINGS["event_types"]), {"ASSET_MATERIALIZATION_PLANNED"})
        self.assertEqual(set(SETTINGS["event_types"]) - GUIDE, set())

    @unittest.skipIf(dagster is None, "needs dagster")
    def test_no_module_here_reads_a_kind_on_it(self):
        read = {name for path in PACKAGE.glob("*.py")
                for name in re.findall(r"DagsterEventType\.([A-Z_]+)", path.read_text(encoding="utf-8"))}
        self.assertIn("ASSET_MATERIALIZATION_PLANNED", read)
        self.assertEqual({dagster.DagsterEventType[name].value for name in read} & set(SETTINGS["event_types"]), set())


class TheCleanup(unittest.TestCase):
    def clean(self, database, **changed):
        lines = []
        settings = {**copy.deepcopy(SETTINGS), **changed}
        return event_log_cleanup.clean(database, settings, NOW, lines.append), lines

    def test_it_counts_and_deletes_nothing_until_the_contract_turns_it_on(self):
        database = Database()
        summary, lines = self.clean(database, delete=False)
        self.assertEqual((summary["deletable"], summary["deleted"]), (30, 0))
        self.assertEqual(database.named(event_log_cleanup.DELETE), [])
        self.assertFalse([sql for sql, _ in database.sent if not sql.startswith("SELECT")])
        self.assertEqual({line["kind"] for line in lines if line["event_log_cleanup"] == "kind"},
                         {"ENGINE_EVENT", "ASSET_MATERIALIZATION"})

    def test_it_deletes_by_ranges_of_ids_that_meet_and_vacuums(self):
        database = Database()
        summary, _ = self.clean(database, delete=True, ids_per_statement=20000)
        self.assertEqual(summary["deleted"], 30)
        self.assertEqual([(each["after_id"], each["through_id"]) for each in database.named(event_log_cleanup.DELETE)],
                         [(0, 20000), (20000, 40000), (40000, 45000)])
        self.assertEqual(len(database.named("VACUUM (ANALYZE) event_logs")), 1)

    def test_a_kind_that_stays_and_lost_a_row_fails_the_run(self):
        with self.assertRaisesRegex(RuntimeError, "ASSET_MATERIALIZATION"):
            self.clean(Database(lost=1), delete=True)

    def test_each_kind_goes_after_its_days_in_utc(self):
        given = event_log_cleanup.bounds(SETTINGS, NOW.astimezone(datetime.timezone(datetime.timedelta(hours=9))))
        self.assertEqual(given["events_before"], datetime.datetime(2027, 1, 1, 3))
        self.assertEqual(given["debug_before"], datetime.datetime(2027, 1, 24, 3))
        self.assertEqual(given["info_before"], given["warning_before"])

    def test_only_a_finished_run_s_rows_go(self):
        for sql in (event_log_cleanup.COUNT, event_log_cleanup.DELETE):
            self.assertIn("r.status = ANY(:finished)", sql)
        self.assertEqual(set(event_log_cleanup.FINISHED), {"SUCCESS", "FAILURE", "CANCELED"})


@unittest.skipIf(dagster is None, "needs dagster")
class TheDefinitions(unittest.TestCase):
    def test_the_job_launch_run_names_has_run_tags_and_the_sensor_starts_while_the_lanes_are_paused(self):
        platform = json.loads(json.dumps(PLATFORM))
        platform["dagster"]["automation"]["paused"] = True
        defs = event_log_cleanup.definitions(platform)
        [job], [sensor] = defs.jobs, defs.sensors
        self.assertEqual(job.name, "event_log_cleanup_job")
        self.assertEqual(sensor.run_tags, event_log_cleanup.run_tags(platform))
        self.assertEqual(sensor.default_status, dagster.DefaultSensorStatus.RUNNING)
