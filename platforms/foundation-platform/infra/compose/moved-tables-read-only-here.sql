-- The catalog tables whose writer moved to AWS are read-only on this host (root ADR-0635; coordinator
-- 2026-12-03, decision A; its 2026-12-04 addendum, W130).
--
-- Their rows go once to the AWS ledger through the host's Bronze ledger export (the publisher's table_move.rs).
-- Dawneer stays on this host until the staff plane moves, so foundation-api keeps reading these tables here and
-- writes none: a row written here would never reach AWS. The database refuses the write (`permission denied`).
-- Writes return when the staff plane moves to AWS and writes there.
--
-- - The lineage steward tables: the lineage stewardship run moved with the root switch S. foundation-api answers
--   the refusal as "read-only: stewardship moved to AWS".
-- - The industrial-complex canonical tables: their load (industrial_complex_canonical_load) runs on AWS. Dawneer
--   relays only reads of them (consoles/dawneer/server/src/relay.rs).
-- - The map tile publication ledger (root ADR-0618 2026-12-09 addendum, W135): the tile bakes run on AWS and
--   promote there. foundation-api's manifest reads answer from this frozen copy until the staff plane moves; its
--   promote and rollback are refused. The source records and file assets the move copies keep their write.
--
-- Host only: docker-compose.yml's foundation-runtime-grants runs it after grant-foundation-runtime.sql, whose
-- blanket grant it narrows on every deploy. The AWS ledger never runs it (infra/aws/foundation-database.tf runs
-- the grants file alone), since there foundation_api is the role the runs and the import write as. The list is
-- table_move.rs MOVES (orchestration/tests/test_table_move.py).
REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE
    catalog.lineage_review_item,
    catalog.lineage_review_claim,
    catalog.lineage_steward_decision,
    catalog.lineage_steward_approval,
    catalog.lineage_steward_fold,
    catalog.industrial_complex,
    catalog.industrial_complex_retired_id,
    catalog.vector_tile_publication_unit,
    catalog.publication_revision,
    catalog.vector_tile_release,
    catalog.vector_tile_release_layer,
    catalog.vector_tile_release_source_file_asset,
    catalog.vector_tile_runtime_manifest,
    catalog.vector_tile_runtime_manifest_unit,
    catalog.vector_tile_runtime_manifest_pointer
    FROM foundation_api;
