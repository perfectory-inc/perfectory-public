-- The AWS staff task's foundation-api connects as its own role foundation_staff (root ADR-0282 2026-12-11 addendum, W130d):
-- on AWS every lane run connects as the runtime role foundation_api, and a run-now row in catalog.operator_action
-- now starts a lane job (the code location's sensor operator_run_now), so only the console's role may insert one
-- (infra/aws/foundation-runtime-grants-aws.sql). Its rows' audit events are written under the console's sources,
-- whose writer is checked by session_user (audit.record, root ADR-0569 §3): the same sources, one more writer.
-- Additive: on the data host, where no role of this name logs in, nothing changes.
INSERT INTO audit.source (source, writer_role, verifies_actor) VALUES
    ('dawneer', 'foundation_staff', true),
    ('audit', 'foundation_staff', true)
ON CONFLICT DO NOTHING;
