-- The first store of legal units and of what parcels belong to, and the PostGIS copies of the unit and complex
-- boundaries. The lakehouse holds them now (the place registry's ids and bridge, gold.administrative_boundary,
-- gold.industrial_complex_boundary) and nothing here writes or reads these.
-- This file counts first: one row stops the deploy with the table's name and its count, and nothing is dropped. No
-- CASCADE: an object this file did not foresee stops it too.

LOCK TABLE serving_postgis.administrative_unit_boundary_publication,
    serving_postgis.industrial_complex_boundary_publication,
    catalog.parcel_administrative_unit,
    catalog.parcel_identifier,
    catalog.administrative_unit_identifier,
    catalog.administrative_unit_parent,
    catalog.administrative_unit_transition,
    catalog.administrative_unit,
    catalog.administrative_boundary_revision
    IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    held text;
BEGIN
    SELECT string_agg(format('%s=%s', name, rows), ' ' ORDER BY name) INTO held
    FROM (
        SELECT 'administrative_unit_boundary_publication' AS name, count(*) AS rows FROM serving_postgis.administrative_unit_boundary_publication
        UNION ALL SELECT 'industrial_complex_boundary_publication', count(*) FROM serving_postgis.industrial_complex_boundary_publication
        UNION ALL SELECT 'parcel_administrative_unit', count(*) FROM catalog.parcel_administrative_unit
        UNION ALL SELECT 'parcel_identifier', count(*) FROM catalog.parcel_identifier
        UNION ALL SELECT 'administrative_unit_identifier', count(*) FROM catalog.administrative_unit_identifier
        UNION ALL SELECT 'administrative_unit_parent', count(*) FROM catalog.administrative_unit_parent
        UNION ALL SELECT 'administrative_unit_transition', count(*) FROM catalog.administrative_unit_transition
        UNION ALL SELECT 'administrative_unit', count(*) FROM catalog.administrative_unit
        -- The one row a migration put in is not counted.
        UNION ALL SELECT 'administrative_boundary_revision', greatest(count(*) - 1, 0)
            FROM catalog.administrative_boundary_revision
        UNION ALL SELECT 'publication_revision naming a boundary revision', count(*)
            FROM catalog.publication_revision WHERE derived_from_administrative_revision IS NOT NULL
    ) AS counted
    WHERE rows > 0;
    IF held IS NOT NULL THEN
        RAISE EXCEPTION 'tables to drop still hold rows: %', held;
    END IF;
END
$$;

-- squawk-ignore ban-drop-view
DROP VIEW serving_postgis.administrative_unit_boundary_current;
-- squawk-ignore ban-drop-view
DROP VIEW serving_postgis.industrial_complex_boundary_current;
-- The column stays a release longer, empty: the release before this one names it in its INSERT.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.publication_revision DROP CONSTRAINT publication_revision_administrative_lineage_fkey;

-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.administrative_unit_boundary_publication;
-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.industrial_complex_boundary_publication;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_administrative_unit;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_identifier;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.administrative_unit_identifier;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.administrative_unit_parent;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.administrative_unit_transition;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.administrative_unit;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.administrative_boundary_revision;

-- Only the triggers of the tables dropped above called these.
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.reject_administrative_boundary_publication_mutation();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.validate_temporal_revision_snapshot();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.validate_parcel_administrative_unit_kind();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.validate_administrative_unit_parent();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.prevent_administrative_unit_transition_cycle();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.protect_administrative_unit_identity();
