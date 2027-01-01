-- 공장·창고·상가의 오수 처리 시설. 하수도에 이어진 집까지 담으면 문서만 커진다.
-- 줄에 시설의 번호가 없어 똑같은 줄은 한 시설이다.
SELECT
  titles.pnu,
  mgm_bldrgst_pk AS register_pk,
  mode_cd_nm,
  unit_gb_cd_nm,
  capa_psper,
  capa_lube,
  odd
FROM register_sewage JOIN titles USING (mgm_bldrgst_pk)
WHERE regexp_full_match(trim(purpose_name_raw), '공장|창고시설|.*근린생활시설|판매시설|판매및영업시설')
