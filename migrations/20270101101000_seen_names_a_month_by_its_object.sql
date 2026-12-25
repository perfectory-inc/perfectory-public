-- An object of lines keeps no file id in the ledger, only in its key: <file id>--sha256-<the bytes>.gz. A dataset that lands
-- a month at a time (the 실거래가 API) is seen by that name; an object whose key carries no digest keeps its whole key.
CREATE OR REPLACE VIEW collect.seen_in_bronze AS
SELECT source.slug AS source, held.item, held.fingerprint, held.run_id, held.seen_at
  FROM (
        SELECT source_catalog_id,
               coalesce(provider_file_id || coalesce('-' || to_char(provider_updated_at, 'YYYYMMDD'), ''),
                        request_params ->> 'pass',
                        substring(object_key FROM '([^/]+)--sha256-[0-9a-f]{64}[^/]*$'),
                        object_key) AS item,
               checksum_sha256 AS fingerprint,
               ingestion_run_id AS run_id,
               collected_at AS seen_at
          FROM catalog.bronze_object
        UNION
        SELECT source_catalog_id,
               coalesce((prior_row ->> 'provider_file_id')
                            || coalesce('-' || replace(prior_row ->> 'provider_updated_at', '-', ''), ''),
                        prior_row -> 'request_params' ->> 'pass'),
               prior_row ->> 'checksum_sha256',
               (prior_row ->> 'ingestion_run_id')::uuid,
               (prior_row ->> 'collected_at')::timestamptz
          FROM catalog.bronze_object_version
       ) AS held
  JOIN catalog.source_catalog AS source ON source.id = held.source_catalog_id
 WHERE held.item IS NOT NULL;
