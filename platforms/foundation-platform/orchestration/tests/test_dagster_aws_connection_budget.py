"""Every login to the platform database is in one budget (aws-platform.contract.json database.connection_budget,
coordinator 2026-12-20): each client's pool times its most tasks, the reserved connections, and the Dagster run
queue's limit at its runs' worst case stay within max_connections, and each pool is the one its code or task sets.
"""

import json
import re
import unittest

from test_dagster_aws_collectors import PLATFORM, dagster, load
from test_dagster_aws_run_queue import aws_concurrency


def client_most(platform):
    """{client: its most connections}: its pool times its most tasks, a number or the contract path of its autoscaling
    max_tasks (database.connection_budget)."""
    def tasks(value):
        if isinstance(value, int):
            return value
        node = platform
        for key in value.split("."):
            node = node[key]
        return node
    return {name: client["per_task"] * tasks(client["tasks"])
            for name, client in platform["database"]["connection_budget"]["clients"].items()}


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryLoginInOneBudget(unittest.TestCase):
    def run_costs(self):
        """What each run holds of the database at worst: a lane's run, its
        worker's connections and its command's ledger pool as the contract declares it (sequential by default, a
        concurrent lane its width plus one up to concurrent_max, none for a ledgerless lane); the maintenance's."""
        _, collect_lane = load()
        platform = collect_lane.contract()
        queue = platform["dagster"]["run_queue"]
        pool = json.loads((PLATFORM / "config" / "ledger-database.contract.json").read_text(encoding="utf-8"))["publisher_pool"]
        lanes = platform["collect"]["lanes"]
        self.assertLessEqual(set(queue["concurrent_lanes"]) | set(queue["ledgerless_lanes"]), set(lanes))
        self.assertFalse(set(queue["concurrent_lanes"]) & set(queue["ledgerless_lanes"]))

        def lane_pool(job_id):
            if job_id in queue["ledgerless_lanes"]:
                return 0
            width = queue["concurrent_lanes"].get(job_id)
            return pool["sequential"] if width is None else min(max(width + 1, pool["sequential"]), pool["concurrent_max"])

        costs = {job_id: queue["worker_connections"] + lane_pool(job_id) for job_id in lanes}
        costs["lakehouse maintenance"] = queue["maintenance_connections"]
        database = platform["database"]
        budget = database["max_connections"] - database["reserved_connections"] - sum(client_most(platform).values())
        return costs, budget

    def test_the_runs_at_the_queue_limit_fit_beside_every_other_login(self):
        # Every login to the instance in one budget (database.connection_budget, coordinator 2026-12-20): the runs'
        # worst case at the queue's limit, every other client at its most and the reserved ones stay within
        # max_connections.
        costs, budget = self.run_costs()
        worst = sorted(costs.values(), reverse=True)
        limit = aws_concurrency()["runs"]["max_concurrent_runs"]
        self.assertLessEqual(sum(worst[:limit]), budget, "the limit's worst case fits")
        self.assertEqual((limit, budget, sum(worst[:limit])), (8, 64, 53))
        # What Dagster holds at once while that many runs go: theirs, the daemon's, which it keeps, and the code server's.
        clients = load()[1].contract()["database"]["connection_budget"]["clients"]
        held = sum(worst[:limit]) + sum(clients[name]["per_task"] for name in ("dagster_daemon", "dagster_code_server"))
        self.assertLessEqual(held, 60)

    def test_each_pool_in_the_budget_is_where_its_code_or_task_sets_it(self):
        # A pool grown where it is set, without its share here, would pass the budget unseen.
        clients = load()[1].contract()["database"]["connection_budget"]["clients"]
        root = PLATFORM.parents[1]
        # Each pool's file, from the area registry (tools/areas.contract.json), never an area's directory by hand.
        areas = {area["slug"]: area["dir"] for area in
                 json.loads((root / "tools" / "areas.contract.json").read_text(encoding="utf-8"))["areas"]}

        def text(area, path):
            return (root / areas[area] / path).read_text(encoding="utf-8")

        pinned = {
            "staff_identity_api": (r"\.max_connections\((\d+)\)\s*\.connect_lazy", "identity",
                                   "services/identity-api/src/state.rs"),
            "staff_dawneer": (r"new Pool\([^)]*max: (\d+)", "dawneer", "web/src/server/staff.ts"),
            "member_api": (r"PgPoolOptions::new\(\)\s*(?://[^\n]*\s*)?\.max_connections\((\d+)\)", "foundation",
                           "services/foundation-member-api/src/lib.rs"),
        }
        for name, (pattern, area, path) in pinned.items():
            self.assertEqual(re.findall(pattern, text(area, path)), [str(clients[name]["per_task"])], name)
        # The services whose pool their task sets read the budget itself.
        for name, variable, stack in (("dagster_daemon", "DAGSTER_DAEMON_PG_CONNECTIONS", "dagster.tf"),
                                      ("zitadel", "ZITADEL_DATABASE_POSTGRES_MAXOPENCONNS", "identity.tf"),
                                      ("staff_foundation_api", "FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS", "staff.tf"),
                                      ("gongzzang_web", "DB_POOL_MAX", "gongzzang.tf"),
                                      ("listing_api", "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", "listing-api.tf")):
            self.assertIn(f'{{ name = "{variable}", value = tostring(local.contract.database.connection_budget.clients.'
                          f'{name}.per_task) }}', (PLATFORM / "infra" / "aws" / stack).read_text(encoding="utf-8"), name)
        # A client counted at one task runs as one: no autoscaling entry gives it more.
        platform = load()[1].contract()
        self.assertNotIn("scaling", platform["staff"].get("service", {}))
        # A client that scales is counted at its scaling's most.
        clients = platform["database"]["connection_budget"]["clients"]
        for name, block in (("gongzzang_web", "gongzzang_app"), ("listing_api", "listing_api"), ("member_api", "member_api")):
            self.assertEqual(clients[name]["tasks"], f"{block}.service.scaling.max_tasks", name)


if __name__ == "__main__":
    unittest.main()
