"""공매 (Onbid) by-PNU kind: which PNU each sale is served under (root ADR-0287).

Synthetic PNUs (prefix 99999) and made-up management numbers. Pins: a round takes the PNU of its
current item row (the contract's `current_rows`: newest per key by source_snapshot_id), and a round
whose current row is a removal marker is dropped; a sale on a retired PNU follows the lineage to
every current successor, in addition to the successor's own sales; a retired PNU no path leaves
keeps its sale, flagged; a sale is never dropped. The served document (ADR-0287 §7) holds only the
rounds open as of the build, soonest-closing first, cut at the document ceiling, with codes as codes
and names only from Onbid's own code reference.

The Gold build itself (`gold_rows`, `affected_pnus`, the merge parity) runs on AWS since B5 of the Basin move
(root ADR-0635 addendum, W136): gold.parcel_public_auction is a table of row versions, and its tests left with
the job (onbid_kind_stage.rs holds the twin's). What stays here is what the court auction and real transaction
jobs share: the placement, the documents and the parcels read.
"""

import os
import sys
import unittest
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "jobs"))

import onbid_public_auction_silver_to_gold as job  # noqa: E402
import place_id_join  # noqa: E402

DONG = "9999910100"


def pnu(main):
    return f"{DONG}1{main:04d}0000"


CURRENT, RETIRED, SPLIT_A, SPLIT_B, STRANDED = pnu(1), pnu(2), pnu(3), pnu(4), pnu(5)
ITEM_SCHEMA = "cltr_mng_no string, pbct_cdtn_no long, pnu string, row_state string, source_snapshot_id string"


class InputsTest(unittest.TestCase):
    def test_the_rebuild_reads_its_own_silver_and_carries_lineage_optionally(self):
        required, optional, anchor, whole = job.lane_inputs("parcel-public-auction")
        self.assertEqual(anchor, job.PARCEL_SOURCE)
        # Root ADR-0340 §7: the item and announcement blocks read their own Silver, each whole and
        # required (the Silver load creates every Onbid table, empty or not).
        # Root ADR-0383: the code change table is read so every round follows a code change; it is
        # mapped to the rounds under the codes it reaches, not read whole.
        self.assertEqual(set(required), {job.PARCEL_SOURCE, job.ITEM_SOURCE, job.CODE_CHANGE_SOURCE, *job.DOCUMENT_SOURCES,
                                         *place_id_join.INPUTS})
        self.assertEqual(optional, {job.LINEAGE_SOURCE: "--no-carry-lineage", job.PHOTO_SOURCE: "--no-photos"})
        self.assertEqual(set(whole), {job.ITEM_SOURCE, job.PHOTO_SOURCE, *job.DOCUMENT_SOURCES})

    def test_declared_sources_names_every_pinned_input_so_the_harness_pins_match(self):
        required, optional, _anchor, _whole = job.lane_inputs("parcel-public-auction")
        # The rebuild harness pins the required inputs plus every present optional (from lane_inputs);
        # the producer must declare exactly that set or load_source_snapshot_pins refuses the run
        # ("must name every Silver source exactly once"). 2026-10-27: photos were pinned but the
        # producer omitted the photo source, crashing gold_public_auction_rebuild with v1 gold kept.
        self.assertEqual(set(job.declared_sources("parcel-public-auction", carry_lineage=True, photos=True)),
                         set(required) | set(optional))
        self.assertNotIn(job.PHOTO_SOURCE, job.declared_sources("parcel-public-auction", carry_lineage=True, photos=False))
        self.assertNotIn(job.LINEAGE_SOURCE, job.declared_sources("parcel-public-auction", carry_lineage=False, photos=True))

    def test_the_kind_line_names_this_producer(self):
        import by_pnu_kinds

        kind = by_pnu_kinds.kind("parcel-public-auction")
        self.assertEqual((kind.producer, kind.section, kind.columns), (job.JOB_NAME, "public_auction", ("public_auction_json",)))

    def test_parse_args_accepts_the_section_coverage_flags_the_harness_passes(self):
        # The gold-rebuild harness passes --section-coverage-* to every kind producer whose contract
        # entry sets section_coverage (root ADR-0272). This own-producer must accept them like the
        # panel/by_pnu_kind producers, or the scheduled rebuild dies on "unrecognized arguments"
        # (2026-10-21: it did, once the 공매 kind's entry gained section_coverage). It accepts but does
        # not enforce them: a 시도's open-auction count swings daily and legitimately reaches zero, so
        # main() holds this kind to the row-loss floor, not a per-region gate (root ADR-0292).
        args = job.parse_args([
            "--lane", "parcel-public-auction", "--iceberg-snapshot-id", "1",
            "--source-snapshots-path", "/x", "--validate-only",
            "--section-coverage-snapshot", "123", "--max-section-coverage-drop", "0.05",
            "--section-coverage-min-pnus", "1000"])
        self.assertEqual(args.section_coverage_snapshot, "123")
        self.assertEqual((args.max_section_coverage_drop, args.section_coverage_min_pnus), (0.05, 1000))

    def test_the_parcel_universe_is_the_served_edition_not_all_editions(self):
        # silver.parcel_boundary holds several cadastral editions side by side; the panel, map and
        # catalog are built from the ONE served edition (root ADR-0148). This own-producer kind is
        # served on the parcel lane, so it must read the SAME served edition — never every edition's
        # current rows. Reading all editions (the generic read_source) attached sales to parcels a
        # newer, unpromoted edition holds but the served map does not: 2026-10-21 it placed 632 PNUs
        # of editions 202609/202610 under the served 202606 set, which the by-PNU serving gate refused.
        src = Path(job.__file__).read_text(encoding="utf-8")
        self.assertRegex(
            src, r'read_served_parcels\([^)]*\)\.select\("pnu"\)',
            "공매 parcel universe must come from panel.read_served_parcels (the served edition)")
        self.assertNotRegex(
            src, r'read_source\([^)]*PARCEL_SOURCE[^)]*\)\.select\("pnu"\)',
            "공매 must not build its parcel universe from the all-editions read_source")


