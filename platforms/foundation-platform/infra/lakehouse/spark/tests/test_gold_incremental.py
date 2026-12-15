"""The incremental panel Gold's decisions without Spark (root ADR-0180).

The planner's choice between merging the changed PNUs and the full rebuild, the producer's
change-fraction refusal, the sample bound, the MERGE statement, and the producers' declared build
columns. The Spark proof that a merge equals the full rebuild is test_gold_incremental_iceberg.py.
Snapshot ids are synthetic.
"""
import json
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "jobs"))
import pyspark_import_stub  # noqa: F401,E402  Import-only PySpark stub.
import gold_incremental as incremental  # noqa: E402
import gold_rebuild as rebuild  # noqa: E402
import building_panel_silver_to_gold as building  # noqa: E402
import parcel_panel_silver_to_gold as parcel  # noqa: E402
from building_link_evidence import evidence_policy  # noqa: E402
from platform_contracts import column_names, load_lakehouse_contract  # noqa: E402

INCREMENTAL = {"max_changed_key_fraction": 0.3, "parity_sample_keys": 10, "reason": "fixture"}
ENTRY = {"producer": "fixture", "producer_arguments": [], "max_row_loss_fraction": 0.01,
         "incremental": INCREMENTAL}
INPUTS = (("silver.a", "silver.b"), {}, "silver.a")


def snap(snapshot_id, parent, operation="append", added=1, **summary):
    return {"snapshot_id": snapshot_id, "parent_id": parent, "committed_at": "2026-01-01T00:00:00Z",
            "operation": operation, "summary": {"added-records": str(added), **summary}}


def gold(*extra, pins=None):
    pins = {"silver.a": "11", "silver.b": "21"} if pins is None else pins
    built = snap("90", None, "overwrite", 10, **{"total-records": "1000",
                                                 rebuild.SOURCE_SNAPSHOTS_PROPERTY: json.dumps(pins)})
    snapshots = [built, *extra]
    return {"head": snapshots[-1]["snapshot_id"], "snapshots": snapshots, "row_count": 1000}


def silver(a=("11", "12"), b=("21",)):
    def table(ids):
        snapshots = [snap(i, ids[n - 1] if n else None) for n, i in enumerate(ids)]
        return {"head": ids[-1], "snapshots": snapshots}
    return {"silver.a": table(a), "silver.b": table(b)}


