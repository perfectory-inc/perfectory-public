-- Root ADR-0413, ADR-0658 piece 5: the parcel marker anchor pipeline is gone. Its builders and
-- exports went with ADR-0413, gongzzang dropped its copied `parcel_marker_anchor` in
-- 20261218011639, and 23c876eb20 deleted the marker tile code, the last Rust that read these two
-- tables. Nothing writes or reads them; the tile proof fixture that seeded them went in
-- 9480b07909.
--
-- The anchors were derived from the parcel boundaries, never a source of truth. Their constraints
-- and indexes go with them. No view, function or trigger was made for them, and the only foreign
-- key into a table here is the anchor's own to its generation run, so the anchor goes first and
-- nothing is dropped with CASCADE: an object this file did not foresee stops the migration.

-- No running release reads either table: the last reader left in 23c876eb20, and no lane ran it.
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_marker_anchor;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_marker_anchor_generation_run;
