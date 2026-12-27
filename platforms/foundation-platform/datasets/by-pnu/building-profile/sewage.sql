-- 공장·창고·상가의 오수 처리 시설. 하수도에 이어진 집까지 담으면 문서만 커진다.
WITH facilities AS (
  -- mgmt_key 는 줄 전체의 해시다. 줄에 시설 번호가 없어 똑같은 줄은 한 시설로 본다.
  SELECT DISTINCT
    coalesce(official_pnu, trim(titles.pnu, ' ')) AS pnu,
    mgm_bldrgst_pk AS register_pk,
    mgmt_key,
    nullif(trim(mode_cd_nm, ' '), '') AS method_name,
    -- 단위가 루베인 줄은 용량이 인용 칸에 적혀 있다.
    CASE WHEN coalesce(trim(unit_gb_cd_nm, ' '), '') <> '루베' THEN try_cast(capa_psper AS DOUBLE) END AS stated_persons,
    coalesce(
      nullif(try_cast(capa_lube AS DOUBLE), 0),
      CASE WHEN trim(unit_gb_cd_nm, ' ') = '루베' THEN try_cast(capa_psper AS DOUBLE) END
    ) AS stated_m3
  FROM register_sewage JOIN titles USING (mgm_bldrgst_pk)
  LEFT JOIN relabelled ON relabelled.pnu = trim(titles.pnu, ' ')
  WHERE trim(titles.pnu, ' ') <> ''
    AND regexp_full_match(trim(purpose_name_raw, ' '), '공장|창고시설|.*근린생활시설|판매시설|판매및영업시설')
),
-- 0은 적지 않은 것이고, 2만 명분이나 1만㎥를 넘는 수는 잘못 적은 것이라 그 수만 뺀다.
stated AS (
  SELECT
    * EXCLUDE (stated_persons, stated_m3),
    CASE WHEN stated_persons > 0 AND stated_persons <= 20000 THEN stated_persons END AS capacity_persons,
    CASE WHEN stated_m3 > 0 AND stated_m3 <= 10000 THEN stated_m3 END AS capacity_m3
  FROM facilities
)
SELECT * FROM stated WHERE coalesce(method_name, CAST(capacity_persons AS VARCHAR), CAST(capacity_m3 AS VARCHAR)) IS NOT NULL
