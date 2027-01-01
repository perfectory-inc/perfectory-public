-- 층에는 필지 번호가 없어 표제부의 필지에 붙인다. 표제부가 없는 층은 어느 문서에도 없다.
SELECT
  titles.pnu,
  mgm_bldrgst_pk AS register_pk,
  floor_row_id,
  floor_kind,
  floor_number,
  floor_index,
  floor_display_ko,
  usage_name_raw,
  area_m2
FROM register_floors JOIN titles USING (mgm_bldrgst_pk)
