-- The 실거래 deals as the placement reads them: every deal's codes come from its
-- full address, never from the codes the Silver load wrote.
--
-- `deals_raw`: the Silver's current rows, the job's DEAL_COLUMNS. `place_whole_names`: reference.sql's.
--
-- `pnu` is the SOURCE-code PNU of an unmasked lot (the 법정동 the address names and its lot, `rt_lot`);
-- `resolve.sql` carries it to the current parcel. A masked lot (`3**`) or a lot out of range has none.
CREATE OR REPLACE TABLE deals AS
SELECT d.*, n.code AS source_legal_dong, n.current_code AS legal_dong,
       concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AS row_id,
       lot_pnu(n.code, rt_lot(d.jibun_raw, d.bonbun, d.bubun)) AS pnu
FROM deals_raw d
LEFT JOIN place_whole_names n ON n.name = place_whole_name(d.address_raw);
