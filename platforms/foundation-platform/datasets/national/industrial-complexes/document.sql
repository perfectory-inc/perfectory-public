-- 산업단지마다 한 줄.
WITH carried AS (
  -- 코드를 단계마다 열 자리로 읽어 지금 코드로 옮긴다. 옮긴 적이 없는 코드는 그대로고,
  -- 둘 이상으로 갈라진 코드는 지금 코드가 없다.
  SELECT c.*,
         left(CASE WHEN s.code IS NULL THEN c.sido_code || '00000000' ELSE s.current_code END, 2) AS sido_now,
         left(CASE WHEN g.code IS NULL THEN c.sigungu_code || '00000' ELSE g.current_code END, 5) AS sigungu_now,
         CASE WHEN d.code IS NULL THEN c.primary_bjdong_code ELSE d.current_code END AS dong_now
  FROM (
    SELECT * REPLACE (
      CASE WHEN length(sido_code) = 2 THEN sido_code END AS sido_code,
      CASE WHEN length(sigungu_code) = 5 THEN sigungu_code END AS sigungu_code,
      CASE WHEN length(primary_bjdong_code) = 10 THEN primary_bjdong_code END AS primary_bjdong_code)
    FROM complexes
  ) c
  LEFT JOIN codes s ON s.code = c.sido_code || '00000000'
  LEFT JOIN codes g ON g.code = c.sigungu_code || '00000'
  LEFT JOIN codes d ON d.code = c.primary_bjdong_code
), placed AS (
  -- 가장 잘게 아는 코드가 그 위 단계를 정한다.
  SELECT * REPLACE (coalesce(left(sigungu_now, 2), sido_now) AS sido_now)
  FROM (SELECT * REPLACE (coalesce(left(dong_now, 5), sigungu_now) AS sigungu_now) FROM carried)
), sido_names AS (
  -- 시도 이름은 그 시도에 있는 코드의 첫 낱말이다. 시도 자신의 줄이 먼저다.
  SELECT left(region_cd, 2) AS sido,
         arg_min(split_part(trim(full_name), ' ', 1),
                 CASE WHEN region_cd LIKE '%00000000' THEN '0' ELSE '1' END || region_cd) AS name
  FROM dongs
  WHERE status = '존재' AND length(region_cd) = 10 AND trim(full_name) <> ''
  GROUP BY 1
), centres AS (
  -- 경계의 가운데 점(경도, 위도). 경계가 없는 단지는 점이 없다.
  SELECT complex_id, ST_X(point) AS lon, ST_Y(point) AS lat
  FROM (
    SELECT complex_id,
           ST_Transform(ST_Centroid(ST_GeomFromWKB(geometry_wkb)),
                        'EPSG:' || geometry_srid::VARCHAR, 'EPSG:4326', true) AS point
    FROM shapes
  )
)
SELECT p.complex_id, p.official_complex_code, p.complex_name AS name, p.complex_kind AS kind, p.status,
       p.development_stage, p.complex_kind_raw AS kind_raw, p.status_raw,
       p.sido_now AS sido_code, p.sigungu_now AS sigungu_code, n.name AS sido_name,
       p.address_text, p.management_agency_name, p.developer_name,
       p.designated_date, p.construction_start_date, p.completion_date,
       p.official_area_sqm, p.development_progress_percent,
       p.lot_sales_status, p.lot_sales_status_raw, p.business_period_raw,
       p.business_period_start_month, p.business_period_end_month, p.designation_basis_law_raw,
       p.development_method_raw, p.development_purpose_raw, p.invited_industries_raw,
       p.hierarchy_level, p.parent_official_complex_code, p.parent_method,
       -- 표에 있지만 아무 원본도 주지 않는 세 칸.
       NULL AS calculated_area_sqm, 0 AS parcel_count, NULL AS boundary_object_key,
       c.lon, c.lat,
       p.source_snapshot_id
FROM placed p LEFT JOIN sido_names n ON n.sido = p.sido_now
LEFT JOIN centres c ON c.complex_id = p.complex_id
