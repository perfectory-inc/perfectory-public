-- The audit chain's AWS sources (root ADR-0642 §2): CloudTrail's record of changes made by people and CI in
-- the platform account, read by the AWS import asset as the importer. A new source `aws` that verifies its
-- actor (AWS signs the identity it records), and the actor shapes AWS names:
--   aws-sso:<identity store user id>   a person through IAM Identity Center (userIdentity.onBehalfOf.userId)
--   aws-role:<role name>/<session>      a role session: CI (its session names its run) or the organization's
--                                       access role
--   aws-user:<user name>                an IAM user
--   aws-root:<account id>               the account's root
-- GitHub's merged pull requests (`github.pull_request_merged`) and the AWS deploys (`deploy.*`) need no new
-- source: `github` and `deploy` exist (ADR-0569 §6). config/audit-events.contract.json lists the same words.
-- Additive: no row the old checks accepted is refused.

INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES
    ('aws', 'foundation_audit_importer', true);

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_source_check,
    ADD CONSTRAINT event_source_check
        CHECK (source IN ('dawneer', 'audit', 'github', 'merge_queue', 'deploy', 'host_command', 'repo_settings',
                          'identity', 'aws')) NOT VALID;

-- A widening, not a contract step: every row the old check accepted, this one accepts.
-- squawk-ignore ban-drop-constraint
ALTER TABLE audit.event DROP CONSTRAINT event_actor_external_check,
    ADD CONSTRAINT event_actor_external_check
        CHECK (actor_external ~ '^(github:[0-9]+|unix:[0-9]+@[a-z0-9-]+|github-app:[0-9]+|aws-sso:[0-9a-f-]{10,64}|aws-role:[A-Za-z0-9+=,.@_-]{1,64}/[A-Za-z0-9+=,.@_-]{2,64}|aws-user:[A-Za-z0-9+=,.@_-]{1,64}|aws-root:[0-9]{12})$') NOT VALID;