class PlanMode(unittest.TestCase):
    def plan(self, gold_state, silver_state, **options):
        return rebuild.plan("gold.x", options.pop("entry", ENTRY), INPUTS, gold_state, silver_state, **options)

    def test_a_changed_input_whose_pin_is_kept_merges_from_the_recorded_pins(self):
        decision = self.plan(gold(), silver())
        self.assertEqual((decision["action"], decision["mode"]), ("rebuild", "incremental"), decision)
        self.assertEqual(decision["previous_source_snapshots"], {"silver.a": "11", "silver.b": "21"})
        self.assertEqual(decision["source_snapshots"], {"silver.a": "12", "silver.b": "21"})
        self.assertEqual((decision["max_changed_key_fraction"], decision["parity_sample_keys"]), (0.3, 10))

    def test_nothing_changed_has_no_mode(self):
        decision = self.plan(gold(), silver(a=("11",)))
        self.assertEqual((decision["action"], decision["mode"]), ("nothing_to_do", "none"))

    def test_each_fallback_is_full_with_its_reason(self):
        cases = {
            "declares no incremental": dict(entry={k: v for k, v in ENTRY.items() if k != "incremental"}),
            "unconditional": dict(unconditional="operator"),
            "no longer kept": dict(silver_state=silver(a=("12",))),  # the pin expired
            "does not map a change there to PNUs": dict(whole_table_inputs=("silver.a",)),
            "not a producer commit": dict(gold_state=gold(snap("91", "90", "overwrite"))),  # a backfill
        }
        for needle, options in cases.items():
            with self.subTest(needle):
                decision = self.plan(options.pop("gold_state", gold()), options.pop("silver_state", silver()),
                                     **options)
                self.assertEqual((decision["action"], decision["mode"]), ("rebuild", "full"), decision)
                self.assertIn(needle, "; ".join(decision["mode_reasons"]))
                self.assertIsNone(decision["previous_source_snapshots"])

    def test_the_full_rebuild_is_chosen_when_finding_the_change_reads_more_rows(self):
        # Root ADR-0326, the 2026-10-28 building panel: whole releases of the large input are read
        # twice to find the change; the full rebuild reads each input once.
        def table(*snapshots):
            return {"head": snapshots[-1]["snapshot_id"], "snapshots": list(snapshots)}
        small = table(snap("21", None, **{"total-records": "100"}))
        overwritten = table(snap("11", None, "overwrite", 1000, **{"total-records": "1000"}),
                            snap("12", "11", "overwrite", 1000, **{"total-records": "1000"}))
        decision = self.plan(gold(), {"silver.a": overwritten, "silver.b": small})
        self.assertEqual(decision["mode"], "full", decision)
        self.assertIn("finding the change reads 2000 rows of ['silver.a'], more than the 1100 rows",
                      decision["mode_reasons"][0])
        # Appends are read as their added rows (root ADR-0189): 50 rows, the merge.
        appended = table(snap("11", None, "append", 1000, **{"total-records": "1000"}),
                         snap("12", "11", "append", 50, **{"total-records": "1050"}))
        self.assertEqual(self.plan(gold(), {"silver.a": appended, "silver.b": small})["mode"], "incremental")
        # A compaction between breaks the append span, as it does for the producer.
        compacted = table(*appended["snapshots"], snap("13", "12", "replace", 1050, **{"total-records": "1050"}))
        self.assertEqual(self.plan(gold(), {"silver.a": compacted, "silver.b": small})["mode"], "full")
        # A count the history does not record decides nothing.
        unrecorded = table(snap("11", None, "overwrite", 1000), snap("12", "11", "overwrite", 1000))
        self.assertEqual(self.plan(gold(), {"silver.a": unrecorded, "silver.b": small})["mode"], "incremental")

    def test_a_compaction_after_the_build_still_merges(self):
        decision = self.plan(gold(snap("91", "90", "replace", 5)), silver())
        self.assertEqual(decision["mode"], "incremental", decision["mode_reasons"])

    def test_a_merge_commit_is_the_next_plans_starting_point(self):
        merged = snap("91", "90", "overwrite", 3, **{rebuild.SOURCE_SNAPSHOTS_PROPERTY: json.dumps(
            {"silver.a": "12", "silver.b": "21"})})
        decision = self.plan(gold(merged), silver(a=("11", "12", "13")))
        self.assertEqual(decision["previous_source_snapshots"], {"silver.a": "12", "silver.b": "21"})

    def test_incremental_is_declared_wherever_a_rebuild_can_merge(self):
        contract = rebuild.load_contract()
        for name, table in contract["tables"].items():
            # Root ADR-0312 §2: every table merges only its changed PNUs, a kind with its own producer
            # (the 규제 구역 kind; the 공매 one left Spark, W146) by its own key map, unless the contract says
            # why it rebuilds whole.
            self.assertNotEqual("incremental" in table, bool(table.get("full_reason")), name)
        self.assertIn("incremental", contract["tables"]["gold.parcel_regulation_zones"])
        broken = json.loads(rebuild.CONTRACT_PATH.read_text(encoding="utf-8"))
        broken["tables"]["gold.building_panel"]["incremental"]["max_changed_key_fraction"] = 0
        path = Path(self.id().replace(".", "_") + ".json")
        try:
            path.write_text(json.dumps(broken), encoding="utf-8")
            with self.assertRaisesRegex(rebuild.PlanError, "max_changed_key_fraction"):
                rebuild.load_contract(path)
        finally:
            path.unlink(missing_ok=True)


