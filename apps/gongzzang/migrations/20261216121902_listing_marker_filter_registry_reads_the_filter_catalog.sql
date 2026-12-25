-- The listing marker filter registry stores the filter catalog's object (SSOT item 4).
--
-- The filter's names and value rules live in one place,
-- crates/listing-domain/listing-filter-catalog.contract.json; the server validates a filter against
-- it before registering, so the table no longer spells the filter's keys. A filter's hash is
-- `lst_filter_v2_` over the catalog object. The registry is a hash -> filter cache the web fills
-- again on its next request, so the earlier `lst_filter_v1_` rows go: before launch there is one
-- hash scheme, not two side by side. The old CHECKs go first: the kept row's
-- new `{}` spec breaks the old shape check.

alter table listing_marker_filter_registry
    drop constraint listing_marker_filter_registry_hash_chk,
    drop constraint listing_marker_filter_registry_spec_shape_chk;

delete from listing_marker_filter_registry
where filter_hash <> 'all-active-v1';

update listing_marker_filter_registry
set spec = '{}'::jsonb
where filter_hash = 'all-active-v1';

alter table listing_marker_filter_registry
    add constraint listing_marker_filter_registry_hash_chk
        check (
            filter_hash = 'all-active-v1'
            or filter_hash ~ '^lst_filter_v2_[0-9a-f]{64}$'
        ),
    add constraint listing_marker_filter_registry_spec_shape_chk
        check (jsonb_typeof(spec) = 'object');