@unittest.skipUnless(os.environ.get("RUN_SPARK_TESTS") == "1", "requires the pinned Spark runtime")
class PlacementSparkTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from pyspark.sql import SparkSession

        cls.spark = SparkSession.builder.master("local[2]").appName("onbid-public-auction").getOrCreate()

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()

    def items(self):
        # source_snapshot_id orders the versions; the highest is current (root ADR-0267).
        return self.spark.createDataFrame([
            ("X-1", 1, None, None, "snap-1"),            # an earlier version with no PNU...
            ("X-1", 1, CURRENT, None, "snap-2"),         # ...the current (newest) row carries the PNU
            ("X-2", 1, RETIRED, None, "snap-1"),         # current row on a parcel since re-lotted
            ("X-3", 1, STRANDED, None, "snap-1"),        # current row on a retired parcel no path leaves
            ("X-4", 1, None, None, "snap-1"),            # never had a PNU
            ("X-5", 1, STRANDED, None, "snap-1"),        # a closed round: its current row...
            ("X-5", 1, STRANDED, "removed", "snap-2"),   # ...is a removal marker, so it has no current row
        ], ITEM_SCHEMA)

    def test_a_round_takes_the_pnu_of_its_current_row(self):
        # Current-row semantics (root ADR-0267 current_rows): a round's PNU is the PNU of its current
        # item row — the newest per key by source_snapshot_id — with no scan back for an earlier row
        # that had one. Measured 2026-10-20 on production Silver (r2.silver.onbid_real_estate_item,
        # 79,246 items): 0 had a blank PNU on the current row while an earlier version had one, so no
        # attachable sale loses its PNU; pnu_null_share_guard catches any future source change.
        rows = {r.cltr_mng_no: r for r in job.rounds(self.items()).collect()}
        self.assertEqual(rows["X-1"].source_pnu, CURRENT)   # the newest version's PNU, not the older blank
        self.assertEqual(rows["X-2"].source_pnu, RETIRED)
        self.assertTrue(rows["X-1"].is_open)
        self.assertIsNone(rows["X-4"].source_pnu)           # never had a PNU: kept, unplaced
        self.assertNotIn("X-5", rows, "a round whose current row is a removal marker has no current row")

    def test_a_retired_pnu_follows_lineage_to_every_successor_and_a_stranded_one_is_flagged(self):
        current = self.spark.createDataFrame([(CURRENT,), (SPLIT_A,), (SPLIT_B,)], "pnu string")
        candidates = self.spark.createDataFrame([
            (SPLIT_A, RETIRED, 1, "origin:split:confirmed"), (SPLIT_B, RETIRED, 1, "origin:split:confirmed"),
            (CURRENT, RETIRED, 2, "lineage:confirmed")], "successor_pnu string, source_pnu string, hop int, path string")
        placed = job.placed(job.rounds(self.items()), current, candidates).collect()
        where = sorted((r.cltr_mng_no, r.pnu, r.attached_via) for r in placed)
        self.assertEqual(where, sorted([
            ("X-1", CURRENT, None),
            ("X-2", CURRENT, "lineage:confirmed"),          # in addition to CURRENT's own X-1
            ("X-2", SPLIT_A, "origin:split:confirmed"),
            ("X-2", SPLIT_B, "origin:split:confirmed"),
            ("X-3", STRANDED, job.LINEAGE_MISSING),         # no path: kept, flagged, never dropped
        ]))

    def test_a_sale_on_a_parcel_merged_into_a_current_one_is_added_to_it(self):
        # ADR-0287 §3: the carry never crosses a merge (one attribute, several originals); a sale is
        # added, so the merged land shows it, labelled; a link not yet in effect is not followed.
        current = self.spark.createDataFrame([(CURRENT,)], "pnu string")
        merges = self.spark.createDataFrame([
            (RETIRED, CURRENT, "official"), (STRANDED, CURRENT, "needs_review")],
            "predecessor_pnu string, successor_pnu string, grade string")
        where = {(r.cltr_mng_no, r.pnu, r.attached_via)
                 for r in job.placed(job.rounds(self.items()), current, None, merges).collect()}
        self.assertEqual(where, {("X-1", CURRENT, None), ("X-2", CURRENT, "merged:official"),
                                 ("X-3", STRANDED, job.LINEAGE_MISSING)})

    def test_without_lineage_every_retired_sale_is_kept_and_flagged(self):
        current = self.spark.createDataFrame([(CURRENT,)], "pnu string")
        placed = {(r.cltr_mng_no, r.pnu, r.attached_via) for r in job.placed(job.rounds(self.items()), current, None).collect()}
        self.assertEqual(placed, {("X-1", CURRENT, None), ("X-2", RETIRED, job.LINEAGE_MISSING),
                                  ("X-3", STRANDED, job.LINEAGE_MISSING)})

    def test_the_servable_gold_drops_a_stranded_sale_with_no_parcel_document(self):
        # Root ADR-0292: this kind is a section of the parcel panel's document, so a lineage_missing
        # sale — on a retired PNU the panel serves no document for — has nothing to attach to and is
        # never written to the servable Gold, though placed() still flags it (the counter and silver
        # keep it). Measured 2026-10-22 on production Gold: 593 of 5,617 rows were lineage_missing, so
        # the by-PNU serving gate 404'd 10.6% and refused the publish; servable() leaves 5,024 in panel.
        current = self.spark.createDataFrame([(CURRENT,)], "pnu string")
        placed = job.placed(job.rounds(self.items()), current, None)
        servable = {(r.cltr_mng_no, r.pnu, r.attached_via) for r in job.servable(placed).collect()}
        self.assertEqual(servable, {("X-1", CURRENT, None)})  # X-2, X-3 (lineage_missing) are gone



