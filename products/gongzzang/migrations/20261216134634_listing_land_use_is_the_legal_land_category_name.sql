-- A listing's land-use copy holds the 지목's legal name (SSOT item 14).
--
-- The 28 categories live in one table, platforms/foundation-platform/config/land-categories.contract.json;
-- gongzzang's LandUseType reads it. The earlier copy held one of nine English buckets, eight of
-- them a single 지목; those become the legal name. 'other' named no category, so it is cleared and
-- the parcel refresh refills it with the real one.

update listing
set parcel_land_use_type = case parcel_land_use_type
        when 'building' then '대'
        when 'field' then '전'
        when 'paddy' then '답'
        when 'forest' then '임야'
        when 'factory_site' then '공장용지'
        when 'warehouse_site' then '창고용지'
        when 'road' then '도로'
        when 'park' then '공원'
    end
where parcel_land_use_type is not null;
