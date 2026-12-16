-- The listing marker filter registry stores the filter catalog's object (SSOT item 4).
--
-- The filter's names and value rules live in one place,
-- crates/listing-domain/listing-filter-catalog.contract.json; the server validates a filter against
-- it before registering, so the table no longer spells the filter's keys. Hashes of the catalog
-- filter are `lst_filter_v2_`; rows registered before keep their `lst_filter_v1_` hash and read back
-- through the same catalog.

alter table listing_marker_filter_registry
    drop constraint listing_marker_filter_registry_hash_chk,
    drop constraint listing_marker_filter_registry_spec_shape_chk;

alter table listing_marker_filter_registry
    add constraint listing_marker_filter_registry_hash_chk
        check (
            filter_hash = 'all-active-v1'
            or filter_hash ~ '^lst_filter_v[12]_[0-9a-f]{64}$'
        ),
    add constraint listing_marker_filter_registry_spec_shape_chk
        check (jsonb_typeof(spec) = 'object');
