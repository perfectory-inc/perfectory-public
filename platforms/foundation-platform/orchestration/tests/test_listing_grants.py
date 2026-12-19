"""The listing service's role appends to the listing store and never rewrites it (root ADR-0658 §4, §7).

What failing this prevents (root ADR-0001): a grant file or a migration giving the listing role UPDATE or DELETE on a
version, an outbox event or the audit chain, so a listing's history could be rewritten without a version or an audit
event saying so.
"""

import re
import unittest

from test_member_grants import grantees, statements

LISTING_ROLE = "foundation_listing"
# What the role holds: the store's read and append, the append of its outbox event, and the audit chain's door.
HELD = {
    "SCHEMA listing": "USAGE",
    "TABLE listing.listing_version, listing.listing_current": "SELECT",
    "TABLE listing.listing_version": "INSERT",
    "SCHEMA catalog": "USAGE",
    "TABLE catalog.outbox_event": "INSERT",
    "SCHEMA audit": "USAGE",
    "FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, "
    "text, jsonb, jsonb, text, text, text, text, text, uuid)": "EXECUTE",
}


class TheListingRoleAppendsAndNeverRewrites(unittest.TestCase):
    def test_it_holds_the_store_s_append_and_the_audit_door_alone(self):
        held = {}
        for name, statement in statements():
            if LISTING_ROLE in grantees(statement) and statement.upper().startswith("GRANT"):
                found = re.search(r"^GRANT (.*?) ON (.*?) TO ", statement)
                self.assertIsNotNone(found, f"{name}: {statement}")
                held[found.group(2)] = found.group(1)
        self.assertEqual(held, HELD)


if __name__ == "__main__":
    unittest.main()
