-- The listing service's write audit (root ADR-0658 §7): every write appends its version and one audit event in the
-- same transaction, as the new source `listing`, which only the listing service's role writes and which verifies its
-- actor (the caller's token is verified before the write). The role's EXECUTE on audit.append and its INSERT on the
-- versions and their outbox events are in the AWS grants (infra/aws/foundation-runtime-grants-aws.sql);
-- config/audit-events.contract.json lists the same source and its actions.
-- Additive: no row the old check accepted is refused.

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES
    ('listing', 'foundation_listing', true);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws', 'member', 'listing')) NOT VALID;