BUILD = datetime(2099, 1, 2, 0)
ROUND_SCHEMA = ", ".join(
    ["cltr_mng_no string", "pbct_cdtn_no long", "is_open boolean", "source_pnu string"]
    + [f"{name} {kind}" for name, kind in (
        ("onbid_cltr_no", "long"), ("onbid_pbanc_no", "long"), ("pbct_no", "long"), ("pbct_nsq", "string"),
        ("item_name", "string"), ("prpt_div_cd", "string"), ("pbct_stat_cd", "string"), ("dsps_mthod_cd", "string"),
        ("bid_mthod_cd", "string"), ("usg_lcls_ctgr_id", "string"), ("usg_mcls_ctgr_id", "string"),
        ("usg_scls_ctgr_id", "string"), ("appraisal_amount_krw", "long"), ("lowest_bid_price_krw", "long"),
        ("lowest_bid_price_raw", "string"), ("first_bid_price_krw", "long"), ("usbd_nft", "long"),
        ("bid_begins_at", "timestamp"), ("bid_ends_at", "timestamp"), ("land_area_m2", "double"),
        ("building_area_m2", "double"), ("share_item_yn", "string"), ("photos", job.PHOTO_STRUCT))])


def round_row(key, is_open, ends, pnu_value=CURRENT, usage="10000",
              photos=(("a" * 64, "photo", 0, None, "jpg", 100, None),)):
    return (key, 1, is_open, pnu_value, 1, 2, 3, "1", "synthetic item", "0007", "0001", "0001", "0001",
            usage, usage + "1", usage + "11", 100, 70, "70", 100, 0, datetime(2099, 1, 1), ends, 10.0, None, "N",
            list(photos))


