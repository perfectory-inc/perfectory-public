-- 필지마다 멸실신고 문서 하나: 날짜가 최근인 것부터 50건까지 싣고, 수는 모두 센다.
WITH ranked AS (
  -- 같은 줄과 차례는 원본 글자로 가린다. 빈칸이 다른 두 줄은 두 건이다.
  -- 날짜는 YYYYMMDD 글자라 글자 차례가 날짜 차례다. 나머지 칸은 차례가 늘 같게 한다.
  SELECT *, row_number() OVER (
    PARTITION BY pnu
    ORDER BY
      greatest(
        coalesce(trim(demolition_loss_date, ' '), ''),
        coalesce(trim(demolition_end_date, ' '), ''),
        coalesce(trim(demolition_start_date, ' '), '')
      ) DESC,
      demolition_kind_name NULLS FIRST,
      demolition_start_date NULLS FIRST,
      demolition_end_date NULLS FIRST,
      demolition_loss_date NULLS FIRST,
      total_floor_area_m2 NULLS FIRST,
      building_count NULLS FIRST,
      main_purpose_name NULLS FIRST,
      structure_name NULLS FIRST
  ) AS place
  FROM (SELECT DISTINCT * FROM reports)
)
SELECT
  pnu,
  to_json({'records': list({
    'demolition_kind_name': nullif(trim(demolition_kind_name, ' '), ''),
    'demolition_start_date': nullif(trim(demolition_start_date, ' '), ''),
    'demolition_end_date': nullif(trim(demolition_end_date, ' '), ''),
    'demolition_loss_date': nullif(trim(demolition_loss_date, ' '), ''),
    'total_floor_area_m2': nullif(trim(total_floor_area_m2, ' '), ''),
    'building_count': nullif(trim(building_count, ' '), ''),
    'main_purpose_name': nullif(trim(main_purpose_name, ' '), ''),
    'structure_name': nullif(trim(structure_name, ' '), '')
  } ORDER BY place) FILTER (WHERE place <= 50)})::VARCHAR AS demolitions_json,
  count(*) AS demolition_total
FROM ranked
GROUP BY pnu
