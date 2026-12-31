"""Only the member service's role reaches the schema member, and it reaches nothing else but the view of the listing service's version events. The one other role there is the erasure run's, which deletes a left member's erasable rows and does nothing
else (config/privacy-retention.contract.json), and the old Gongzzang members' import's, which only adds the members it
maps (config/gongzzang-member-import.contract.json).

What failing this prevents: a lane run, the staff console or the listing service reading a person's
name, e-mail or phone because a grant file or a migration gave its role a right on the member schema; or the member
service's role reaching data beyond the roster it joins.
"""

import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
GRANT_FILES = [PLATFORM / "infra" / "compose" / "grant-foundation-runtime.sql",
               PLATFORM / "infra" / "aws-base" / "foundation-runtime-grants-aws.sql",
               *sorted((PLATFORM / "migrations").glob("*.sql"))]
MEMBER_ROLE = "foundation_member"
ERASE_ROLE = "foundation_member_erase"
# The platform's one audit log: each service adds a row through the door, and reads, changes and removes none.
AUDIT_DOOR = ("FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, "
              "text, text, text, jsonb, jsonb, text, text, text, text, text, uuid, text)")
AUDITED_ROLES = ("foundation_listing, foundation_listing_eraser, foundation_listing_holder, foundation_member, "
                 "foundation_member_erase, foundation_member_import")
