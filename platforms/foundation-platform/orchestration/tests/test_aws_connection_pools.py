"""Each pool the platform database's connection budget counts is the one its code or task sets (contract
database.connection_budget; the budget's sum: test_dagster_aws_connection_budget.py).

Apart from that sum because it needs no Dagster: it reads files other areas change, and a branch's checks leave the
Dagster image's tests to main (2026-12-22: a pool's changed line passed on the branch and turned main red).
"""

import json
import pathlib
import re
import unittest

import aws_stack

PLATFORM = pathlib.Path(__file__).resolve().parents[2]


class EachPoolIsWhereItIsSet(unittest.TestCase):
    def test_each_pool_in_the_budget_is_where_its_code_or_task_sets_it(self):
        # A pool grown where it is set, without its share here, would pass the budget unseen.
        clients = aws_stack.contract()["database"]["connection_budget"]["clients"]
        root = PLATFORM.parents[1]
        # Each pool's file, from the area registry (tools/areas.contract.json), never an area's directory by hand.
        areas = {area["slug"]: area["dir"] for area in
                 json.loads((root / "tools" / "areas.contract.json").read_text(encoding="utf-8"))["areas"]}

        def text(area, path):
            return (root / areas[area] / path).read_text(encoding="utf-8")

        pinned = {
            "staff_identity_api": (r"\.max_connections\((\d+)\)", "identity",
                                   "services/identity-api/src/state.rs"),
            "staff_dawneer": (r"\.max_connections\((\d+)\)", "dawneer", "server/src/main.rs"),
            "member_api": (r"PgPoolOptions::new\(\)\s*(?://[^\n]*\s*)?\.max_connections\((\d+)\)", "foundation",
                           "services/foundation-member-api/src/lib.rs"),
        }
        for name, (pattern, area, path) in pinned.items():
            self.assertEqual(re.findall(pattern, text(area, path)), [str(clients[name]["per_task"])], name)
        # The services whose pool their task sets read the budget itself.
        for name, variable, stack in (("zitadel", "ZITADEL_DATABASE_POSTGRES_MAXOPENCONNS", "identity.tf"),
                                      ("staff_foundation_api", "FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS", "staff.tf"),
                                      ("gongzzang_api", "DB_MAX_CONNECTIONS", "gongzzang.tf"),
                                      ("gongzzang_web", "DB_POOL_MAX", "gongzzang.tf"),
                                      ("listing_api", "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", "listing-api.tf")):
            self.assertIn(f'{{ name = "{variable}", value = tostring(local.contract.database.connection_budget.clients.'
                          f'{name}.per_task) }}', (PLATFORM / "infra" / "aws" / stack).read_text(encoding="utf-8"), name)
        # A client counted at one task runs as one: no autoscaling entry gives it more.
        platform = aws_stack.contract()
        for name in ("member_api", "staff"):
            self.assertNotIn("scaling", platform[name].get("service", {}), name)
        # A client that scales is counted at its scaling's most.
        clients = platform["database"]["connection_budget"]["clients"]
        for name, block in (("gongzzang_api", "gongzzang_app"), ("gongzzang_web", "gongzzang_app"), ("listing_api", "listing_api")):
            self.assertEqual(clients[name]["tasks"], f"{block}.service.scaling.max_tasks", name)


if __name__ == "__main__":
    unittest.main()
