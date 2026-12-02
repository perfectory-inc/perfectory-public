-- The lineage steward tables are read-only on this host (root ADR-0635; coordinator 2026-12-03, decision A).
--
-- The lineage stewardship run moved to AWS with the root switch S, and with it the steward tables' rows:
-- the host's Bronze ledger export carries them once to the AWS ledger (the publisher's steward_ledger_move.rs).
-- Dawneer stays on this host until it moves too, so foundation-api keeps reading these tables here and writes
-- none: a claim, decision or approval written here would never reach the run. The database refuses the write
-- (`permission denied`), which foundation-api answers as "read-only: stewardship moved to AWS". Stewardship
-- writes return when Dawneer moves to AWS and writes there.
--
-- Host only: docker-compose.yml's foundation-runtime-grants runs it after grant-foundation-runtime.sql, whose
-- blanket grant it narrows on every deploy. The AWS ledger never runs it (infra/aws/foundation-database.tf runs
-- the grants file alone), since there foundation_api is the role the run and the import write as. The list is
-- steward_ledger_move.rs TABLES (orchestration/tests/test_steward_move.py).
REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE
    catalog.lineage_review_item,
    catalog.lineage_review_claim,
    catalog.lineage_steward_decision,
    catalog.lineage_steward_approval,
    catalog.lineage_steward_fold
    FROM foundation_api;