AUDIT_GRANTS = {f"GRANT USAGE ON SCHEMA audit TO {AUDITED_ROLES}", f"GRANT EXECUTE ON {AUDIT_DOOR} TO {AUDITED_ROLES}"}
# The erasure run reads who left, appends a leaving a restore took back (and its audit event), and deletes the rows of
# the kinds erased on leaving and the kept kinds past their period (rejoin checks, consents). It rewrites nothing but that
# a leaving ends the member's requests for help buying.
ERASE_GRANTS = {
    "GRANT USAGE ON SCHEMA member TO foundation_member_erase",
    "GRANT SELECT ON TABLE member.member TO foundation_member_erase",
    "GRANT SELECT, INSERT ON TABLE member.member_version TO foundation_member_erase",
    "GRANT SELECT, INSERT, DELETE ON TABLE member.left_identity TO foundation_member_erase",
    "GRANT SELECT, DELETE ON TABLE member.consent TO foundation_member_erase",
    "GRANT SELECT ON TABLE member.claim_decision, member.document_reading TO foundation_member_erase",
    *AUDIT_GRANTS,
    "GRANT EXECUTE ON FUNCTION member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, "
    "text, text, text, jsonb, jsonb, text, text, text, text, text, uuid) TO foundation_member_erase",
    "GRANT SELECT, DELETE ON TABLE member.contact_version, member.interest_version, member.notification, "
    "member.membership_version, member.identity_verification, member.refused_attempt, "
    "member.claim, member.document, member.listing_document, "
    "member.member_suspension, member.gongzzang_import, member.deal_request, "
    "member.conversation_message, member.alias, member.paper_statement, member.access_record, "
    "member.conversation_photo, member.conversation_report, member.conversation_report_memo, member.saved_reply, member.wrong_password "
    "TO foundation_member_erase",
    "GRANT UPDATE (version, status, end_reason, ended_at) ON TABLE member.deal_request TO foundation_member_erase",
    "GRANT INSERT ON TABLE member.deal_request_step TO foundation_member_erase",
    "GRANT SELECT ON TABLE member.conversation TO foundation_member_erase",
    "GRANT SELECT ON TABLE member.conversation_report_decision TO foundation_member_erase",
    # Which of a member's papers are for a listing that closed, and when it did.
    "GRANT USAGE ON SCHEMA listing TO foundation_member, foundation_member_erase",
    "GRANT SELECT ON TABLE listing.listing_of TO foundation_member_erase",
}
# How a claim stands (each move is a row of claim_decision too) and what is written in one the tax office has not answered for, when a paper's file was stored, a reading's start and
# finish, when a notification was read, how far the news of listings is told, and how a request for help buying and what
# was sent for it stand (each move is a row of deal_request_step), how a conversation stands, when a message was taken
# back, how a visit its two sides agree to stands, how many wrong passwords came lately and when a password was set, what a member is called in one, what they or an
# agent often write, and a corporation's number, written once. All else is only added to.
MEMBER_REWRITES = {
    "GRANT UPDATE (corporate_registration_number) ON TABLE member.organization TO foundation_member",
    "GRANT UPDATE (read_to, read_at) ON TABLE member.listing_news TO foundation_member",
    "GRANT UPDATE (read_at) ON TABLE member.notification TO foundation_member",
    "GRANT UPDATE (state, state_reason, organization_id, power_of_attorney_id, seal_certificate_id, certificate_id, opened_on, "
    "trade_name, address, address_unit, sector, item, corporate_registration_number, representative_name, unconfirmed, "
    "pnu, place_id, unresolved_reason, placed_at, ask_again_at) ON TABLE member.claim TO foundation_member",
    "GRANT UPDATE (stored_at) ON TABLE member.document TO foundation_member",
    "GRANT INSERT, UPDATE (minute_from, in_minute, day_from, in_day) ON TABLE member.wrong_password TO foundation_member",
    "GRANT UPDATE (password_set_at) ON TABLE member.member TO foundation_member",
    "GRANT UPDATE (started_at, finished_at, pages, unread_fields, unread_reason, waits_for, rules, held, read_values, address) "
    "ON TABLE member.document_reading TO foundation_member",
    "GRANT UPDATE (version, purpose, conditions, listing_id, status, end_reason, assigned_to, next_contact_on, settle_on, worked_at, ended_at, "
    "notice_version, terms_id, confirmed_on, asked_at, lapses_on) ON TABLE member.deal_request TO foundation_member",
    "GRANT UPDATE (sent, sent_at, seen_at, answer, answered_at, by_member) ON TABLE member.deal_offer TO foundation_member",
    "GRANT UPDATE (holder_organization_id, seeker_organization_id, last_number, seeker_read, holder_read, closed_by, blocked_by_seeker, "
    "blocked_by_holder, stirred_at, rung_at) ON TABLE member.conversation TO foundation_member",
    "GRANT UPDATE (name) ON TABLE member.alias TO foundation_member",
    "GRANT UPDATE (texts) ON TABLE member.saved_reply, member.staff_saved_reply TO foundation_member",
    "GRANT UPDATE (message_id, place) ON TABLE member.conversation_photo TO foundation_member",
    "GRANT UPDATE (unsent_at) ON TABLE member.conversation_message TO foundation_member",
    "GRANT UPDATE (state, agreed_at, told_day_at, told_hour_at) ON TABLE member.conversation_visit TO foundation_member",
}
IMPORT_ROLE = "foundation_member_import"
# The old Gongzzang members' import adds the members it maps and what changes of them, and rewrites nothing but that a
# leaving ends the member's requests for help buying.
IMPORT_GRANTS = {
    "GRANT USAGE ON SCHEMA member TO foundation_member_import",
    "GRANT SELECT ON TABLE member.contact TO foundation_member_import",
    "GRANT SELECT ON TABLE member.member_current, member.contact_current TO foundation_member_import",
    "GRANT SELECT, INSERT ON TABLE member.member, member.member_version, member.contact_version, "
    "member.identity_verification, member.identity_record, member.gongzzang_import TO foundation_member_import",
    "GRANT SELECT, UPDATE (version, status, end_reason, ended_at) ON TABLE member.deal_request TO foundation_member_import",
    "GRANT INSERT ON TABLE member.deal_request_step TO foundation_member_import",
    # Their offices (owner 2026-12-21): the roster read, an office or business and a membership version added.
    "GRANT SELECT ON TABLE member.real_estate_broker_member, member.real_estate_broker_office, "
    "member.membership_current TO foundation_member_import",
    "GRANT SELECT, INSERT ON TABLE member.organization, member.workplace, member.membership_version TO foundation_member_import",
    "GRANT UPDATE (corporate_registration_number) ON TABLE member.organization TO foundation_member_import",
    # Their old document photos (owner 2026-12-21).
    "GRANT SELECT, INSERT ON TABLE member.document, member.document_reading TO foundation_member_import",
    # The old listings' owners: one function appends them, and no listing table is read or written.
    "GRANT SELECT ON TABLE member.organization_standing, member.organization_open TO foundation_member_import",
    "GRANT USAGE ON SCHEMA listing TO foundation_member_import",
    "GRANT EXECUTE ON FUNCTION listing.old_listing_gets_its_owner(uuid, uuid, uuid, uuid) TO foundation_member_import",
    *AUDIT_GRANTS,
    "GRANT EXECUTE ON FUNCTION member.audit(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, "
    "text, text, text, jsonb, jsonb, text, text, text, text, text, uuid) TO foundation_member_import",
}
RESTORE_CHECK_ROLE = "platform_admin"
# The monthly restore check opens the canary member's contact in a restored copy as the master login: the canary's row
# through one SECURITY DEFINER function, no table.
RESTORE_CHECK_GRANTS = {
    "GRANT USAGE ON SCHEMA member TO platform_admin",
    "GRANT EXECUTE ON FUNCTION member.canary_contact() TO platform_admin",
}
# What the member role holds outside the schema member: the views the listing schema makes for it, whose a listing is,
# what a review said of it, what a report's decision did, what may be sent to a member, whom one may write to about it,
# what a conversation says of it, whose number an agent may be given for it and whether its owner takes no brokerage for
# it, and no listing itself.
OUTSIDE = {"SCHEMA audit", AUDIT_DOOR, "SCHEMA listing", "TABLE listing.listing_of, listing.review_news, listing.report_news, listing.offer, "
           "listing.contactable, listing.spoken_of, listing.seller_to_call, "
           "listing.direct_only, listing.put_in_charge, listing.to_entrust, listing.entrusted, listing.entrust_news, "
           "listing.proposed, listing.validity_news, listing.removal_news, listing.lifted_news",
           # Given again by the migration that made it again.
           "listing.lifted_news"}
