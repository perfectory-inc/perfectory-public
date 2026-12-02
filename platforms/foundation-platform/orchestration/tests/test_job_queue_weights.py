"""A job that writes what another job of its pool reads is queued ahead of it (root ADR-0558).

Moved out of test_job_specs.py, which reached the 1,500-line limit, when the industrial land sale
notice lane (root ADR-0603) added its jobs to the circles below.
"""

import json
import pathlib
import sys
import tempfile
import unittest
from unittest import mock

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ORCHESTRATION / "dags"))

import job_specs  # noqa: E402


class AProducerOutranksItsConsumers(unittest.TestCase):
    """Root ADR-0558. 2026-11-11 12:15Z..: data_go_kr_file_data (weight 1) waited over 16 hours in the
    spark pool's queue while gold_parcel_nearby_rebuild (weight 2), which reads the Silver tables only
    it loads, ran ahead of it and failed on tables that did not exist yet."""

    def test_no_job_of_the_real_list_waits_behind_a_job_that_reads_what_it_writes(self):
        jobs = json.loads(job_specs.JOBS.read_text(encoding="utf-8"))
        graph = json.loads(job_specs.GRAPH.read_text(encoding="utf-8"))
        feeders = job_specs.producers(jobs, graph)
        by_id = {entry["id"]: entry for entry in jobs["jobs"]}
        weights = job_specs.queue_weights(jobs, feeders)
        circles = [{"map_edit_fold_admin", "map_edit_fold_complex"},  # they share one ledger
                   # The collector asks the read records which notices are settled; the Silver load reads what it wrote.
                   {"industrial_complex_notice_collect", "industrial_complex_notice_silver"},
                   # The same, with one read record for the sale notices of four sources (root ADR-0603):
                   # each collector reads only its own source's reads, but the graph names one table.
                   {"industrial_land_sale_notice_factoryon_collect", "industrial_land_sale_notice_ilis_collect",
                    "industrial_land_sale_notice_kicox_collect", "industrial_land_sale_notice_lh_collect",
                    "industrial_land_sale_notice_silver"},
                   # The court auction collector asks the read records which cases and documents are due; the
                   # Silver load reads what it landed. Both are default_pool since the load left Spark (root ADR-0559).
                   {"court_auction_collect", "court_auction_silver"},
                   # Both land data.go.kr files in the one file data source node and each loads only its
                   # own files (the registered factory's is its own job's, root ADR-0280 §4, ADR-0625).
                   {"data_go_kr_file_data", "registered_factory"},
                   # Lineage writes the 법정동 code change table the placing Silvers read and reads those Silvers
                   # (their edges since W109g, root ADR-0624 A1); the circle ends when the legal-dong pairing
                   # leaves lineage for its own lane (coordinator 2026-11-28).
                   {"lineage_stewardship", "rt_molit_real_transaction_silver"}]
        pairs = [(writer, reader) for reader, writers in feeders.items() for writer in writers
                 if by_id[writer]["pool"] == by_id[reader]["pool"]
                 and not any({writer, reader} <= circle for circle in circles)]
        self.assertGreater(len(pairs), 100)
        self.assertEqual([pair for pair in pairs if weights[pair[0]] <= weights[pair[1]]], [])
        self.assertEqual(weights["map_edit_fold_admin"], weights["map_edit_fold_complex"])
        # The incident's pair no longer shares a pool (the file data load left Spark, root ADR-0559): the
        # rule above holds for every pair that does. What Airflow is handed:
        specs = {spec.job_id: spec.priority_weight for spec in job_specs.load_specs()}
        self.assertEqual(specs, weights)

    def test_a_weight_is_the_jobs_own_tier_until_a_reader_in_its_pool_raises_it(self):
        def listed(job_id, weight, pool="spark"):
            return {"id": job_id, "pool": pool, "priority_weight": weight}

        jobs = {"jobs": [listed("load", 1), listed("gold", 20), listed("bake", 10), listed("alone", 40),
                         listed("elsewhere", 90, "default_pool"), listed("fold_a", 50), listed("fold_b", 5),
                         listed("after_folds", 70)]}
        feeders = {"load": [], "gold": ["load"], "bake": ["gold"], "alone": [], "elsewhere": ["load", "alone"],
                   "fold_a": ["fold_b"], "fold_b": ["fold_a"], "after_folds": ["fold_b"]}
        self.assertEqual(job_specs.queue_weights(jobs, feeders),
                         {"load": 21, "gold": 20, "bake": 10, "alone": 40, "elsewhere": 90,
                          "fold_a": 71, "fold_b": 71, "after_folds": 70})



class AnInstanceReadsItsDropIns(unittest.TestCase):
    def test_an_instance_drop_in_sets_its_time_limit_over_its_template(self):
        # Root ADR-0574 §8: the template states its longest instance's limit, a shorter one its drop-in. A synthetic
        # template: since the sale-notice collectors moved to AWS (root ADR-0623 note 2026-12-02) no real instance
        # holds a limit of its own.
        with tempfile.TemporaryDirectory() as directory, mock.patch.object(job_specs, "SYSTEMD", pathlib.Path(directory)):
            systemd = pathlib.Path(directory)
            (systemd / "foundation-x-collect@.service").write_text(
                "[Service]\nExecStart=/opt/foundation-platform/current/scripts/ops/x-collect.sh %i\nTimeoutStartSec=2h\n",
                encoding="utf-8")
            (systemd / "foundation-x-collect@short.service.d").mkdir()
            (systemd / "foundation-x-collect@short.service.d" / "50-time-limit.conf").write_text(
                "[Service]\nTimeoutStartSec=40m\n", encoding="utf-8")
            template = job_specs.service_unit_text("foundation-x-collect@long.service")
            shorter = job_specs.service_unit_text("foundation-x-collect@short.service")
        self.assertIn("\nTimeoutStartSec=2h\n", template)
        self.assertIn("\nTimeoutStartSec=40m\n", shorter)
        self.assertNotIn("TimeoutStartSec=2h", shorter)
        self.assertIn("x-collect.sh short\n", shorter)


if __name__ == "__main__":
    unittest.main()