@unittest.skipUnless(os.environ.get("RUN_SPARK_TESTS") == "1", "requires the pinned Spark runtime")
class DocumentSparkTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from pyspark.sql import SparkSession

        cls.spark = SparkSession.builder.master("local[2]").appName("onbid-public-auction-document").getOrCreate()

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()

    def rounds(self, rows):
        return self.spark.createDataFrame(rows, ROUND_SCHEMA)

    def test_only_rounds_open_with_a_close_time_ahead_are_served(self):
        rows = self.rounds([
            round_row("OPEN", True, datetime(2099, 1, 5)),
            round_row("CLOSED", False, datetime(2099, 1, 5)),        # removed from the list
            round_row("ENDED", True, datetime(2099, 1, 1)),          # still listed, but its close time passed
            round_row("NO-END", True, None),                         # the screen could never tell its end
        ])
        served = {r.cltr_mng_no for r in job.served_rounds(rows, BUILD).collect()}
        self.assertEqual(served, {"OPEN"})

    def test_usage_names_come_only_from_onbids_code_reference(self):
        rows = self.rounds([round_row("A", True, datetime(2099, 1, 5))])
        unnamed = job.with_usage_names(rows, None).first()
        self.assertIsNone(unnamed.usg_lcls_ctgr_name, "no reference loaded: a code without a name, never ours")
        codes = self.spark.createDataFrame([("10000", "synthetic-major"), ("100001", "synthetic-middle")], "code string, name string")
        named = job.with_usage_names(rows, codes).first()
        self.assertEqual((named.usg_lcls_ctgr_name, named.usg_mcls_ctgr_name, named.usg_scls_ctgr_name),
                         ("synthetic-major", "synthetic-middle", None))

    def test_a_document_lists_rounds_soonest_closing_first_with_codes_and_sources(self):
        import json
        from pyspark.sql import functions as F

        rows = job.with_usage_names(self.rounds([
            round_row("LATE", True, datetime(2099, 1, 9)), round_row("SOON", True, datetime(2099, 1, 3))]), None)
        placed = rows.withColumn("pnu", F.col("source_pnu")).withColumn("attached_via", F.lit(None).cast("string"))
        doc = job.document_rows(placed).first()
        body = json.loads(doc.public_auction_json)
        self.assertEqual([r["cltr_mng_no"] for r in body["rounds"]], ["SOON", "LATE"])
        self.assertEqual(body["rounds"][0]["prpt_div_cd"], "0007", "codes stay codes")
        self.assertIn("bid_ends_at", body["rounds"][0])
        self.assertEqual(body["source_datasets"], list(job.SOURCE_DATASETS))
        self.assertEqual((doc.round_count, doc.attached_via), (2, None))

    def test_a_document_carries_exactly_its_records_fields(self):
        # The bake serves the JSON as written; its paths are the record's (contracts/by-pnu-documents).
        import json
        import by_pnu_kinds
        from pyspark.sql import functions as F

        rows = job.with_usage_names(self.rounds([round_row("A", True, datetime(2099, 1, 5))]), None)
        placed = rows.withColumn("pnu", F.col("source_pnu")).withColumn("attached_via", F.lit(None).cast("string"))
        written = by_pnu_kinds.json_paths(json.loads(job.document_rows(placed).first().public_auction_json), "public_auction")
        recorded = {p for p in by_pnu_kinds.document_record("parcel_public_auction_by_pnu") if p.startswith("public_auction.")}
        # Without blocks (no item or announcement facts) a document writes a subset; the full
        # document's paths are held equal by the AWS twin's tests (onbid_kind_stage/tests.rs).
        self.assertLessEqual(written, recorded)
        self.assertIn("public_auction.rounds[].prpt_div_nm", written, "a round writes every field, null or not")

    def test_a_document_carries_a_round_s_media_in_array_order_with_all_fields(self):
        # document_rows serializes the round's photos array as given; photos_by_round is what orders it
        # (by kind then sequence, verified separately), so here the input is already in that order.
        import json
        from pyspark.sql import functions as F

        media = [("a" * 64, "appraisal", 0, "감정서", "pdf", 300, None),
                 ("b" * 64, "photo", 0, "front", "png", 100, ("e" * 64, "jpg", 9000)),
                 ("c" * 64, "photo", 1, None, "jpg", 200, None)]
        rows = job.with_usage_names(self.rounds([round_row("A", True, datetime(2099, 1, 5), photos=media)]), None)
        placed = rows.withColumn("pnu", F.col("source_pnu")).withColumn("attached_via", F.lit(None).cast("string"))
        photos = json.loads(job.document_rows(placed).first().public_auction_json)["rounds"][0]["photos"]
        self.assertEqual([(p["media_kind"], p["sequence"], p["sha256"][0]) for p in photos],
                         [("appraisal", 0, "a"), ("photo", 0, "b"), ("photo", 1, "c")], "array order preserved")
        self.assertEqual((photos[1]["media_format"], photos[1]["title"], photos[2]["size_bytes"]), ("png", "front", 200))
        self.assertEqual(photos[1]["original"], {"sha256": "e" * 64, "media_format": "jpg", "size_bytes": 9000})

    def test_a_round_without_media_carries_an_empty_array(self):
        import json
        from pyspark.sql import functions as F

        rows = job.with_usage_names(self.rounds([round_row("A", True, datetime(2099, 1, 5), photos=())]), None)
        placed = rows.withColumn("pnu", F.col("source_pnu")).withColumn("attached_via", F.lit(None).cast("string"))
        self.assertEqual(json.loads(job.document_rows(placed).first().public_auction_json)["rounds"][0]["photos"], [])

    def test_photos_by_item_groups_sorts_and_every_round_of_the_item_carries_them(self):
        photo_schema = ("cltr_mng_no string, pbct_cdtn_no long, sha256 string, media_kind string, "
                        "sequence int, title string, media_format string, size_bytes bigint")
        photo_rows = self.spark.createDataFrame([
            ("A", 1, "b" * 64, "photo", 1, None, "jpg", 10), ("A", 1, "a" * 64, "photo", 0, "f", "png", 20),
            ("B", 1, "c" * 64, "appraisal", 0, "g", "pdf", 30)], photo_schema)
        grouped = job.photos_by_item(photo_rows)
        by_item = {r.cltr_mng_no: [p.sha256[0] for p in r.photos] for r in grouped.collect()}
        self.assertEqual(by_item["A"], ["a", "b"])  # one row per item, ordered by sequence
        # Root ADR-0339: the detail was asked through round 1; round 2 of the same item carries it too.
        rounds = self.spark.createDataFrame([("Z", 1), ("A", 1), ("A", 2)], "cltr_mng_no string, pbct_cdtn_no long")
        filled = {(r.cltr_mng_no, r.pbct_cdtn_no): r.photos for r in job.with_photos(rounds, grouped).collect()}
        self.assertEqual(filled[("Z", 1)], [], "a round with no media gets an empty array, never null")
        self.assertEqual([p.sha256[0] for p in filled[("A", 1)]], ["a", "b"])
        self.assertEqual(filled[("A", 2)], filled[("A", 1)])

    def test_a_photo_carries_its_original_and_the_original_is_no_entry_of_its_own(self):
        # 2026-11-06: the stored photos were 178x134 thumbnails; the original rides beside (root ADR-0424).
        photo_schema = ("cltr_mng_no string, pbct_cdtn_no long, sha256 string, media_kind string, "
                        "sequence int, title string, media_format string, size_bytes bigint")
        photo_rows = self.spark.createDataFrame([
            ("A", 1, "a" * 64, "photo", 0, None, "jpg", 10), ("A", 1, "b" * 64, "photo", 1, None, "jpg", 20),
            ("A", 1, "c" * 64, "photo_original", 0, None, "jpg", 900),
            ("A", 1, "d" * 64, "appraisal", 0, "g", "pdf", 30)], photo_schema)
        [row] = job.photos_by_item(photo_rows).collect()
        self.assertEqual([(p.media_kind, p.sequence, p.sha256[0]) for p in row.photos],
                         [("appraisal", 0, "d"), ("photo", 0, "a"), ("photo", 1, "b")])
        self.assertEqual((row.photos[1].original.sha256[0], row.photos[1].original.size_bytes), ("c", 900))
        self.assertIsNone(row.photos[2].original, "a photo whose original has not landed carries none")
        self.assertIsNone(row.photos[0].original)

    def test_the_document_of_an_item_the_photo_silver_holds_carries_its_photos(self):
        """The Silver-to-document path end to end: current photo rows, grouped by item, joined to the
        rounds and written. 2026-11-05: 공매 documents served `photos: []` on every round while the
        photo Silver held the item's rows — a document built from them must never be empty."""
        import json
        from pyspark.sql import functions as F
        from platform_contracts import current_rows, load_lakehouse_contract

        photo_schema = ("cltr_mng_no string, pbct_cdtn_no long, sha256 string, media_kind string, "
                        "sequence int, title string, media_format string, size_bytes bigint, "
                        "source_snapshot_id string, source_line_number int")
        silver = self.spark.createDataFrame([
            ("A", 7, "a" * 64, "photo", 0, None, "jpg", 10, "snap-1", 1),
            ("A", 7, "b" * 64, "photo", 1, None, "jpg", 20, "snap-1", 2)], photo_schema)
        photos = job.photos_by_item(current_rows(silver, load_lakehouse_contract(job.PHOTO_SOURCE)))
        rounds = self.rounds([round_row("A", True, datetime(2099, 1, 5), photos=()),
                              round_row("NONE", True, datetime(2099, 1, 6), photos=())]).drop("photos")
        rows = job.with_usage_names(job.with_photos(rounds, photos), None)
        placed = rows.withColumn("pnu", F.col("cltr_mng_no")).withColumn("attached_via", F.lit(None).cast("string"))
        documents = {r.pnu: json.loads(r.public_auction_json)["rounds"] for r in job.document_rows(placed).collect()}
        self.assertEqual([p["sha256"][0] for p in documents["A"][0]["photos"]], ["a", "b"],
                         "the item's Silver photos reach every round of its document")
        self.assertEqual(documents["NONE"][0]["photos"], [], "an item without media still carries the field")

    def test_the_current_media_are_one_row_per_item_and_hash(self):
        from platform_contracts import current_rows, load_lakehouse_contract

        # Before root ADR-0339 one run could fetch two rounds of an item: the same file on two lines.
        photo_schema = ("cltr_mng_no string, pbct_cdtn_no long, sha256 string, media_kind string, "
                        "sequence int, title string, media_format string, size_bytes bigint, "
                        "source_snapshot_id string, source_line_number int")
        rows = self.spark.createDataFrame([
            ("A", 1, "a" * 64, "photo", 0, None, "jpg", 10, "snap-1", 1),
            ("A", 2, "a" * 64, "photo", 0, None, "jpg", 10, "snap-1", 2),
            ("A", 3, "a" * 64, "photo", 0, None, "jpg", 10, "snap-0", 1)], photo_schema)
        current = current_rows(rows, load_lakehouse_contract(job.PHOTO_SOURCE)).collect()
        self.assertEqual([(r.pbct_cdtn_no, r.source_snapshot_id) for r in current], [(2, "snap-1")])

    def test_a_document_over_the_ceiling_keeps_the_soonest_closing_rounds(self):
        import json
        from pyspark.sql import functions as F

        rows = job.with_usage_names(self.rounds([
            round_row(f"R{day}", True, datetime(2099, 1, day)) for day in range(3, 9)]), None)
        placed = rows.withColumn("pnu", F.col("source_pnu")).withColumn("attached_via", F.lit(None).cast("string"))
        # A round's size as the ceiling counts it: its compact JSON and one separator.
        first = json.loads(job.document_rows(placed).first().public_auction_json)["rounds"][0]
        one = len(json.dumps(first, ensure_ascii=False, separators=(",", ":"))) + 1
        small = job.DOCUMENT_ENVELOPE_BYTES + 3 * one + one // 2
        body = json.loads(job.document_rows(placed, limit_bytes=small).first().public_auction_json)
        kept = [r["cltr_mng_no"] for r in body["rounds"]]
        self.assertTrue(0 < len(kept) < 6)
        self.assertEqual(kept, [f"R{day}" for day in range(3, 3 + len(kept))], "the soonest-closing are kept")

    def test_a_pnu_holding_its_own_round_is_not_attached_and_one_holding_only_carried_rounds_is(self):
        from pyspark.sql import functions as F

        rows = job.with_usage_names(self.rounds([
            round_row("OWN", True, datetime(2099, 1, 5)), round_row("CARRIED", True, datetime(2099, 1, 6))]), None)
        mixed = rows.withColumn("pnu", F.lit(CURRENT)).withColumn(
            "attached_via", F.when(F.col("cltr_mng_no") == "CARRIED", F.lit("lineage:confirmed")))
        self.assertIsNone(job.document_rows(mixed).first().attached_via)
        carried = rows.where(F.col("cltr_mng_no") == "CARRIED").withColumn("pnu", F.lit(SPLIT_A)).withColumn(
            "attached_via", F.lit("origin:split:confirmed"))
        self.assertEqual(job.document_rows(carried).first().attached_via, "origin:split:confirmed")


