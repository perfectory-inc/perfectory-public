-- One export's rows with the 법정동 their address names and the source PNU of their lot.
--
-- {rows}: the export's rows (the Silver columns the export fills). `place_whole_names`: `place_identity_stage`
-- reference.sql's.
--
-- {out} adds `pnu` (the SOURCE-code PNU of an unmasked lot, which `resolve.sql` carries to the
-- current parcel), `rt_current_code` (the row's `legal_dong_code`) and `rt_reason`: why the row names
-- no lot (`no_address`, `legal_dong_not_found`, then the lot's own, `unread` of lot_of.sql).
CREATE OR REPLACE TEMP TABLE {out} AS
WITH read AS (
  SELECT r.*, c.code AS _source_code, c.current_code AS rt_current_code,
         place_whole_name(r.address_raw) AS _address,
         rt_lot(r.jibun_raw, r.bonbun, r.bubun) AS _lot
  FROM {rows} r
  LEFT JOIN place_whole_names c ON c.name = place_whole_name(r.address_raw)
),
numbered AS (
  SELECT *, lot_pnu(_source_code, _lot) AS pnu FROM read
)
SELECT * EXCLUDE (_source_code, _address, _lot),
       CASE WHEN _address = '' THEN 'no_address'
            WHEN _source_code IS NULL THEN 'legal_dong_not_found'
            WHEN pnu IS NULL THEN coalesce(_lot.unread, 'unparsed') END AS rt_reason
FROM numbered;
