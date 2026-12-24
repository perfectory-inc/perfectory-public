"""Every AWS collection lane's command makes its Postgres pool from config/ledger-database.contract.json.

A run holds the connections its database work uses, not sqlx's default of
ten, so the run queue can count every lane's connections and the database is sized for them. The pool is
foundation-publisher-core's ledger_pool: connect (one step at a time) or connect_concurrent (width + 1, at most the
contract's concurrent_max). A lane whose command is not in LANE_COMMANDS fails here: read its code for side-by-side
database work and add its modules.
"""

from __future__ import annotations

import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SERVICE = "services/foundation-outbox-publisher/src"
COLLECTION = "crates/publisher/foundation-publisher-collection/src"
SILVER = "crates/publisher/foundation-publisher-silver/src"
CONTRACT = PLATFORM / "config" / "ledger-database.contract.json"

# command -> (the modules that make its pool, the pool each makes: "connect" or "connect_concurrent")
LANE_COMMANDS = {
    "collect-data-go-kr-onbid": {f"{SERVICE}/data_go_kr_onbid_collect.rs": {"connect"}},
    "collect-data-go-kr-file-data": {f"{SERVICE}/data_go_kr_file_data_collect.rs": {"connect"}},
    "collect-juso-electronic-map": {f"{SERVICE}/juso_electronic_map_collect.rs": {"connect"}},
    "collect-code-go-kr-legal-dong": {f"{SERVICE}/code_go_kr_legal_dong_collect.rs": {"connect"}},
    "collect-data-go-kr-rtms": {f"{SERVICE}/data_go_kr_rtms_collect.rs": {"connect"}},
    "collect-industrial-land-sale-notices": {f"{SERVICE}/industrial_land_sale_notice_collect.rs": {"connect"}},
    "collect-industrial-complex-notice-attachments": {f"{SERVICE}/industrial_complex_notice_collect.rs": {"connect"}},
    # Its children open the steward database one step at a time.
    "run-lineage-stewardship": {f"{SERVICE}/lineage_review_items_load.rs": {"connect"},
                                f"{SERVICE}/lineage_steward_fold.rs": {"connect"}},
    # The edition's file ingest (a child process) writes config.max_in_flight files at a time.
    "collect-vworld-parcel-edition": {f"{COLLECTION}/vworld_dataset_file_ingest.rs": {"connect", "connect_concurrent"}},
    # The same file ingest, for the 30527 files (W101e): config.max_in_flight files at a time.
    "collect-vworld-parcel-number-change": {f"{COLLECTION}/vworld_dataset_file_ingest.rs": {"connect", "connect_concurrent"}},
    # Its pages (HTTP) and photo stores (R2) run side by side; its ledger writes go one step at a time.
    "collect-courtauction-go-kr": {f"{SERVICE}/courtauction_go_kr_collect.rs": {"connect"}},
    # The HUB lane's plan reads the provider's inventory, and the ledger once for the host import it waits for (W123g).
    # The plan run opens no pool since its wait for the host's ledger import left with the host (W136).
    "collect-building-hub-bulk": {f"{COLLECTION}/building_hub_bulk_collect.rs": set()},
    # Its files' ingest (config.max_in_flight jobs at a time), then its member measurement (config.concurrency objects).
    "collect-building-hub-files": {f"{COLLECTION}/building_hub_bulk_ingest.rs": {"connect", "connect_concurrent"},
                                   f"{COLLECTION}/building_hub_bulk_collect.rs": {"connect_concurrent"}},
    # The V-World sweep's plan reads the ledger one step at a time: the host import it waits for, then which listed
    # files Bronze holds (W123g).
    "collect-vworld-dataset-sweep": {f"{SERVICE}/vworld_dataset_sweep_collect.rs": {"connect"},
                                     f"{COLLECTION}/vworld_dataset_file_ingest/sweep_plan.rs": {"connect"}},
    # Its releases' ingest (a child process, config.max_in_flight files at a time), then its member measurement.
    "collect-vworld-dataset-files": {f"{SERVICE}/vworld_dataset_sweep_collect.rs": {"connect", "connect_concurrent"},
                                     f"{COLLECTION}/vworld_dataset_file_ingest.rs": {"connect", "connect_concurrent"}},
    # The ILIS address source: its pages one at a time, its ledger writes one step at a time (W123g).
    "collect-industrial-complex-address-source": {
        f"{SERVICE}/industrial_complex_address_source_collect.rs": {"connect"}},
    # The V-World sweep's files task (its RAON archives, W123h option B): the files run's pools, which archives Bronze
    # holds one step at a time, and each file the worker's batch lands through a child import-provider-acquisition-landing.
    "collect-vworld-raon-archives": {f"{SERVICE}/vworld_dataset_sweep_collect.rs": {"connect", "connect_concurrent"},
                                     f"{COLLECTION}/vworld_dataset_file_ingest/sweep_plan.rs": {"connect"},
                                     f"{COLLECTION}/provider_acquisition_import.rs": {"connect"}},
    # A Silver refresh reads the Bronze ledger once, then loads with DuckDB (the HUB titles lane).
    "run-silver-refresh": {f"{SILVER}/remote_lakehouse_job/silver_refresh.rs": {"connect"}},
    # The root switch's loads: each plans its owed objects from the Bronze ledger once a pass
    # (silver_load_lane::run_passes, plan-silver-load-objects' own code), then loads with DuckDB.
    "run-court-auction-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-onbid-public-auction-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-data-go-kr-file-data-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-industrial-complex-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-legal-dong-code-snapshot-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-rt-molit-real-transaction-silver": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    # The industrial-complex canonical load reads its Gold through the catalog and writes the AWS ledger (W130).
    "load-industrial-complex-canonical": {f"{SERVICE}/industrial_complex_canonical_load.rs": {"connect"}},
    # The broker roster load reads its Silver through the catalog and writes the AWS ledger.
    "load-real-estate-broker-lookup": {f"{SERVICE}/real_estate_broker_lookup_load.rs": {"connect"}},
    # The one-off listing import writes the listing store through the listing API's own append.
    "import-gongzzang-listings": {f"{SERVICE}/gongzzang_listing_import.rs": {"connect"}},
    # The one-off member import reads the copy restored for its run (not the ledger), one step at a time.
    "import-gongzzang-members": {f"{SERVICE}/gongzzang_member_import.rs": {"connect"}},
    # The listing versions' Silver load reads the store's outbox events, one query, and commits to the catalog.
    # It reads the accepted editions, not the ledger: no database work.
    "run-parcel-boundaries-silver": {},
    # It reads its inputs through the catalog and commits there (B4 of the Basin move): no database work.
    "run-parcel-registry": {},
    # The boundary round reads the source's Bronze objects from the ledger once, then works in DuckDB (B4c).
    "run-administrative-boundary": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    "run-complex-boundary-release": {f"{SERVICE}/bronze_ledger_objects.rs": {"connect"}},
    # The edits' served releases are read from the publication ledger, one step at a time (W135).
    "run-map-edit-fold": {f"{SERVICE}/map_edit_handoff_export.rs": {"connect"}},
    # A Gold of row versions reads its inputs through the catalog and commits there (B5): no database work.
    "run-gold-versions": {},
    # A computed current table from its inputs at their heads: the catalog only, no database.
    "run-computed-current-table": {},
    # A by-PNU bake reads its Gold through the catalog and writes serving objects (B5): no database work but
    # the parcel lane's own (LANE_POOLS).
    "run-by-pnu-bake": {},
    # The search name index sync reads gold.search_name through the catalog and writes Meilisearch: no
    # database work.
    "sync-search-names": {},
    "reconcile-media": {},
    # The customer photo copy lists and copies objects, R2 to S3: no database work.
    "copy-customer-photos": {},
    # The notices' reader reads its tables through the catalog and appends there: no database work.
    "run-complex-document-facts": {},
    # The industrial-complex profile export reads its Gold through the catalog and writes serving objects (W129).
    "export-industrial-complex-gold-profiles": {},
    # A tile step: a prefix's bake and the merge read the active release, the release writes
    # its build, result and promotion, each one step at a time.
    "run-tile-step": {"crates/publisher/foundation-publisher-tiles/src/lakehouse_tile_bake_assets.rs": {"connect"}},
}