class ProducerDecisions(unittest.TestCase):
    def test_changed_inputs_are_the_moved_pins_and_a_new_input_refuses(self):
        self.assertEqual(incremental.changed_inputs({"a": "1", "b": "2"}, {"a": "1", "b": "3"}), ["b"])
        with self.assertRaisesRegex(incremental.IncrementalRefusal, "not built from"):
            incremental.changed_inputs({"a": "1"}, {"a": "1", "b": "3"})

    def test_the_change_fraction_bound(self):
        self.assertIsNone(incremental.change_fraction_verdict(30, 100, 0.3))
        self.assertIn("max_changed_key_fraction", incremental.change_fraction_verdict(31, 100, 0.3))
        self.assertIn("empty", incremental.change_fraction_verdict(0, 0, 0.3))
        with self.assertRaises(ValueError):
            incremental.change_fraction_verdict(1, 100, 0)

    def test_the_sample_bound_takes_about_the_asked_share(self):
        self.assertEqual(incremental.sample_threshold(0, 100), 0)
        self.assertEqual(incremental.sample_threshold(100, 100), incremental.HASH_SPACE)
        self.assertEqual(incremental.sample_threshold(20_000, 5_950_000),
                         -(-incremental.HASH_SPACE * 20_000 // 5_950_000))

    def test_the_merge_deletes_inserts_and_updates_only_a_changed_digest(self):
        sql = incremental.merge_sql("`c`.`gold`.`t`", ["pnu", "body", "row_digest"])
        self.assertIn(f"WHEN MATCHED AND s.`{incremental.DELETE_FLAG}` THEN DELETE", sql)
        self.assertIn("NOT (t.`row_digest` <=> s.`row_digest`)", sql)
        self.assertIn(f"WHEN NOT MATCHED AND NOT s.`{incremental.DELETE_FLAG}` THEN INSERT", sql)
        self.assertNotIn(incremental.DELETE_FLAG, sql.split("INSERT", 1)[1].split("VALUES")[0])

    def test_the_merge_matches_a_row_by_its_whole_key(self):
        sql = incremental.merge_sql("`c`.`gold`.`t`", ["pnu", "building_id", "body"], ("pnu", "building_id"))
        self.assertIn("ON t.`pnu` = s.`pnu` AND t.`building_id` = s.`building_id` WHEN", sql)

    def test_an_input_is_appended_only_when_every_snapshot_since_the_pin_appends(self):
        chain = {11: (None, "append"), 12: (11, "append"), 13: (12, "append"), 14: (13, "overwrite"),
                 15: (14, "append"), 21: (11, "delete")}
        self.assertTrue(incremental.appended_span(chain, 11, 13))
        self.assertTrue(incremental.appended_span(chain, 12, 12))
        self.assertFalse(incremental.appended_span(chain, 11, 15), "an overwrite in between")
        self.assertFalse(incremental.appended_span(chain, 11, 21), "a delete")
        self.assertFalse(incremental.appended_span(chain, 12, 21), "another lineage")
        self.assertFalse(incremental.appended_span(chain, 10, 13), "the pin expired")
        self.assertFalse(incremental.appended_span({1: (2, "append"), 2: (1, "append")}, 3, 1), "a cycle")

    def test_the_build_tag_names_the_commit_that_records_the_pins(self):
        """Root ADR-0338: a compaction may land on top of the producer's commit before it is tagged;
        the tag still goes on the commit the planner plans from."""
        pins = {rebuild.SOURCE_SNAPSHOTS_PROPERTY: "{}"}
        chain = {1: (None, pins), 2: (1, pins), 3: (2, {}), 9: (1, {})}
        self.assertEqual(incremental.build_snapshot(chain, 3), 2)
        self.assertEqual(incremental.build_snapshot(chain, 2), 2)
        with self.assertRaises(ValueError):
            incremental.build_snapshot({1: (None, {})}, 1)

    def test_stages_remove_a_dead_runs_directories_and_nothing_else(self):
        with tempfile.TemporaryDirectory() as local:
            dead = Path(local) / f"{incremental.STAGES_PREFIX}dead"
            (dead / "built").mkdir(parents=True)
            (dead / "built" / "part-0.parquet").write_bytes(b"x")
            other = Path(local) / "blockmgr-kept"
            other.mkdir()
            spark = SimpleNamespace(conf=SimpleNamespace(get=lambda key, default: f"{local},/elsewhere", set=lambda key, value: None))
            stages = incremental.Stages(spark)
            self.assertFalse(dead.exists())
            self.assertTrue(other.exists())
            self.assertEqual(stages.root.parent, Path(local))

    def test_a_plan_killed_by_its_timeout_resumes_from_the_stages_it_finished(self):
        """Root ADR-0438: 2026-11-05..06 the parcel panel's merge spent 4,541 s finding its PNUs and
        2,409 s restricting its inputs before its 160 min unit timed out; every run of the same pins
        began again from nothing."""
        written = []

        class Frame:
            def __init__(self, name):
                self.write = SimpleNamespace(mode=lambda mode: SimpleNamespace(
                    parquet=lambda path: (written.append((name, mode)),
                                          Path(path.removeprefix("file://")).mkdir(parents=True, exist_ok=True))))

        with tempfile.TemporaryDirectory() as local:
            spark = SimpleNamespace(conf=SimpleNamespace(get=lambda key, default: local, set=lambda key, value: None),
                                    read=SimpleNamespace(parquet=lambda path: path))
            key = incremental.plan_key("gold.t", {"silver.a": "12"}, {"silver.a": "11"}, "code-1", 0.3, 10)
            self.assertEqual(key, incremental.plan_key("gold.t", {"silver.a": "12"}, {"silver.a": "11"}, "code-1",
                                                       0.3, 10))
            self.assertNotEqual(key, incremental.plan_key("gold.t", {"silver.a": "13"}, {"silver.a": "11"},
                                                          "code-1", 0.3, 10), "new pins are a new plan")
            self.assertNotEqual(key, incremental.plan_key("gold.t", {"silver.a": "12"}, {"silver.a": "11"},
                                                          "code-2", 0.3, 10), "new code is a new plan")
            self.assertTrue(key.startswith("t."), key)
            other = Path(local) / f"{incremental.RESUMABLE_PREFIX}t.other"
            other.mkdir()
            # Root ADR-0440: the hourly panel job and the kinds job run between two runs of a killed table.
            other_table = Path(local) / f"{incremental.RESUMABLE_PREFIX}u.killed"
            other_table.mkdir()
            first = incremental.Stages(spark, key)
            self.assertFalse(other.exists(), "another plan of the table is a dead run's")
            self.assertTrue(other_table.exists(), "another table's plan waits for that table's next run")
            first.materialize("affected", Frame("affected"))
            (first.root / "affected" / "_SUCCESS").touch()
            first.materialize("input-0", Frame("input-0"))  # killed before Spark committed it
            # The next run of the same plan: the finished stage is read back, the unfinished one written again.
            again = incremental.Stages(spark, key)
            self.assertEqual(again.root, first.root)
            again.materialize("affected", Frame("affected"))
            again.materialize("input-0", Frame("input-0"))
            self.assertEqual(written, [("affected", "overwrite"), ("input-0", "overwrite"), ("input-0", "overwrite")])
            # A refused plan keeps only its reason: its next run falls back to the full rebuild at once.
            self.assertIsNone(again.refusal())
            again.refuse("parity sample: 1 of 20258 PNUs")
            self.assertEqual(sorted(p.name for p in again.root.iterdir()), [incremental.REFUSED_MARKER])
            self.assertEqual(incremental.Stages(spark, key).refusal(), "parity sample: 1 of 20258 PNUs")
            # An ordinary run's stages never resume and leave a plan's stages alone.
            incremental.Stages(spark)
            self.assertTrue(again.root.exists())
            self.assertIsNone(incremental.Stages(spark).refusal())

    def test_a_plan_records_its_pins_for_the_next_run_and_keeps_them_through_a_refusal(self):
        """Root ADR-0447: the planner pins a table's next run to its unfinished plan's pins."""
        with tempfile.TemporaryDirectory() as local:
            spark = SimpleNamespace(conf=SimpleNamespace(get=lambda key, default: local, set=lambda key, value: None))
            self.assertIsNone(incremental.plan_in_progress(spark, "gold.t"))
            pins = {"silver.a": "12", "silver.b": "21"}
            key = incremental.plan_key("gold.t", pins, {"silver.a": "11"}, "code-1", 0.3, 10)
            incremental.record_plan_pins(spark, key, pins)
            stages = incremental.Stages(spark, key)
            self.assertEqual(incremental.plan_in_progress(spark, "`r2`.`gold`.`t`"), pins)
            self.assertIsNone(incremental.plan_in_progress(spark, "gold.u"), "another table's plan")
            # The whole build after a refused merge shares the plan, so its pins stay.
            stages.refuse("parity sample: 1 of 20258 PNUs")
            self.assertEqual(incremental.plan_in_progress(spark, "gold.t"), pins)
            # A committed or gate-refused build removes the plan: the next run plans from the heads.
            stages.remove()
            self.assertIsNone(incremental.plan_in_progress(spark, "gold.t"))

    def test_incremental_arguments_are_refused_where_a_merge_cannot_follow(self):
        path = Path(self.id().replace(".", "_") + ".json")
        path.write_text(json.dumps({building.TITLE_SOURCE: "11"}), encoding="utf-8")
        self.addCleanup(path.unlink)
        base = dict(incremental_from_snapshots=str(path), input_mode="iceberg", write_mode="iceberg",
                    iceberg_write_mode="overwrite", region_prefix=None, pnu_prefix=None,
                    max_changed_key_fraction=0.3, parity_sample_keys=0)
        self.assertEqual(incremental.validate_arguments(SimpleNamespace(**base), building.ALL_SOURCES),
                         {building.TITLE_SOURCE: "11"})
        self.assertIsNone(incremental.validate_arguments(
            SimpleNamespace(**{**base, "incremental_from_snapshots": None}), building.ALL_SOURCES))
        for change, needle in (({"region_prefix": "11"}, "region"), ({"write_mode": "parquet"}, "Iceberg"),
                               ({"max_changed_key_fraction": None}, "fraction"),
                               ({"iceberg_write_mode": "append"}, "overwrite")):
            with self.subTest(change), self.assertRaisesRegex(ValueError, needle):
                incremental.validate_arguments(SimpleNamespace(**{**base, **change}), building.ALL_SOURCES)
        with self.assertRaisesRegex(ValueError, "does not read"):
            incremental.validate_arguments(SimpleNamespace(**base), parcel.ALL_SOURCES)


class BuildColumns(unittest.TestCase):
    def test_every_input_declares_contract_columns_and_no_lineage_column(self):
        lineage = {"source_snapshot_id", "source_record_id", "ingested_at_utc", "bronze_object_key",
                   "source_line_number", "valid_from_utc", "valid_to_utc", "row_checksum_sha256"}
        for job in (building, parcel):
            # The parcel panel's lineage section also reads its optional lineage input.
            optional = {parcel.LINEAGE_SOURCE} if job is parcel else set()
            self.assertEqual(set(job.BUILD_COLUMNS), set(job.ALL_SOURCES) | optional, job.JOB_NAME)
            for name, columns in job.BUILD_COLUMNS.items():
                with self.subTest(job=job.JOB_NAME, input=name):
                    self.assertLessEqual(set(columns), set(column_names(load_lakehouse_contract(name))))
                    self.assertFalse(set(columns) & lineage, "a lineage column would make every release a change")

    def test_the_unit_evidence_columns_are_declared(self):
        # verified_building_links fills a missing evidence column with NULL instead of failing.
        self.assertLessEqual(set(evidence_policy()["columns"]), set(building.BUILD_COLUMNS[building.UNIT_SOURCE]))

    def test_no_input_rebuilds_whole(self):
        # Root ADR-0273: the zone code table, the code change table and the lineage are mapped to
        # PNUs (`affected_pnus`), so a change to one merges instead of rebuilding the country.
        self.assertEqual(parcel.WHOLE_TABLE_INPUTS, ())
        self.assertEqual(rebuild.producer_whole_table_inputs(parcel), ())
        self.assertEqual(rebuild.producer_whole_table_inputs(building), ())

    def test_a_code_reaches_the_pnus_its_level_fixes(self):
        self.assertEqual({level: parcel.code_change_views.code_prefix(code) for level, code in (
            ("sido", "9900000000"), ("sigungu", "9999900000"), ("eupmyeondong", "9999900100"),
            ("ri", "9999900101"))}, {"sido": "99", "sigungu": "99999", "eupmyeondong": "99999001",
                                     "ri": "9999900101"})


class UndeclaredFull(unittest.TestCase):
    """Root ADR-0312 §2: a rebuild is partial unless the contract says why not. 2026-10-24..28 the
    공매 kind declared no incremental and rebuilt whole every run (230 -> 511 s for 4.6K rows)."""

    def load(self, change):
        raw = json.loads(rebuild.CONTRACT_PATH.read_text(encoding="utf-8"))
        change(raw)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "c.json"
            path.write_text(json.dumps(raw), encoding="utf-8")
            return rebuild.load_contract(path)

    def test_a_table_with_neither_incremental_nor_a_full_reason_is_refused(self):
        with self.assertRaisesRegex(rebuild.PlanError, "incremental or full_reason"):
            self.load(lambda raw: raw["tables"]["gold.parcel_panel"].pop("incremental"))
        with self.assertRaisesRegex(rebuild.PlanError, "incremental or full_reason"):
            self.load(lambda raw: raw["kind_tables"].pop("incremental"))

    def test_a_table_with_both_is_refused(self):
        with self.assertRaisesRegex(rebuild.PlanError, "incremental or full_reason"):
            self.load(lambda raw: raw["tables"]["gold.parcel_panel"].update(full_reason="fixture"))

    def test_a_declared_full_rebuilds_whole_with_its_reason(self):
        def full(raw):
            raw["tables"]["gold.parcel_panel"].pop("incremental")
            raw["tables"]["gold.parcel_panel"]["full_reason"] = "fixture: whole on purpose"
            raw["kind_tables"]["overrides"].setdefault("parcel-regulation-zones", {})["full_reason"] = "fixture: kind whole"
        tables = self.load(full)["tables"]
        self.assertNotIn("incremental", tables["gold.parcel_regulation_zones"])
        entry = {**ENTRY, "full_reason": "fixture: whole on purpose"}
        entry.pop("incremental")
        decision = rebuild.plan("gold.x", entry, INPUTS, gold(), silver())
        self.assertEqual(decision["mode"], "full")
        self.assertIn("fixture: whole on purpose", decision["mode_reasons"][0])


class RecordedSteps(unittest.TestCase):
    """Root ADR-0312 §1: the bake's delta reads the PNUs each Gold commit recorded when every step
    from the served snapshot to the new one has a record; any other step sends it to the full join."""

    SNAPSHOTS = [{"snapshot_id": "1", "parent_id": None, "operation": "overwrite"},
                 {"snapshot_id": "2", "parent_id": "1", "operation": "overwrite"},   # a merge
                 {"snapshot_id": "3", "parent_id": "2", "operation": "replace"},     # a compaction
                 {"snapshot_id": "4", "parent_id": "3", "operation": "append"},      # an empty merge
                 {"snapshot_id": "5", "parent_id": "4", "operation": "overwrite"}]   # a full rebuild

    def test_recorded_merges_and_compactions_between_two_snapshots_are_walked(self):
        self.assertEqual(incremental.recorded_steps(self.SNAPSHOTS, {"2", "4"}, "1", "4"), ["2", "4"])
        self.assertEqual(incremental.recorded_steps(self.SNAPSHOTS, {"2", "4"}, "2", "4"), ["4"])

    def test_an_unrecorded_step_falls_back_to_the_join(self):
        self.assertIsNone(incremental.recorded_steps(self.SNAPSHOTS, {"2", "4"}, "1", "5"), "a full rebuild")
        self.assertIsNone(incremental.recorded_steps(self.SNAPSHOTS, {"4"}, "1", "4"), "a merge whose record failed")
        self.assertIsNone(incremental.recorded_steps(self.SNAPSHOTS, {"2", "4"}, "9", "4"), "an expired baseline")

    def test_the_record_sits_beside_its_gold_table(self):
        self.assertEqual(incremental.changes_table("`r2`.`gold`.`parcel_panel`"), "`r2`.`gold`.`parcel_panel__changes`")
        self.assertEqual(incremental.changes_table("`r2`.gold.parcel_panel"), "`r2`.gold.parcel_panel__changes")


class KeysChanged(unittest.TestCase):
    """The merge commit's `foundation.keys-changed` (root ADR-0314 §4): what it inserted, updated or
    deleted, not what it recomputed and found equal."""

    def test_recomputed_but_equal_pnus_are_not_changes(self):
        counts = {"affected_pnus": 10, "parity_sample_pnus": 4, "inserted_pnus": 2, "updated_pnus": 3,
                  "deleted_pnus": 1, "unchanged_recomputed_pnus": 4}
        self.assertEqual(incremental.keys_changed(counts), 6)
        self.assertEqual(incremental.KEYS_CHANGED_PROPERTY, "foundation.keys-changed")


class RowLevelMode(unittest.TestCase):
    """Root ADR-0344: the contract says how a merge writes, and the table is brought to it before the MERGE."""

    class Spark:
        def __init__(self, live):
            self.live, self.statements = live, []

        def sql(self, statement):
            self.statements.append(statement)
            rows = list(self.live.items()) if statement.startswith("SHOW TBLPROPERTIES") else []
            return SimpleNamespace(collect=lambda: rows)

    def test_the_contract_merges_on_read_and_names_no_other_mode(self):
        self.assertEqual(incremental.contract_row_level_mode(), "merge-on-read")
        for contract in ({}, {"merge": {"mode": "merge-on-write"}}):
            with self.assertRaises(ValueError):
                incremental.row_level_mode(contract)

    def test_only_the_properties_that_differ_are_set_and_a_table_already_there_is_left_alone(self):
        spark = self.Spark({"write.merge.mode": "merge-on-read", "write.delete.mode": "copy-on-write"})
        self.assertTrue(incremental.apply_row_level_mode(spark, "g.t", "merge-on-read"))
        self.assertEqual(spark.statements[-1], "ALTER TABLE g.t SET TBLPROPERTIES "
                                               "('write.update.mode' = 'merge-on-read', 'write.delete.mode' = 'merge-on-read')")
        settled = self.Spark({name: "merge-on-read" for name in incremental.ROW_LEVEL_MODE_PROPERTIES})
        self.assertFalse(incremental.apply_row_level_mode(settled, "g.t", "merge-on-read"))
        self.assertEqual(len(settled.statements), 1)



class CommitCallers(unittest.TestCase):
    def test_every_producer_passes_what_commit_requires(self):
        # 2026-11-04 #817 made contract_table required; nine producers' fakes hid it, and every one of
        # their Gold builds crashed at commit after the build (2026-11-09 01:40Z: parcel-regulation-zones
        # after 8,856 s, all 17 시도 built).
        import ast
        import inspect

        required = {name for name, parameter in inspect.signature(incremental.Outcome.commit).parameters.items()
                    if parameter.kind is parameter.KEYWORD_ONLY and parameter.default is parameter.empty}
        jobs = Path(incremental.__file__).parent
        callers = 0
        for path in sorted(jobs.glob("*.py")):
            for node in ast.walk(ast.parse(path.read_text(encoding="utf-8"))):
                if (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == "commit"
                        and isinstance(node.func.value, ast.Name) and node.func.value.id == "outcome"):
                    callers += 1
                    with self.subTest(path=path.name, line=node.lineno):
                        self.assertLessEqual(required, {keyword.arg for keyword in node.keywords})
        # Only that the walk found the callers: each takeover deletes a Spark producer (root ADR-0564
        # §6-4), so a count floor fails the next takeover, as #1680 and #1675 brought it to 10.
        self.assertGreater(callers, 0)


if __name__ == "__main__":
    unittest.main()
