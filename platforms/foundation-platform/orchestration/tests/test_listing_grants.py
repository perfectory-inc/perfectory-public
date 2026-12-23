"""The listing service's role appends to the listing store and never rewrites it; only the
erasure role deletes, and only what erasure needs (config/privacy-retention.contract.json).

What failing this prevents: a grant file or a migration giving the listing role UPDATE or DELETE on a
version, an outbox event or the audit chain, so a listing's history could be rewritten without a version or an audit
event saying so.
"""

import re
import unittest

from test_member_grants import grantees, statements

# Which members and offices may act now, their ids alone (test_member_grants).
ACTING = {
    "SCHEMA member": "USAGE",
    "TABLE member.acting_member": "SELECT (member_id)",
    "TABLE member.acting_brokerage": "SELECT (brokerage_id)",
}
LISTING_ROLE = "foundation_listing"
# What the role holds: the store's read and append, a rejection's reason, the append of its outbox event, the reports'
# read and append with who is restricted, the day's photo uploads, and its own audit door.
HELD = {
    **ACTING,
    "SCHEMA listing": "USAGE",
    "TABLE listing.listing_version, listing.listing_current": "SELECT",
    "TABLE listing.rejection_reason": "SELECT",
    "TABLE listing.listing_version, listing.outbox_event": "INSERT",
    "TABLE listing.listing_report, listing.listing_report_decision": "SELECT, INSERT",
    "TABLE listing.posting_restriction": "SELECT",
    "TABLE listing.photo_upload": "SELECT, INSERT",
    "FUNCTION listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, "
    "text, jsonb, jsonb, text, text, text, text, text, uuid)": "EXECUTE",
}


ERASER_ROLE = "foundation_listing_eraser"
# The erasure role: closes a leaving owner's listings (a version, its outbox event, its audit event); it deletes only
# through the functions that remove a listing closed past its retention, a report decided past its own and the count of
# photo uploads.
ERASER_HELD = {
    **ACTING,
    "SCHEMA listing": "USAGE",
    "TABLE listing.listing_current": "SELECT",
    "TABLE listing.listing_version": "SELECT, INSERT",
    "TABLE listing.outbox_event": "INSERT",
    "FUNCTION listing.photos_past_retention(integer), listing.listings_past_retention(integer), "
    "listing.listing_reports_past_retention(integer), listing.photo_uploads_ended(uuid[])": "EXECUTE",
    "FUNCTION listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, "
    "text, jsonb, jsonb, text, text, text, text, text, uuid)": "EXECUTE",
}

HOLDER_ROLE = "foundation_listing_holder"
# The daily hold: reads which offices and businesses list and appends a pause or a resume (a version, its outbox event,
# its audit event); it deletes nothing and calls no retention function.
HOLDER_HELD = {
    "SCHEMA listing": "USAGE",
    "TABLE listing.listing_current": "SELECT",
    "TABLE listing.listing_version": "SELECT, INSERT",
    "TABLE listing.outbox_event": "INSERT",
    "FUNCTION listing.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, "
    "text, jsonb, jsonb, text, text, text, text, text, uuid)": "EXECUTE",
}


def held_by(role):
    held = {}
    for name, statement in statements():
        if role in grantees(statement) and statement.upper().startswith("GRANT"):
            found = re.search(r"^GRANT (.*?) ON (.*?) TO ", statement)
            assert found is not None, f"{name}: {statement}"
            held[found.group(2)] = found.group(1)
    return held


class TheListingRoleAppendsAndNeverRewrites(unittest.TestCase):
    def test_it_holds_the_store_s_append_and_its_audit_door_alone(self):
        self.assertEqual(held_by(LISTING_ROLE), HELD)

    def test_the_erasure_role_holds_what_erasure_needs_alone(self):
        self.assertEqual(held_by(ERASER_ROLE), ERASER_HELD)

    def test_the_hold_role_holds_what_the_daily_hold_needs_alone(self):
        self.assertEqual(held_by(HOLDER_ROLE), HOLDER_HELD)


if __name__ == "__main__":
    unittest.main()
