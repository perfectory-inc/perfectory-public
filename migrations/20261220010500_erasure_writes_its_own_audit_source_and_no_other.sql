-- Erasure (config/privacy-retention.contract.json) writes its audit events as the new source `erasure`: the member
-- erasure role a leaving it appends again (member.leave), the listing erasure role a closing it makes (listing.erase).
-- A source of its own, never member's or listing's, so an erasure role cannot write an event that reads as the member
-- or listing service's. It acts for no caller (the daily erasure run), so it does not verify an actor. The roles'
-- EXECUTE on audit.append is in the AWS grants (infra/aws/foundation-runtime-grants-aws.sql);
-- config/audit-events.contract.json lists the same source, its writers and its actions.
-- Additive: no row the old check accepted is refused.

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES
    ('erasure', 'foundation_member_erase', false),
    ('erasure', 'foundation_listing_eraser', false);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws', 'member', 'listing', 'erasure')) NOT VALID;
