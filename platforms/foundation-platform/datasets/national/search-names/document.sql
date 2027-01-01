-- 검색이 찾는 이름마다 한 줄. 열쇠 `name_id` 는 `<종류>:<원천의 열쇠>` 다.
WITH dong_points AS (
  -- 읍면동 경계의 가운데 점(경도, 위도)과 넓이.
  SELECT code, ST_X(point) AS lon, ST_Y(point) AS lat, area
  FROM (
    SELECT code, ST_Area(shape) AS area,
           ST_Transform(ST_Centroid(shape), 'EPSG:' || srid::VARCHAR, 'EPSG:4326', true) AS point
    FROM (SELECT canonical_code AS code, ST_GeomFromWKB(geometry_wkb) AS shape, geometry_srid AS srid
          FROM region_shapes WHERE scope_kind = 'legal_dong')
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
), centres AS (
  SELECT code, lon, lat FROM dong_points
  UNION ALL
  -- 시도와 시군구는 경계가 없다. 넓이로 셈한 가운데에서 가장 가까운 읍면동의 점을 쓴다: 섬이 많아 가운데가
  -- 바다여도 점은 그 지역 안이다. 구를 둔 시는 동의 코드가 구의 것이라, 속한 읍면동을 이름으로 찾는다.
  SELECT code, lon, lat
  FROM (
    SELECT r.code, d.code AS dong, p.lon, p.lat,
           sum(p.lon * p.area) OVER held / sum(p.area) OVER held AS mid_lon,
           sum(p.lat * p.area) OVER held / sum(p.area) OVER held AS mid_lat
    FROM regions r
    JOIN regions d ON d.level = 'legal_dong' AND starts_with(d.full_name, r.full_name || ' ')
    JOIN dong_points p ON p.code = d.code
    WHERE r.level IN ('sido', 'sigungu')
    WINDOW held AS (PARTITION BY r.code)
  )
  QUALIFY row_number() OVER (
    PARTITION BY code ORDER BY round((lon - mid_lon) ** 2 + (lat - mid_lat) ** 2, 12), dong) = 1
), undrawn AS (
  -- 자기 경계가 없어 단지 표에 점이 없는 단지와, 그 주소가 처음 말하는 읍면동. 단지 전체와 그 구역들은 번호의 앞 다섯
  -- 글자가 같고, 전체의 끝 글자는 0 이다. 주소는 대저1동과 대저2동을 대저동으로도, 시 아래의 구를 빼고도 적는다.
  SELECT c.complex_id, left(c.official_complex_code, 5) AS family, right(c.official_complex_code, 1) = '0' AS whole,
         left(n.code, 8) || '00' AS dong
  FROM complexes c
  LEFT JOIN (SELECT code, unnest([full_name, regexp_replace(full_name, '[0-9]+동$', '동'),
                                  regexp_replace(full_name, '시 [^ ]+구 ', '시 ')]) AS said
             FROM regions WHERE level IN ('legal_dong', 'ri')) n
    ON starts_with(replace(c.address_text, ',', ' ') || ' ', n.said || ' ')
  WHERE c.lon IS NULL
  QUALIFY row_number() OVER (PARTITION BY c.complex_id ORDER BY length(n.said) DESC NULLS LAST, n.code) = 1
), outlines AS (
  -- 스스로 엇갈린 도형은 겹친 부분을 셈하지 못하고 멈추므로 먼저 바로잡는다.
  SELECT id, ST_MakeValid(ST_Transform(ST_GeomFromWKB(geometry_wkb), 'EPSG:' || geometry_srid::VARCHAR, 'EPSG:4326',
                                       true)) AS shape
  FROM (
    SELECT complex_id AS id, geometry_wkb, geometry_srid FROM complex_shapes
    UNION ALL
    SELECT canonical_code, geometry_wkb, geometry_srid FROM region_shapes
    WHERE scope_kind = 'legal_dong' AND canonical_code IN (SELECT dong FROM undrawn)
  )
), undrawn_points AS (
  -- 그런 단지를 찾았을 때 지도가 갈 자리. 전체만, 또는 구역만 그려진 단지가 있다: 구역은 같은 단지의 경계 가운데 주소의
  -- 읍면동과 가장 넓게 겹치는 것의 그 겹친 부분이고, 겹치는 것이 없으면 가장 가까운 경계다. 전체는 가장 넓은 구역이다.
  -- 아무 경계도 없으면 그 읍면동이다. 어림이라 실제와 몇 km 떨어질 수 있다: 거리를 재거나 표지를 세우는 쪽이 읽지 않게
  -- 단지 표에는 적지 않는다.
  SELECT u.complex_id, CASE WHEN NOT u.whole THEN ST_Intersection(o.shape, d.shape) END AS shared,
         coalesce(ST_X(ST_Centroid(shared)), c.lon, p.lon) AS lon, coalesce(ST_Y(ST_Centroid(shared)), c.lat, p.lat) AS lat
  FROM undrawn u
  LEFT JOIN (dong_points p JOIN outlines d ON d.id = p.code) ON p.code = u.dong
  LEFT JOIN (complexes c JOIN outlines o ON o.id = c.complex_id) ON left(c.official_complex_code, 5) = u.family
  QUALIFY row_number() OVER (
    PARTITION BY u.complex_id
    ORDER BY ST_Area(shared) DESC NULLS LAST, CASE WHEN NOT u.whole THEN ST_Distance(o.shape, d.shape) END ASC NULLS LAST,
      ST_Area(o.shape) DESC NULLS LAST, c.complex_id) = 1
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
), factories AS (
  -- 등록부의 공장마다 그 장소와, 그 장소의 지금 번호.
  SELECT trim(r.company_name) AS name, r.complex_name, r.factory_address_raw AS address, r.products,
         n.place_id, n.shown_pnu
  FROM register r
  LEFT JOIN door n ON n.pnu = r.pnu
  WHERE coalesce(trim(r.company_name), '') <> ''
), companies AS (
  -- 공장은 한 장소의 한 회사다.
  SELECT place_id, name, min(nullif(trim(complex_name), '')) AS complex_name, any_value(shown_pnu) AS pnu
  FROM factories
  WHERE place_id IS NOT NULL
  GROUP BY place_id, name
), unplaced AS (
  -- 장소를 못 찾은 공장도 등록부에 적힌 그대로 찾는다. 자리는 짐작하지 않는다. 순번은 파일마다 달라 열쇠가 못 된다.
  SELECT name, address, complex_name, string_agg(DISTINCT products, ', ' ORDER BY products) AS products
  FROM factories
  WHERE place_id IS NULL
  GROUP BY name, address, complex_name
), found AS (
  -- 사람들은 산업단지를 공단이나 산단으로도 부른다(남동국가산업단지 → 남동공단, 남동산단).
  SELECT 'complex:' || c.complex_id AS name_id, 'complex' AS kind, c.name, c.name AS display_name,
         to_json(CASE WHEN regexp_matches(c.name, '(국가|일반|도시첨단)?산업단지$')
                      THEN [regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '공단'),
                            regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '산단')]
                      ELSE CAST([] AS VARCHAR[]) END)::VARCHAR AS aliases_json,
         c.sido_code AS sido, c.sigungu_code AS sigungu, NULL AS legal_dong_code,
         NULL AS place_id, c.complex_id, coalesce(c.lon, u.lon) AS lon, coalesce(c.lat, u.lat) AS lat,
         NULL AS register_json
  FROM complexes c LEFT JOIN undrawn_points u ON u.complex_id = c.complex_id
  WHERE coalesce(trim(c.name), '') <> ''
  UNION ALL
  SELECT 'region:' || r.code, 'region', r.name, r.full_name, coalesce(f.aliases_json, '[]'),
         left(r.code, 2), CASE WHEN r.level <> 'sido' THEN left(r.code, 5) END, r.code,
         NULL, NULL, p.lon, p.lat, NULL
  FROM regions r
  LEFT JOIN former_names f ON f.code = r.code
  -- 리는 경계가 없어 읍면동의 가운데를 쓴다.
  LEFT JOIN centres p ON p.code = CASE r.level WHEN 'ri' THEN left(r.code, 8) || '00' ELSE r.code END
  WHERE coalesce(r.name, '') <> ''
  UNION ALL
  SELECT 'factory:' || place_id || ':' || name, 'factory', name, name || coalesce(' · ' || complex_name, ''), '[]',
         left(pnu, 2), left(pnu, 5), left(pnu, 10), place_id, NULL, NULL, NULL, NULL
  FROM companies
  UNION ALL
  SELECT concat_ws(':', 'factory:', name, coalesce(address, ''), coalesce(complex_name, '')), 'factory', name,
         name || coalesce(' · ' || coalesce(address, complex_name), ''), '[]',
         NULL, NULL, NULL, NULL, NULL, NULL, NULL,
         to_json({address: address, complex_name: complex_name, products: products})::VARCHAR
  FROM unplaced
  UNION ALL
  -- 도로는 한 시군구에서 이름 하나다. 건물번호는 검색 서비스의 사본에 있다. 자리는 시군구의 가운데다.
  SELECT 'road:' || r.sigungu_code || ':' || r.road_name, 'road', r.road_name,
         coalesce(d.full_name || ' ', '') || r.road_name, '[]',
         left(r.sigungu_code, 2), r.sigungu_code, NULL, NULL, NULL, p.lon, p.lat, NULL
  FROM (SELECT DISTINCT sigungu_code, road_name FROM roads WHERE road_name <> '') r
  LEFT JOIN regions d ON d.level = 'sigungu' AND d.code = r.sigungu_code || '00000'
  LEFT JOIN centres p ON p.code = r.sigungu_code || '00000'
)
SELECT name_id, kind, name, display_name, aliases_json,
       -- 초성: 한글 음절은 (코드 - 가) / 588 번째 첫소리다. 빈칸은 두고 나머지 글자는 뺀다.
       array_to_string(list_transform(string_split(name, ''), lambda c:
         CASE WHEN unicode(c) BETWEEN 44032 AND 55203
                THEN substr('ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ', CAST((unicode(c) - 44032) // 588 AS INTEGER) + 1, 1)
              WHEN c = ' ' THEN ' ' ELSE '' END), '') AS chosung,
       sido, sigungu, legal_dong_code, place_id, complex_id,
       -- 가운데 점의 끝자리는 계산할 때마다 흔들린다: 10cm 까지만 적는다.
       round(lon, 6) AS lon, round(lat, 6) AS lat,
       -- 장소를 못 찾은 공장에 등록부가 적은 것: 주소, 단지, 생산품.
       register_json
FROM found