# What one lane alone opens beyond its command: the parcel bake asks which numbers the listings stand on
# before it publishes (check-parcel-numbers); no other by-PNU bake reads the ledger.
LANE_POOLS = {"by_pnu_parcel_bake": {f"{SERVICE}/parcel_number_gate.rs": {"connect"}}}


class EveryLanesPoolIsTheContracts(unittest.TestCase):
    def test_every_lane_command_is_known(self) -> None:
        lanes = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["collect"]["lanes"]
        commands = {lane["command"] for lane in lanes.values()} | {lane["files"]["command"] for lane in lanes.values()
                                                                    if "files" in lane}
        commands |= {lane["files"]["task"]["command"] for lane in lanes.values() if "task" in lane.get("files", {})}
        self.assertEqual(commands, set(LANE_COMMANDS))

    def test_each_lane_s_declared_pool_is_what_its_command_opens(self) -> None:
        # The run queue's limit is computed from what each lane declares it
        # opens (config/aws-platform.contract.json dagster.run_queue), so the declaration must be the code's: a lane
        # whose command (or files command) calls connect_concurrent is a concurrent lane with its width, one that
        # opens no ledger pool is ledgerless, any other is sequential. Three concurrent lanes were counted as
        # sequential before (building_hub_bulk_sweep, parcel_number_change_history, vworld_dataset_sweep).
        platform = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        queue = platform["dagster"]["run_queue"]
        for job_id, lane in platform["collect"]["lanes"].items():
            commands = [lane["command"]] + ([lane["files"]["command"]] if "files" in lane else [])
            opened = [LANE_COMMANDS[command] for command in commands] + [LANE_POOLS.get(job_id, {})]
            pools = set().union(*(pools for modules in opened for pools in modules.values()))
            opens = "concurrent" if "connect_concurrent" in pools else "sequential" if pools else "none"
            declared = ("concurrent" if job_id in queue["concurrent_lanes"]
                        else "none" if job_id in queue["ledgerless_lanes"] else "sequential")
            with self.subTest(lane=job_id):
                self.assertEqual(declared, opens)

    def test_no_lane_module_makes_a_pool_of_its_own(self) -> None:
        for command, modules in {**LANE_COMMANDS, **LANE_POOLS}.items():
            for module, pools in modules.items():
                with self.subTest(command=command, module=module):
                    text = (PLATFORM / module).read_text(encoding="utf-8")
                    self.assertNotIn("PgPool::connect(", text)
                    self.assertNotIn("PgPoolOptions", text)
                    self.assertNotIn("PgConnection::connect", text)
                    for pool in pools:
                        self.assertIn(f"ledger_pool::{pool}(", text)

    def test_the_contract_sizes_a_run_s_pool(self) -> None:
        pool = json.loads(CONTRACT.read_text(encoding="utf-8"))["publisher_pool"]
        self.assertGreaterEqual(pool["sequential"], 1)
        self.assertGreaterEqual(pool["concurrent_max"], pool["sequential"])
        core = (PLATFORM / "crates/publisher/foundation-publisher-core/src/ledger_pool.rs").read_text(encoding="utf-8")
        self.assertIn('include_str!("../../../../config/ledger-database.contract.json")', core)
        self.assertIn(".max_connections(publisher_pool()?.sequential)", core)
        self.assertIn(".max_connections(concurrent_connections(width)?)", core)


if __name__ == "__main__":
    unittest.main()
