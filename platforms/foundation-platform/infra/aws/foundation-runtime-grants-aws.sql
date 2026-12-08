-- What the AWS ledger's publisher role writes beyond the runtime role (root ADR-0618 2026-12-09 addendum 2, W135).
--
-- The shared grants file (infra/compose/grant-foundation-runtime.sql) takes the revision ledgers' writes from the
-- runtime role foundation_api, which every run on AWS and, once the staff plane moves, foundation-api connect as.
-- The tile bakes insert a publication revision with each new release, and the ledger import moves the tile
-- publication ledger's revisions: both connect as foundation_publisher (foundation-bootstrap.sql: a member of the
-- runtime role, inheriting its rights), which alone gets the INSERT. The revisions' trigger
-- (publication_revision_publisher_only) still refuses every UPDATE and DELETE and an INSERT outside a publisher
-- transaction.
--
-- AWS only: the migrate task's grants step runs it after the shared file; the host never does.
GRANT INSERT ON TABLE catalog.publication_revision TO foundation_publisher;

-- The ledger import copies the PostGIS projection loads the tile releases name (config/table-moves.contract.json
-- vector-tile-projection-load, W135): the shared file takes that table's write from the runtime role too.
GRANT INSERT ON TABLE serving_postgis.spatial_projection_load TO foundation_publisher;
