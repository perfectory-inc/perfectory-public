"""A collector that moved to AWS is held there, not here (root ADR-0616 §7, ADR-0614; job_specs.on_aws).

A lane of the AWS contract (collect.lanes) whose job is off in the host's list moved: the AWS location runs it,
reads its freshness and judges its outcomes. The host stops holding it, or it would page for a collector that is
running elsewhere. A job that is off and is no lane stays held here: ADR-0614's switched-off collector of a source
that drops what ended (2026-10-21..11-05 the court auction collector was off for 16 nights and judged by nothing)
must still page. The one switch is the job's `enabled`: the AWS lane of a handoff source runs exactly while the
host job is off (aws/collect_lane.py lanes_here), so the two never run at once and never both stop.
"""

import json
import pathlib
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dags"))
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402
import job_specs  # noqa: E402

CONTRACT = {"collect": {"lanes": {"moved": {"handover": "handoff"}, "overlapping": {"handover": "overlap"}}}}


def jobs(**enabled):
    return {"jobs": [{"id": job_id, "enabled": on} for job_id, on in enabled.items()]}


# Off on the host in this release, then AWS-only once a release that lists it off is live: the HUB titles load
# (root ADR-0635 §2, W101d), its AWS lane paused until S.
# Switched off on the host in this release by the root switch (root ADR-0635): its loads, and the court auction and
# parcel number change collectors handed to their AWS lanes.
OFF_THIS_RELEASE = {"silver_refresh_building_register_titles",
                    "court_auction_collect", "court_auction_silver", "onbid_public_auction_silver", "data_go_kr_file_data",
                    "registered_factory", "lineage_stewardship", "parcel_number_change_history"}
# The root switch's AWS-only loads (root ADR-0635).
ROOT_SWITCH = {"lineage_derive", "legal_dong_code_snapshot_silver", "parcel_number_change_history_silver",
               "parcel_boundaries_silver"}


class OnAws(unittest.TestCase):
    def test_a_lane_whose_job_is_off_here_moved_and_nothing_else_did(self):
        listed = jobs(moved=False, overlapping=True, court_auction_collect=False, other=True)
        self.assertEqual(job_specs.on_aws(listed, CONTRACT), {"moved"})
        held = [job["id"] for job in job_specs.held_on_host(listed, CONTRACT)["jobs"]]
        self.assertEqual(held, ["overlapping", "court_auction_collect", "other"],
                         "a switched-off job that is no lane is still held here (root ADR-0614)")

    def test_turning_the_job_on_again_brings_it_back_here(self):
        self.assertEqual(job_specs.on_aws(jobs(moved=True, overlapping=True), CONTRACT), set())

    def test_the_real_lists_agree_the_host_and_aws_never_both_run_a_handoff_lane(self):
        listed = collect_lane.jobs()
        hosted = collect_lane.on_host(listed)
        here = collect_lane.lanes_here(job_list=listed)
        for job_id, lane in collect_lane.contract()["collect"]["lanes"].items():
            if lane.get("paused"):
                # Root ADR-0626 §8 N2: a paused lane runs nowhere, and its host job stays off.
                self.assertFalse(job_id in hosted or job_id in here, f"{job_id} is paused and runs nowhere")
            elif lane["handover"] == collect_lane.HANDOFF:
                self.assertNotEqual(job_id in hosted, job_id in here, f"{job_id} runs in exactly one place")
                self.assertEqual(job_id in job_specs.on_aws(listed), job_id in here, job_id)

    def test_onbid_and_the_switched_components_moved_and_rt_molit_is_back_on_the_host(self):
        # rt.molit.go.kr drops TCP connections from AWS addresses (2026-11-27, root ADR-0616 section 7). The
        # industrial land sale notice (W109e: three collectors and its load) and the ILIS industrial-complex notice
        # (W109f: its collector and its load) moved whole with their Lakekeeper switches.
        moved = job_specs.on_aws(collect_lane.jobs())
        self.assertEqual(moved, {"onbid_public_auction_collect", "industrial_land_sale_notice_factoryon_collect",
                                 "industrial_land_sale_notice_ilis_collect", "industrial_land_sale_notice_kicox_collect",
                                 "industrial_land_sale_notice_silver", "industrial_complex_notice_collect",
                                 "industrial_complex_notice_silver",
                                 # The three overlap lanes, off on the host after their AWS checks passed (2026-12-01).
                                 "employment_insurance_workplace_collect", "pension_workplace_collect",
                                 "juso_electronic_map",
                                 # The RTMS lane, which never had a host copy.
                                 "data_go_kr_rtms_collect",
                                 # The overlap lanes whose AWS run passed its checks (coordinator 2026-12-02: no wait).
                                 "building_register_titles_collect", "legal_dong_code_changes",
                                 "vworld_parcel_edition",
                                 # The data.go.kr file collectors, off with no wait (owner 2026-12-02).
                                 "data_go_kr_file_data_collect", "registered_factory_collect",
                                 # The host sweep's V-World and HUB parts, AWS-only (W123g, coordinator 2026-12-03 D1).
                                 "vworld_dataset_sweep", "building_hub_bulk_sweep",
                                 # The ILIS address source, after its first AWS run (W123l).
                                 "industrial_complex_address_source_collect",
                                 *OFF_THIS_RELEASE, *ROOT_SWITCH})
        # Each is AWS-only now (`aws_jobs`, root ADR-0623 note 2026-12-02): no host unit, so a rollback is a revert. A job
        # switched off in this release stays listed off until a release that lists it off is live (the activation
        # refuses a release that drops an enabled job), then moves.
        listed = collect_lane.jobs()
        self.assertEqual(moved - OFF_THIS_RELEASE, {job["id"] for job in listed["aws_jobs"]})
        self.assertFalse((moved - OFF_THIS_RELEASE) & {job["id"] for job in listed["jobs"]})
        self.assertFalse(any(job["enabled"] for job in listed["jobs"] if job["id"] in OFF_THIS_RELEASE))


class OnbidOnADailyBeat(unittest.TestCase):
    def test_one_daily_run_has_the_host_s_day_and_never_more_than_the_daily_limits(self):
        onbid = json.loads((PLATFORM / "infra/lakehouse/contracts/data-go-kr-onbid.contract.json").read_text(encoding="utf-8"))
        # No API has a bound of our own (root ADR-0629): the provider's quota answer stops it for the day.
        self.assertNotIn("daily_call_limit_per_api", onbid)
        for api, hourly in (("item_bid_result", 1000), ("item_detail", 600), ("item_bid_info", 300),
                            ("announcement_detail", 200)):
            self.assertEqual(onbid[api]["per_run_limit"], 24 * hourly, api)
        self.assertEqual(onbid["media"]["per_run_limit"], min(24 * 3000, onbid["media"]["daily_download_limit"]))
        job = collect_lane.job("onbid_public_auction_collect")
        self.assertGreaterEqual(job["expected_outcome"]["landed_within_hours"], 24, "a daily read meets its bound")


if __name__ == "__main__":
    unittest.main()
