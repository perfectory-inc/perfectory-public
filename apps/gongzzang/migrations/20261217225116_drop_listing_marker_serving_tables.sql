-- Listings belong to the platform (root ADR-0658): the map, the list and their filter read the
-- platform's /v1/listings with a CQL2 filter. Gongzzang's own listing marker tiles, their filter
-- registry, overlays and dirty-tile queue are gone, so their tables go too. They held derived
-- serving state only (rebuilt from `listing` and `parcel_marker_anchor`), never a source of truth.
--
-- Everything these tables carried — constraints, indexes, the `all-active-v1` registry row and the
-- `listing_marker_state` grants — goes with the table. No function or trigger was made for them.

drop table listing_marker_dirty_tile_queue;
drop table listing_marker_delta_log;
drop table listing_marker_tombstone_log;
drop table listing_marker_filter_registry;
drop table listing_marker_state;
drop table listing_marker_projection;
