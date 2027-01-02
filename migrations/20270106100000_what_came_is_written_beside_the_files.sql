-- What each source gave is written beside the files it gave, a small file each time something came or was said
-- (bronze/source=<source>/received/<record>.json). These tables are the index of those files, made again from them alone.

-- One line of one record.
CREATE TABLE collect.received (
    source text NOT NULL,
    -- The record's own name: when it was written, to the microsecond, and the run that wrote it.
    record text COLLATE "C" NOT NULL,
    line integer NOT NULL,
    -- The provider's own name of one thing it gives, and what tells this version of it from another. A file that holds
    -- many answers is none of them: they are counted from it into collect.known.
    item text,
    now text,
    -- The file that came. A word alone has none.
    object_key text,
    sha256 text,
    bytes bigint,
    -- None of a file that was left without a record, as nothing else is known of it.
    content_type text,
    -- The day the provider says the file is of.
    day date,
    -- What else it said.
    said jsonb NOT NULL DEFAULT '{}',
    run uuid,
    -- When the run that received it started, and when it was written down; of a file that was left without a record, when the
    -- store got it, both.
    collected_at timestamptz NOT NULL,
    landed_at timestamptz NOT NULL,
    -- What the next upload takes the place of: the key less its digest. An edition the provider keeps beside the newer
    -- ones takes no other's place.
    file text GENERATED ALWAYS AS (
        CASE WHEN said ->> 'earlier_edition' = 'true' OR said ->> 'edition_year' IS NOT NULL THEN object_key
             ELSE regexp_replace(object_key, '--sha256-[0-9a-f]{64}', '') END) STORED,
    -- The version of the rule its answers were counted by; none while they are not, or when it holds none.
    counted smallint,
    CONSTRAINT received_pkey PRIMARY KEY (source, record, line),
    CONSTRAINT received_names_check CHECK (source <> '' AND record <> '' AND item <> '' AND now <> '' AND object_key <> ''),
    CONSTRAINT received_item_check CHECK ((item IS NULL) = (now IS NULL)),
    CONSTRAINT received_object_check CHECK (num_nulls(object_key, sha256, bytes) IN (0, 3)
                                              AND (content_type IS NULL OR object_key IS NOT NULL)),
    CONSTRAINT received_something_check CHECK (num_nonnulls(item, object_key, said ->> 'replaced_key') > 0)
);

-- The last word of each item: what a run asks before it asks the provider.
CREATE TABLE collect.known (
    source text NOT NULL,
    item text NOT NULL,
    now text NOT NULL,
    -- When the run that heard it started.
    at timestamptz NOT NULL,
    -- The line of collect.received it is from.
    record text COLLATE "C" NOT NULL,
    line integer NOT NULL,
    CONSTRAINT known_pkey PRIMARY KEY (source, item),
    CONSTRAINT known_names_check CHECK (item <> '' AND now <> '')
);

-- The files a load reads, one row each time one took another's place. A file that came back after another had taken its
-- place is loaded again, so what a load remembers of it is not its key alone.
CREATE VIEW collect.landed AS
SELECT source, record, line, item, object_key,
       CASE WHEN turn = 1 THEN object_key ELSE object_key || '#' || record END AS landing,
       file, sha256, bytes, content_type, day, said, run, collected_at, landed_at
  FROM (SELECT received.*,
               lag(object_key) OVER (PARTITION BY source, file ORDER BY record, line) AS before,
               row_number() OVER (PARTITION BY source, object_key ORDER BY record, line) AS turn
          FROM collect.received
         WHERE object_key IS NOT NULL) AS held
 WHERE before IS DISTINCT FROM object_key;

-- What is inside a ZIP, read once from the end of the file.
CREATE TABLE collect.zip (
    object_key text NOT NULL,
    outcome text NOT NULL,
    members text[],
    detail text,
    measured_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT zip_pkey PRIMARY KEY (object_key),
    CONSTRAINT zip_outcome_check CHECK (outcome IN ('zip', 'not_zip', 'unreadable')),
    CONSTRAINT zip_members_check CHECK ((outcome = 'zip') = (members IS NOT NULL) AND (outcome = 'zip') = (detail IS NULL))
);