RUNTIME_ROLE = "foundation_api"
ROSTER_ROLE = "foundation_broker_roster"
# The code server's observer executes the head of the addresses members gave (collect.observed_sources business_claims)
# and reads no address.
OBSERVER_ROLE = "foundation_operator_requests"
OBSERVER_GRANTS = {
    "GRANT USAGE ON SCHEMA member TO foundation_operator_requests",
    "GRANT EXECUTE ON FUNCTION member.address_head() TO foundation_operator_requests",
}
# The roster lane, which runs as the runtime role, loads the member service's copy of the broker roster; nothing else.
RUNTIME_GRANTS = {
    "GRANT USAGE ON SCHEMA member TO foundation_api",
    "GRANT SELECT, INSERT, UPDATE ON TABLE member.real_estate_broker_office, member.real_estate_broker_member, "
    "member.real_estate_broker_lookup_load TO foundation_api",
    "GRANT USAGE ON SEQUENCE member.real_estate_broker_lookup_load_id_seq TO foundation_api",
    "GRANT SELECT, INSERT ON TABLE member.roster_gap TO foundation_api",
    "GRANT SELECT, INSERT, DELETE ON TABLE member.place_redirect TO foundation_api",
    "GRANT SELECT (claim_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at) "
    "ON TABLE member.claim TO foundation_api",
    "GRANT SELECT (reading_id, address, recorded_at, placed_at), UPDATE (pnu, place_id, unresolved_reason, placed_at) "
    "ON TABLE member.document_reading TO foundation_api",
}
ROSTER_GRANTS = {statement.replace(RUNTIME_ROLE, ROSTER_ROLE) for statement in RUNTIME_GRANTS}

# What each listing role reads of the members: who asks and whom they list for, whether an owner and an organization may
# act now, and which organization is over. No name, no phone, no paper.
LISTING_GRANTS = {role: {f"GRANT {held} TO {role}" for held in ("USAGE ON SCHEMA member", *reads)} for role, reads in {
    "foundation_listing": (
        "SELECT (member_id, zitadel_sub, version, left_at, suspended_until) ON TABLE member.member",
        "SELECT (member_id) ON TABLE member.acting_member",
        "SELECT (organization_id, member_id, kind, role, joined_at) ON TABLE member.membership_current",
        "SELECT (organization_id) ON TABLE member.organization_open",
        "SELECT (organization_id, standing) ON TABLE member.organization_standing",
        "SELECT (member_id, listing_id) ON TABLE member.shown_listing",
        "SELECT ON TABLE member.may_entrust",
        "SELECT ON TABLE member.office_lead",
        "SELECT (organization_id) ON TABLE member.deal_brokerage",
        "SELECT ON TABLE member.buyer_wants"),
    "foundation_listing_eraser": (
        "SELECT (member_id) ON TABLE member.acting_member",
        "SELECT (organization_id) ON TABLE member.organization_open"),
    "foundation_listing_holder": (
        "SELECT ON TABLE member.organization_ending",
        "SELECT (organization_id, member_id, role, joined_at) ON TABLE member.membership_current"),
}.items()}


GRANT = re.compile(r"\b(GRANT|ALTER\s+DEFAULT\s+PRIVILEGES)\b(.*?);", re.IGNORECASE | re.DOTALL)


