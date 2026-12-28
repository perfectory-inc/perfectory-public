-- 층에는 필지 번호가 없어 표제부의 필지에 붙인다. 표제부가 없는 층은 어느 문서에도 없다.
SELECT
  trim(titles.pnu, ' ') AS pnu,
  mgm_bldrgst_pk AS register_pk,
  floor_row_id,
  floor_kind,
  floor_number,
  floor_index,
  floor_display_ko
FROM register_floors JOIN titles USING (mgm_bldrgst_pk)
WHERE trim(titles.pnu, ' ') <> ''
