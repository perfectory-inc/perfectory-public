-- The member service's read audit (root ADR-0664 §5): every answer that returns a person's values writes one
-- audit event in the read's own transaction, as the new source `member`, which only the member service's role
-- writes and which verifies its actor (the member's token is verified before the read). The role's EXECUTE on
-- audit.append is in the AWS grants (infra/aws/foundation-runtime-grants-aws.sql); config/audit-events.contract.json
-- lists the same source and its action.
-- Additive: no row the old check accepted is refused.

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES
    ('member', 'foundation_member', true);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws', 'member')) NOT VALID;