def statements():
    """Every GRANT and ALTER DEFAULT PRIVILEGES statement of the grant files and migrations, comments left out."""
    for path in GRANT_FILES:
        text = re.sub(r"--[^\n]*", "", path.read_text(encoding="utf-8"))
        for match in GRANT.finditer(text):
            yield path.name, " ".join(match.group(0).split())


def grantees(statement):
    return {role.strip().lower() for role in re.split(r"\bTO\b", statement, flags=re.IGNORECASE)[-1].rstrip(";").split(",")}


def on_member(statement):
    return re.search(r"\b(SCHEMA\s+member\b|member\.)", statement, re.IGNORECASE) is not None


class TheMemberSchemaIsTheMemberRolesAlone(unittest.TestCase):
    def test_no_other_role_is_granted_anything_on_it(self):
        for name, statement in statements():
            if on_member(statement) and grantees(statement) not in (
                    {ERASE_ROLE}, {IMPORT_ROLE}, {RESTORE_CHECK_ROLE}, {RUNTIME_ROLE}, {ROSTER_ROLE}, {OBSERVER_ROLE},
                    *({role} for role in LISTING_GRANTS)):
                self.assertEqual(grantees(statement), {MEMBER_ROLE}, f"{name}: {statement}")

    def test_on_it_the_member_role_adds_and_writes_again_only_what_is_named(self):
        rewrites = {statement.rstrip(";") for _name, statement in statements()
                    if grantees(statement) == {MEMBER_ROLE} and "UPDATE" in statement}
        self.assertEqual(rewrites, MEMBER_REWRITES)
        for name, statement in statements():
            if on_member(statement) and grantees(statement) == {MEMBER_ROLE} and statement.rstrip(";") not in rewrites:
                # Its audit door appends an audit event, as INSERT does; the other two answer from its events, as SELECT does.
                self.assertRegex(statement, r"^GRANT ((USAGE|SELECT|INSERT) ON |"
                                            r"EXECUTE ON FUNCTION member\.(audit|seen_by_staff)\()",
                                 f"{name}: {statement}")

    def test_the_erasure_role_deletes_erasable_rows_and_holds_nothing_else(self):
        erase = {statement.rstrip(";") for _name, statement in statements() if ERASE_ROLE in grantees(statement)}
        self.assertEqual(erase, ERASE_GRANTS)

    def test_the_import_role_adds_its_members_and_holds_nothing_else(self):
        imported = {statement.rstrip(";") for _name, statement in statements() if IMPORT_ROLE in grantees(statement)}
        self.assertEqual(imported, IMPORT_GRANTS)

    def test_the_restore_check_reads_the_canary_alone(self):
        check = {statement.rstrip(";") for _name, statement in statements() if RESTORE_CHECK_ROLE in grantees(statement)
                 and on_member(statement)}
        self.assertEqual(check, RESTORE_CHECK_GRANTS)

    def test_the_runtime_role_loads_the_roster_alone(self):
        runtime = {statement.rstrip(";") for _name, statement in statements()
                   if RUNTIME_ROLE in grantees(statement) and on_member(statement)}
        self.assertEqual(runtime, RUNTIME_GRANTS)
        roster = {statement.rstrip(";") for _name, statement in statements() if ROSTER_ROLE in grantees(statement)}
        self.assertEqual(roster, ROSTER_GRANTS)

    def test_the_listing_roles_read_who_may_act_and_no_person(self):
        for role, granted in LISTING_GRANTS.items():
            held = {statement.rstrip(";") for _name, statement in statements()
                    if role in grantees(statement) and on_member(statement)}
            self.assertEqual(held, granted)

    def test_the_observer_executes_the_claims_head_alone(self):
        observer = {statement.rstrip(";") for _name, statement in statements()
                    if OBSERVER_ROLE in grantees(statement) and on_member(statement)}
        self.assertEqual(observer, OBSERVER_GRANTS)

    def test_the_member_role_is_granted_on_it(self):
        self.assertTrue(any(on_member(statement) and grantees(statement) == {MEMBER_ROLE}
                            for _name, statement in statements()))

    def test_outside_it_the_member_role_reads_the_listing_views_alone(self):
        outside = set()
        for _name, statement in statements():
            if MEMBER_ROLE in grantees(statement) and not on_member(statement):
                self.assertRegex(statement, r"^GRANT (USAGE|SELECT|EXECUTE) ON ", statement)
                outside.add(re.search(r" ON (.*?) TO ", statement).group(1))
        self.assertEqual(outside, OUTSIDE)


if __name__ == "__main__":
    unittest.main()
