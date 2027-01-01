-- A deal's lot, as datasets/functions/lot_of.sql reads one. The provider's 본번·부번 columns say it where they hold a
-- 본번; the 지번 text says 산, a masked lot, and what is no lot at all (a development zone's block, a readjustment's
-- provisional number), whatever the columns hold.
CREATE OR REPLACE TEMP MACRO rt_lot(jibun, bon, bub) AS list_transform([lot_of(jibun)], lambda said:
  CASE WHEN coalesce(TRY_CAST(bon AS BIGINT), 0) > 0
            AND coalesce(said.unread, '') NOT IN ('jibun_masked', 'block_lot', 'provisional_lot')
       THEN {'mountain': said.mountain, 'main': TRY_CAST(bon AS BIGINT), 'sub': coalesce(TRY_CAST(bub AS BIGINT), 0),
             'masked': NULL, 'unread': NULL}
       ELSE said END)[1];

-- The group of lots a deal can name: a 법정동, 산 or not, and the 본번's number of digits and first digit. A mask keeps
-- both, so every parcel a masked deal may be placed on is in the deal's own group: that is what a build of the changed
-- deals alone reads (`real_transaction_versions_stage`). `rt_pnu_lot_group` is a PNU's. The 법정동 is the caller's: its
-- current code.
CREATE OR REPLACE TEMP MACRO rt_lot_group(dong, mountain, lot) AS dong || mountain || length(lot) || left(lot, 1);
CREATE OR REPLACE TEMP MACRO rt_pnu_lot_group(dong, pnu) AS
  rt_lot_group(dong, substr(pnu, 11, 1), CAST(TRY_CAST(substr(pnu, 12, 4) AS INTEGER) AS VARCHAR));
