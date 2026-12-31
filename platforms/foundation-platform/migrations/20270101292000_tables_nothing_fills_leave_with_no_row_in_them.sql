-- Tables no code reads or writes: what was planned for an industrial complex and never filled, the lakehouse's first
-- registry (the Iceberg catalog holds it), the first tile manifest, the job queue Dagster took over and the ledger of edits
-- made by hand to a parcel or a complex, which no screen makes any more.
-- Staff may have put a row in by hand, so this file counts first: one row stops the deploy with the table's name and its
-- count, and nothing is dropped. No CASCADE: an object this file did not foresee stops it too.

LOCK TABLE catalog.notice_attachment,
    catalog.complex_notice,
    catalog.complex_attachment,
    catalog.spatial_layer,
    catalog.blueprint,
    catalog.digital_twin_asset,
    catalog.parcel_industry_assignment,
    catalog.allowed_industry,
    catalog.industry_group_member,
    catalog.industry_group,
    catalog.manufacturer,
    catalog.lakehouse_access_policy,
    catalog.lakehouse_lineage_edge,
    catalog.lakehouse_quality_check,
    catalog.lakehouse_object_artifact,
    catalog.lakehouse_dataset_version,
    catalog.lakehouse_data_asset,
    catalog.lakehouse_batch_run,
    catalog.lakehouse_storage_namespace,
    catalog.vector_tile_artifact_source_file_asset,
    catalog.vector_tile_artifact,
    catalog.vector_tile_manifest,
    catalog.vector_tile_refresh_observation,
    catalog.collection_job,
    catalog.catalog_edit
    IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    held text;
BEGIN
    SELECT string_agg(format('%s=%s', name, rows), ' ' ORDER BY name) INTO held
    FROM (
        SELECT 'notice_attachment' AS name, count(*) AS rows FROM catalog.notice_attachment
        UNION ALL SELECT 'complex_notice', count(*) FROM catalog.complex_notice
        UNION ALL SELECT 'complex_attachment', count(*) FROM catalog.complex_attachment
        UNION ALL SELECT 'spatial_layer', count(*) FROM catalog.spatial_layer
        UNION ALL SELECT 'blueprint', count(*) FROM catalog.blueprint
        UNION ALL SELECT 'digital_twin_asset', count(*) FROM catalog.digital_twin_asset
        UNION ALL SELECT 'parcel_industry_assignment', count(*) FROM catalog.parcel_industry_assignment
        UNION ALL SELECT 'allowed_industry', count(*) FROM catalog.allowed_industry
        UNION ALL SELECT 'industry_group_member', count(*) FROM catalog.industry_group_member
        UNION ALL SELECT 'industry_group', count(*) FROM catalog.industry_group
        UNION ALL SELECT 'manufacturer', count(*) FROM catalog.manufacturer
        UNION ALL SELECT 'lakehouse_access_policy', count(*) FROM catalog.lakehouse_access_policy
        UNION ALL SELECT 'lakehouse_lineage_edge', count(*) FROM catalog.lakehouse_lineage_edge
        UNION ALL SELECT 'lakehouse_quality_check', count(*) FROM catalog.lakehouse_quality_check
        UNION ALL SELECT 'lakehouse_object_artifact', count(*) FROM catalog.lakehouse_object_artifact
        UNION ALL SELECT 'lakehouse_dataset_version', count(*) FROM catalog.lakehouse_dataset_version
        UNION ALL SELECT 'lakehouse_data_asset', count(*) FROM catalog.lakehouse_data_asset
        UNION ALL SELECT 'lakehouse_batch_run', count(*) FROM catalog.lakehouse_batch_run
        -- The three rows a migration put in are not counted.
        UNION ALL SELECT 'lakehouse_storage_namespace', greatest(count(*) - 3, 0) FROM catalog.lakehouse_storage_namespace
        UNION ALL SELECT 'vector_tile_artifact_source_file_asset', count(*) FROM catalog.vector_tile_artifact_source_file_asset
        UNION ALL SELECT 'vector_tile_artifact', count(*) FROM catalog.vector_tile_artifact
        UNION ALL SELECT 'vector_tile_manifest', count(*) FROM catalog.vector_tile_manifest
        UNION ALL SELECT 'vector_tile_refresh_observation', count(*) FROM catalog.vector_tile_refresh_observation
        -- The queue's finished jobs of the building register's first load are not counted: nothing in them is left to do.
        UNION ALL SELECT 'collection_job', count(*) FROM catalog.collection_job
            WHERE NOT (provider = 'hub.go.kr' AND endpoint_slug = 'hub-building-building_register_main'
                AND state = 'completed' AND created_at < '2026-12-03 00:00:00+00')
        UNION ALL SELECT 'catalog_edit', count(*) FROM catalog.catalog_edit
    ) AS counted
    WHERE rows > 0;
    IF held IS NOT NULL THEN
        RAISE EXCEPTION 'tables to drop still hold rows: %', held;
    END IF;
END
$$;

-- squawk-ignore ban-drop-table
DROP TABLE catalog.notice_attachment;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.complex_notice;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.complex_attachment;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.spatial_layer;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.blueprint;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.digital_twin_asset;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_industry_assignment;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.allowed_industry;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.industry_group_member;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.industry_group;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.manufacturer;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_access_policy;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_lineage_edge;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_quality_check;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_object_artifact;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_dataset_version;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_data_asset;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_batch_run;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.lakehouse_storage_namespace;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.vector_tile_artifact_source_file_asset;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.vector_tile_artifact;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.vector_tile_manifest;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.vector_tile_refresh_observation;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.collection_job;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.catalog_edit;