INSERT INTO collect.zip (object_key, outcome, members, detail, measured_at)
SELECT object.object_key, measured.outcome,
       CASE WHEN measured.outcome = 'zip' THEN ARRAY(
           SELECT member.member_name FROM catalog.bronze_object_member AS member
            WHERE member.measurement_id = measured.id ORDER BY member.member_index) END,
       measured.detail, measured.measured_at
  FROM catalog.bronze_object_measurement AS measured
  JOIN catalog.bronze_object AS object ON object.id = measured.bronze_object_id
 WHERE measured.outcome <> 'failed'
ON CONFLICT DO NOTHING;

-- What the ledgers held before, as the first record of each source: the files Bronze has now, the rows they took the place
-- of, and what was noted beside them, in the order they came.
WITH many_answers (source) AS (
    -- Sources whose files each hold many answers: what those tell is counted from the files again.
    VALUES ('courtauctiongokr__case_detail'), ('courtauctiongokr__dividend_notice'), ('courtauctiongokr__item_detail'),
           ('courtauctiongokr__sale_result'), ('courtauctiongokr__sale_specification'),
           ('datagokr__korea_land_housing_land_notice_detail'), ('datagokr__onbid_announcement'),
           ('datagokr__onbid_announcement_bid_result'), ('datagokr__onbid_announcement_detail'),
           ('datagokr__onbid_item_bid_info'), ('datagokr__onbid_item_bid_result'), ('datagokr__onbid_real_estate_item'),
           ('datagokr__onbid_real_estate_item_detail'), ('factoryongokr__industrial_land_sale_notice_detail'),
           ('industrylandorkr__industrial_complex_notice_detail'), ('industrylandorkr__industrial_land_sale_notice_detail'),
           ('kicoxorkr__industrial_land_sale_notice_detail')
), objects AS MATERIALIZED (
    SELECT source.slug AS source, object.*,
           coalesce(object.provider_file_id || coalesce('-' || to_char(object.provider_updated_at, 'YYYYMMDD'), ''),
                    object.request_params ->> 'pass',
                    substring(object.object_key FROM '([^/]+)--sha256-[0-9a-f]{64}[^/]*$'),
                    object.object_key) AS item,
           -- A day taken from when we asked is none the provider said.
           CASE WHEN object.snapshot_basis IN ('provider_file_period', 'provider_updated_at')
                  OR object.snapshot_basis = 'provider_snapshot_date'
                     AND (object.snapshot_date <> (object.collected_at AT TIME ZONE 'UTC')::date
                          OR object.provider_file_id IS NOT DISTINCT FROM object.request_params ->> 'provider_file_id')
                THEN object.snapshot_date END AS day,
           object.request_params - ARRAY['raw_preserved', 'provider_file_id', 'provider_file_name', 'provider_snapshot_date',
                                         'provider_updated_at']
               || jsonb_build_object('provider_file_id', object.provider_file_id, 'provider_file_name', object.provider_file_name,
                                     'provider_updated_at', object.provider_updated_at) AS said
      FROM catalog.bronze_object AS object
      JOIN catalog.source_catalog AS source ON source.id = object.source_catalog_id
), replaced AS MATERIALIZED (
    SELECT source.slug AS source, version.id AS version, version.bronze_object_id,
           coalesce((version.prior_row ->> 'provider_file_id')
                        || coalesce('-' || replace(version.prior_row ->> 'provider_updated_at', '-', ''), ''),
                    version.prior_row -> 'request_params' ->> 'pass') AS item,
           version.prior_row ->> 'checksum_sha256' AS sha256,
           version.prior_row ->> 'object_key' AS object_key,
           (version.prior_row ->> 'size_bytes')::bigint AS bytes,
           (version.prior_row ->> 'ingestion_run_id')::uuid AS run,
           (version.prior_row ->> 'collected_at')::timestamptz AS collected_at,
           (version.prior_row ->> 'created_at')::timestamptz AS landed_at
      FROM catalog.bronze_object_version AS version
      JOIN catalog.source_catalog AS source ON source.id = version.source_catalog_id
), former AS (
    -- The keys a file had before with the same bytes.
    SELECT replaced.bronze_object_id AS id, jsonb_agg(replaced.object_key ORDER BY replaced.version) AS keys
      FROM replaced
      JOIN objects ON objects.id = replaced.bronze_object_id AND objects.checksum_sha256 = replaced.sha256
                      AND objects.object_key <> replaced.object_key
     GROUP BY replaced.bronze_object_id
), landed AS MATERIALIZED (
    SELECT source, item, fingerprint, run_id, min(id) AS id, min(seen_at) AS seen_at
      FROM collect.seen
     WHERE state = 'landed' AND source NOT IN (SELECT source FROM many_answers)
     GROUP BY source, item, fingerprint, run_id
), own AS (
    SELECT DISTINCT ON (source, item, checksum_sha256) *
      FROM objects ORDER BY source, item, checksum_sha256, collected_at DESC, object_key DESC
), lines AS (
    SELECT object.source, object.item, object.checksum_sha256 AS now, object.object_key, object.checksum_sha256 AS sha256,
           object.size_bytes AS bytes, object.content_type, object.day,
           object.said || jsonb_build_object('former_keys', former.keys) AS said,
           object.ingestion_run_id AS run, object.collected_at, object.created_at AS landed_at, landed.id AS told
      FROM objects AS object
      LEFT JOIN former ON former.id = object.id
      LEFT JOIN landed ON landed.source = object.source AND landed.item = object.item
                          AND landed.fingerprint = object.checksum_sha256 AND landed.run_id = object.ingestion_run_id
    UNION ALL
    -- A row another took the place of: its file may be there no more.
    SELECT former.source, former.item, CASE WHEN former.item IS NOT NULL THEN former.sha256 END, NULL, NULL, NULL, NULL, NULL,
           jsonb_build_object('replaced_key', former.object_key, 'replaced_bytes', former.bytes),
           former.run, former.collected_at, former.landed_at, landed.id
      FROM replaced AS former
      JOIN objects AS object ON object.id = former.bronze_object_id
      LEFT JOIN landed ON landed.source = former.source AND landed.item = former.item
                          AND landed.fingerprint = former.sha256 AND landed.run_id = former.run
     WHERE (former.sha256, former.run, former.collected_at)
           IS DISTINCT FROM (object.checksum_sha256, object.ingestion_run_id, object.collected_at)
    UNION ALL
    -- What was noted: a file the item had given before came again, or the provider said something.
    SELECT noted.source, noted.item, noted.fingerprint, own.object_key, own.checksum_sha256, own.size_bytes, own.content_type,
           own.day, coalesce(own.said, '{}'), NULL, noted.seen_at, noted.seen_at, noted.id
      FROM collect.seen AS noted
      LEFT JOIN own ON own.source = noted.source AND own.item = noted.item AND own.checksum_sha256 = noted.fingerprint
     WHERE noted.state = 'noted' AND noted.source NOT IN (SELECT source FROM many_answers)
    UNION ALL
    -- A landing under a name its file is no more called by.
    SELECT landed.source, landed.item, landed.fingerprint, NULL, NULL, NULL, NULL, NULL, '{}', landed.run_id, landed.seen_at,
           landed.seen_at, landed.id
      FROM landed
     WHERE NOT EXISTS (SELECT FROM objects AS object
                        WHERE object.source = landed.source AND object.item = landed.item
                          AND object.checksum_sha256 = landed.fingerprint AND object.ingestion_run_id = landed.run_id)
       AND NOT EXISTS (SELECT FROM replaced AS former
                        WHERE former.source = landed.source AND former.item = landed.item
                          AND former.sha256 = landed.fingerprint AND former.run = landed.run_id)
)
INSERT INTO collect.received (source, record, line, item, now, object_key, sha256, bytes, content_type, day, said, run,
                              collected_at, landed_at)
SELECT source, to_char(now() AT TIME ZONE 'UTC', 'YYYYMMDD"T"HH24MISSUS"Z"') || '-before',
       row_number() OVER (PARTITION BY source ORDER BY collected_at, told, landed_at, object_key, said),
       CASE WHEN one_each THEN item END, CASE WHEN one_each THEN now END,
       object_key, sha256, bytes, content_type, day, jsonb_strip_nulls(said), run, collected_at, landed_at
  FROM (SELECT lines.*, source NOT IN (SELECT source FROM many_answers) AS one_each FROM lines) AS told;

INSERT INTO collect.known (source, item, now, at, record, line)
SELECT DISTINCT ON (source, item) source, item, now, collected_at, record, line
  FROM collect.received
 WHERE item IS NOT NULL
 ORDER BY source, item, record DESC, line DESC;

COMMENT ON TABLE collect.received IS 'Index of the records beside the files of Bronze: a line each time a source gave or said something.';
COMMENT ON TABLE collect.known IS 'The last word of each item of a source, from collect.received.';
