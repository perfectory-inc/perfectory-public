-- The 실거래 deals as the placement reads them: every deal's codes come from its
-- full address, never from the codes the Silver load wrote.
--
-- `deals_raw`: the Silver's current rows, the job's DEAL_COLUMNS. `address_codes`: `_address` (a
-- 법정동's full name, whitespace made one space), `source_legal_dong` (its code in the newest code
-- snapshot), `legal_dong` (that code carried to the current one, or NULL for a split).
--
-- `pnu` is the SOURCE-code PNU of an unmasked lot (the 법정동 the address names and its lot, `rt_lot`);
-- `resolve.sql` carries it to the current parcel. A masked lot (`3**`) or a lot out of range has none.
CREATE OR REPLACE TABLE deals AS
SELECT d.*, c.source_legal_dong, c.legal_dong,
       concat_ws('|', d.dataset_slug, d.deal_ym, d.row_key) AS row_id,
       lot_pnu(c.source_legal_dong, rt_lot(d.jibun_raw, d.bonbun, d.bubun)) AS pnu
FROM deals_raw d
LEFT JOIN address_codes c ON c._address = rt_address_key(d.address_raw);