@unittest.skipUnless(os.environ.get("RUN_SPARK_TESTS") == "1", "requires the pinned Spark runtime")
class ParcelsReadSparkTest(unittest.TestCase):
    """A build reads only the parcels a sale or its lineage names (`parcels_named`, which the court auction job
    shares; its AWS twin is auction_placement_stage.rs)."""

    @classmethod
    def setUpClass(cls):
        from pyspark.sql import SparkSession

        cls.spark = (SparkSession.builder.master("local[2]").appName("onbid-public-auction-incremental")
                     .config("spark.sql.session.timeZone", "UTC").config("spark.sql.shuffle.partitions", "4")
                     .getOrCreate())

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()

    def table(self, source, rows):
        from platform_contracts import load_lakehouse_contract, spark_sql_type

        contract = load_lakehouse_contract(source)
        schema = ", ".join(f"{c['name']} {spark_sql_type(c['logical_type'])}" for c in contract["columns"])
        names = [c["name"] for c in contract["columns"]]
        return self.spark.createDataFrame([tuple(row.get(n) for n in names) for row in rows], schema)

    @staticmethod
    def item(key, pnu_value, ends, snapshot, removed=False):
        return {"cltr_mng_no": key, "pbct_cdtn_no": 1, "pnu": pnu_value, "item_name": f"synthetic {key}",
                "prpt_div_cd": "0007", "bid_begins_at": datetime(2098, 12, 1), "bid_ends_at": ends,
                "appraisal_amount_krw": 100, "source_snapshot_id": snapshot,
                "row_state": "removed" if removed else None}

    def test_the_parcels_read_are_only_those_a_sale_or_its_lineage_names(self):
        parcels = self.spark.createDataFrame([(p,) for p in (CURRENT, SPLIT_A, SPLIT_B, pnu(99))], "pnu string")
        items = self.table(job.ITEM_SOURCE, [self.item("X", RETIRED, datetime(2099, 1, 5), "snap-1"),
                                             self.item("Y", CURRENT, datetime(2099, 1, 5), "snap-1")])
        candidates = self.spark.createDataFrame([(SPLIT_A, RETIRED, 1, "split"), (pnu(99), pnu(98), 1, "other")],
                                                "successor_pnu string, source_pnu string, hop int, path string")
        merges = self.spark.createDataFrame([(RETIRED, SPLIT_B, "confirmed")],
                                            "predecessor_pnu string, successor_pnu string, grade string")
        named = {r.pnu for r in job.parcels_named(parcels, items, candidates, merges).collect()}
        self.assertEqual(named, {CURRENT, SPLIT_A, SPLIT_B})


if __name__ == "__main__":
    unittest.main()
