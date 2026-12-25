-- 검색이 찾는 이름마다 한 줄. 열쇠 `name_id` 는 `<종류>:<원천의 열쇠>` 다.
WITH centres AS (
  -- 경계의 가운데 점(경도, 위도).
  SELECT kind, code, ST_X(point) AS lon, ST_Y(point) AS lat
  FROM (
    SELECT kind, code,
           ST_Transform(ST_Centroid(ST_GeomFromWKB(geometry_wkb)),
                        'EPSG:' || geometry_srid::VARCHAR, 'EPSG:4326', true) AS point
    FROM (
      SELECT 'complex' AS kind, complex_id AS code, geometry_wkb, geometry_srid FROM complex_shapes
      UNION ALL
      SELECT scope_kind, canonical_code, geometry_wkb, geometry_srid FROM region_shapes
    )
  )
), names AS (
  SELECT region_cd AS code, full_name, status,
         coalesce(nullif(trim(lowest_name), ''), list_last(string_split(trim(full_name), ' '))) AS name
  FROM dongs
), regions AS (
  -- 지금 있는 법정동. 단계는 코드 끝의 0 이 말한다.
  SELECT code, full_name, name,
         CASE WHEN substr(code, 3) = '00000000' THEN 'sido'
              WHEN substr(code, 6) = '00000' THEN 'sigungu'
              WHEN substr(code, 9) = '00' THEN 'legal_dong'
              ELSE 'ri' END AS level
  FROM names
  WHERE status = '존재' AND regexp_full_match(coalesce(code, ''), '[0-9]{10}')
), moved AS (
  SELECT code, current_code FROM dong_moves WHERE current_code IS NOT NULL AND code <> current_code
), former AS (
  SELECT code, current_code FROM moved
  UNION
  -- 나뉘어 없어진 시군구는 옮겨 간 코드가 하나가 아니다. 그 동들이 지금 선 시군구마다 옛 이름을 준다.
  SELECT o.code, left(m.current_code, 5) || '00000'
  FROM moved m JOIN names o ON o.code = left(m.code, 5) || '00000' AND o.status <> '존재'
  WHERE substr(m.code, 3, 3) <> '000'
), former_names AS (
  -- 옛 주소로도 지금 법정동을 찾는다: 이 코드로 옮겨 온 코드의 이름(강원도, 합쳐진 동).
  SELECT f.current_code AS code, to_json(list_sort(list_distinct(list(o.name))))::VARCHAR AS aliases_json
  FROM former f
  JOIN names o ON o.code = f.code
  JOIN regions r ON r.code = f.current_code
  WHERE coalesce(o.name, '') NOT IN ('', r.name)
  GROUP BY 1
), companies AS (
  -- 공장은 한 필지의 한 회사다.
  SELECT pnu, trim(r.company_name) AS name, min(nullif(trim(r.complex_name), '')) AS complex_name,
         any_value(place_id) AS place_id
  FROM (
    SELECT pnu, place_id,
           unnest(from_json(factories_json,
             '{"records": [{"company_name": "VARCHAR", "complex_name": "VARCHAR"}]}').records) AS r
    FROM factories
  )
  WHERE coalesce(trim(r.company_name), '') <> ''
  GROUP BY 1, 2
), found AS (
  -- 사람들은 산업단지를 공단이나 산단으로도 부른다(남동국가산업단지 → 남동공단, 남동산단).
  SELECT 'complex:' || c.complex_id AS name_id, 'complex' AS kind, c.name, c.name AS display_name,
         to_json(CASE WHEN regexp_matches(c.name, '(국가|일반|도시첨단)?산업단지$')
                      THEN [regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '공단'),
                            regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '산단')]
                      ELSE CAST([] AS VARCHAR[]) END)::VARCHAR AS aliases_json,
         c.sido_code AS sido, c.sigungu_code AS sigungu, NULL AS legal_dong_code,
         NULL AS place_id, c.complex_id, p.lon, p.lat
  FROM complexes c LEFT JOIN centres p ON p.kind = 'complex' AND p.code = c.complex_id
  WHERE coalesce(trim(c.name), '') <> ''
  UNION ALL
  SELECT 'region:' || r.code, 'region', r.name, r.full_name, coalesce(f.aliases_json, '[]'),
         left(r.code, 2), CASE WHEN r.level <> 'sido' THEN left(r.code, 5) END, r.code,
         NULL, NULL, p.lon, p.lat
  FROM regions r
  LEFT JOIN former_names f ON f.code = r.code
  -- 리는 경계가 없어 읍면동의 가운데를 쓴다.
  LEFT JOIN centres p
    ON p.kind = CASE r.level WHEN 'ri' THEN 'legal_dong' ELSE r.level END
   AND p.code = CASE r.level WHEN 'sido' THEN left(r.code, 2) WHEN 'sigungu' THEN left(r.code, 5)
                             ELSE left(r.code, 8) || '00' END
  WHERE coalesce(r.name, '') <> ''
  UNION ALL
  SELECT 'factory:' || pnu || ':' || name, 'factory', name, name || coalesce(' · ' || complex_name, ''), '[]',
         left(pnu, 2), left(pnu, 5), left(pnu, 10), place_id, NULL, NULL, NULL
  FROM companies
  UNION ALL
  -- 도로는 한 시군구에서 이름 하나다. 건물번호는 검색 서비스의 사본에 있다. 자리는 시군구의 가운데다.
  SELECT 'road:' || r.sigungu_code || ':' || r.road_name, 'road', r.road_name,
         coalesce(d.full_name || ' ', '') || r.road_name, '[]',
         left(r.sigungu_code, 2), r.sigungu_code, NULL, NULL, NULL, p.lon, p.lat
  FROM (SELECT DISTINCT sigungu_code, road_name FROM roads WHERE road_name <> '') r
  LEFT JOIN regions d ON d.level = 'sigungu' AND d.code = r.sigungu_code || '00000'
  LEFT JOIN centres p ON p.kind = 'sigungu' AND p.code = r.sigungu_code
)
SELECT name_id, kind, name, display_name, aliases_json,
       -- 초성: 한글 음절은 (코드 - 가) / 588 번째 첫소리다. 빈칸은 두고 나머지 글자는 뺀다.
       array_to_string(list_transform(string_split(name, ''), lambda c:
         CASE WHEN unicode(c) BETWEEN 44032 AND 55203
                THEN substr('ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ', CAST((unicode(c) - 44032) // 588 AS INTEGER) + 1, 1)
              WHEN c = ' ' THEN ' ' ELSE '' END), '') AS chosung,
       sido, sigungu, legal_dong_code, place_id, complex_id,
       -- 가운데 점의 끝자리는 계산할 때마다 흔들린다: 10cm 까지만 적는다.
       round(lon, 6) AS lon, round(lat, 6) AS lat
FROM found
