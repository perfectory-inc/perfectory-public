-- No source says which parcels belong to an industrial complex: the file the table was made for (sandan_parcel) names
-- neither a PNU nor a lot number, so nothing wrote or read it since. Where a parcel stands is worked out from the
-- complexes' boundaries when a place is asked for (the data API's enclosing_complex_id).

DO $$
BEGIN
    IF EXISTS (SELECT FROM catalog.parcel_complex_membership) THEN
        RAISE EXCEPTION 'catalog.parcel_complex_membership holds rows: look at who wrote them before dropping it';
    END IF;
END;
$$;

-- squawk-ignore ban-drop-view -- nothing reads it
DROP VIEW catalog.parcel_current_complex;
-- squawk-ignore ban-drop-table -- empty, or the block above stops this migration
DROP TABLE catalog.parcel_complex_membership;
