"""The job list with the jobs the AWS move switched off switched on again, for the host's tests (coordinator 2026-12-10).

host_scope=collection took the derived jobs off this host (root ADR-0625). Those no AWS lane runs yet are kept off
in the list with a disabled_reason that says so (collect_lane.switched_off prints them on every run, and
test_aws_collect_lane holds the real list to it). The host's rules about them (the reconciler's assets, the unpause
order, the events a paused reader missed, the order the groups move in) stand until the host-removal PR deletes
them, so their tests read the list with each such job on again, at the stage its group had moved to. Only the jobs
the move switched off are switched on: a job off for another reason stays as written.
"""

import json
import unittest
from unittest import mock

import job_specs

MOVED_OFF = ("AWS lane pending", "awaits panel on Lakekeeper", "retired:")
# Root ADR-0583: the Gold and Silver groups had switched to `dagster` before the move; the others were proxied.
GROUP_STAGES = {"gold": "dagster", "silver": "dagster"}
# When each was switched on before the move (jobs.v1.json at 2026-12-10, before this switch): a reader switched on
# later is owed nothing for an earlier change (root ADR-0239), which the host's tests replay.
SWITCHED_ON = {
    "building_register_floor": "2026-10-02T06:42:17Z",
    "parcel_edition_readiness": "2026-11-04T00:00:00Z",
    "data_quality": "2026-10-01T14:51:40Z",
    "shape_ledger_check": "2026-10-16T00:00:00Z",
    "gold_panel_rebuild": "2026-10-07T19:55:24Z",
    "gold_unit_price_rebuild": "2026-10-29T12:00:00Z",
    "gold_public_auction_rebuild": "2026-10-20T16:12:59Z",
    "gold_kind_rebuild": "2026-10-12T22:17:38Z",
    "lakehouse_maintenance": "2026-10-14T19:37:57Z",
    "by_pnu_serving_bake": "2026-10-07T19:55:24Z",
    "by_pnu_public_auction_bake": "2026-10-28T00:00:00Z",
    "by_pnu_unit_price_bake": "2026-10-29T12:00:00Z",
    "by_pnu_parcel_factories_bake": "2026-11-10T18:00:00Z",
    "by_pnu_parcel_nearby_bake": "2026-11-14T03:00:00Z",
    "gold_parcel_factories_versions_build": "2026-11-23T00:00:00Z",
    "gold_parcel_nearby_rebuild": "2026-11-14T03:00:00Z",
    "gold_parcel_panel_versions_build": "2026-11-23T00:00:00Z",
    "gold_public_auction_versions_build": "2026-11-23T00:00:00Z",
    "gold_unit_price_versions_build": "2026-11-23T00:00:00Z",
    "media_reconcile": "2026-11-03T18:51:10Z",
    "real_estate_broker_lookup_load": "2026-11-13T00:00:00Z",
    "silver_refresh_real_estate_broker_member": "2026-11-12T03:00:00Z",
    "silver_refresh_real_estate_broker_office": "2026-11-12T03:00:00Z",
    "silver_unit_official_price_versions_build": "2026-11-23T00:00:00Z",
    "unit_price_versions_migration": "2026-11-05T22:24:33Z",
}


def switched_on_again(jobs):
    jobs = json.loads(json.dumps(jobs))
    for job in jobs["jobs"]:
        if not job["enabled"] and (job.get("disabled_reason") or "").startswith(MOVED_OFF):
            job.update(enabled=True, enabled_since=SWITCHED_ON[job["id"]],
                       dagster_stage=GROUP_STAGES.get(job["dagster_group"], "proxied"))
            del job["disabled_reason"]
    return jobs


class _ListedBeforeTheMove(type(job_specs.JOBS)):
    def read_text(self, *args, **kwargs):
        return json.dumps(switched_on_again(json.loads(super().read_text(*args, **kwargs))))


def read_as_before_the_move():
    """For a test module's setUpModule: until its last test, job_specs.JOBS reads as switched_on_again."""
    patcher = mock.patch.object(job_specs, "JOBS", _ListedBeforeTheMove(job_specs.JOBS))
    patcher.start()
    unittest.addModuleCleanup(patcher.stop)
