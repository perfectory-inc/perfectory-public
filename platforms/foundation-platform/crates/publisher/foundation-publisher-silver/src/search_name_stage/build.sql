-- The names text search serves (gold.search_name), one row a name.
--
-- Input: search_complexes, search_complex_shapes, search_region_shapes, search_dongs (the newest
-- 법정동 edition), search_factories, search_roads, search_dong_moves (each code and the code in force it
-- is now): each source's current rows; search_road_addresses (roads.sql).
-- Output: built, the table's content columns then row_digest.

-- A name's 초성 (one column the index searches): each Hangul syllable's
-- initial consonant by the Unicode composition (syllable - U+AC00) / 588, spaces kept, every other
-- character dropped.
CREATE OR REPLACE TEMP MACRO search_chosung(t) AS
  array_to_string(list_transform(string_split(t, ''), lambda c:
    CASE WHEN unicode(c) BETWEEN 44032 AND 55203
           THEN substr('ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ', CAST((unicode(c) - 44032) // 588 AS INTEGER) + 1, 1)
         WHEN c = ' ' THEN ' ' ELSE '' END), '');

-- A shape's centre as (longitude, latitude).
CREATE OR REPLACE TEMP MACRO search_centre(wkb, srid) AS
  ST_Transform(ST_Centroid(ST_GeomFromWKB(wkb)), 'EPSG:' || CAST(srid AS VARCHAR), 'EPSG:4326', true);

CREATE OR REPLACE TEMP TABLE search_complex_points AS
SELECT complex_id, ST_X(p) AS lon, ST_Y(p) AS lat
FROM (SELECT complex_id, search_centre(geometry_wkb, geometry_srid) AS p FROM search_complex_shapes);

CREATE OR REPLACE TEMP TABLE search_region_points AS
SELECT scope_kind, canonical_code, ST_X(p) AS lon, ST_Y(p) AS lat
FROM (SELECT scope_kind, canonical_code, search_centre(geometry_wkb, geometry_srid) AS p
      FROM search_region_shapes);

-- The 법정동 in force, each at its level: a code's trailing zeros say which.
CREATE OR REPLACE TEMP TABLE search_dong_levels AS
SELECT region_cd AS code, full_name,
       coalesce(nullif(trim(lowest_name), ''), list_last(string_split(trim(full_name), ' '))) AS name,
       CASE WHEN substr(region_cd, 3) = '00000000' THEN 'sido'
            WHEN substr(region_cd, 6) = '00000' THEN 'sigungu'
            WHEN substr(region_cd, 9) = '00' THEN 'legal_dong'
            ELSE 'ri' END AS level
FROM search_dongs
WHERE status = '@exists@' AND regexp_full_match(coalesce(region_cd, ''), '[0-9]{10}');

-- A 법정동 is also found by its former names: the name of each code that moved into it, where the name
-- differs (강원도 for 강원특별자치도, a dong merged into its neighbour), so an old address finds the one in force.
-- A 시군구 abolished in parts moved into no one code: its dongs did, so each 시군구 they stand in had its name.
CREATE OR REPLACE TEMP TABLE search_former_names AS
WITH moved AS (
  SELECT code, current_code FROM search_dong_moves WHERE current_code IS NOT NULL AND code <> current_code
),
former AS (
  SELECT code, current_code FROM moved
  UNION
  SELECT left(m.code, 5) || '00000', left(m.current_code, 5) || '00000' FROM moved m
  JOIN search_dongs o ON o.region_cd = left(m.code, 5) || '00000' AND o.status <> '@exists@'
  WHERE substr(m.code, 3, 3) <> '000'
)
SELECT m.current_code AS code, to_json(list_sort(list_distinct(list(o.name))))::VARCHAR AS aliases_json
FROM former m
JOIN (SELECT region_cd AS code,
             coalesce(nullif(trim(lowest_name), ''), list_last(string_split(trim(full_name), ' '))) AS name
      FROM search_dongs) o ON o.code = m.code
JOIN search_dong_levels d ON d.code = m.current_code
WHERE coalesce(o.name, '') NOT IN ('', d.name)
GROUP BY m.current_code;

-- A complex is also asked for by the words people say for it: its name with 산업단지 said as 공단 or
-- 산단 (남동국가산업단지 → 남동공단, 남동산단).
CREATE OR REPLACE TEMP TABLE search_rows AS
SELECT 'complex:' || c.complex_id AS name_id, 'complex' AS kind, c.name, c.name AS display_name,
       to_json(CASE WHEN regexp_matches(c.name, '(국가|일반|도시첨단)?산업단지$')
                    THEN [regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '공단'),
                          regexp_replace(c.name, '(국가|일반|도시첨단)?산업단지$', '산단')]
                    ELSE CAST([] AS VARCHAR[]) END)::VARCHAR AS aliases_json,
       c.sido_code AS sido, c.sigungu_code AS sigungu, CAST(NULL AS VARCHAR) AS legal_dong_code,
       CAST(NULL AS VARCHAR) AS place_id, c.complex_id, p.lon, p.lat
FROM search_complexes c
LEFT JOIN search_complex_points p USING (complex_id)
WHERE coalesce(trim(c.name), '') <> ''
UNION ALL
SELECT 'region:' || d.code, 'region', d.name, d.full_name, coalesce(f.aliases_json, '[]'),
       left(d.code, 2), CASE WHEN d.level <> 'sido' THEN left(d.code, 5) END, d.code,
       NULL, NULL, p.lon, p.lat
FROM search_dong_levels d
LEFT JOIN search_former_names f ON f.code = d.code
LEFT JOIN search_region_points p
  ON (d.level = 'sido' AND p.scope_kind = 'sido' AND p.canonical_code = left(d.code, 2))
  OR (d.level = 'sigungu' AND p.scope_kind = 'sigungu' AND p.canonical_code = left(d.code, 5))
  OR (d.level = 'legal_dong' AND p.scope_kind = 'legal_dong' AND p.canonical_code = d.code)
  -- A 리 has no boundary of its own: its 읍면동's centre.
  OR (d.level = 'ri' AND p.scope_kind = 'legal_dong' AND p.canonical_code = left(d.code, 8) || '00')
WHERE coalesce(d.name, '') <> ''
UNION ALL
-- A factory is one company on one parcel; a parcel's document holds at most RECORD_BOUND of them.
SELECT 'factory:' || f.pnu || ':' || f.company_name, 'factory', f.company_name,
       f.company_name || coalesce(' · ' || nullif(trim(f.complex_name), ''), ''), '[]',
       left(f.pnu, 2), left(f.pnu, 5), left(f.pnu, 10), f.place_id, NULL, NULL, NULL
FROM (
  SELECT pnu, trim(r.company_name) AS company_name, any_value(r.complex_name) AS complex_name,
         any_value(place_id) AS place_id
  FROM (SELECT pnu, place_id,
               unnest(from_json(factories_json,
                 '{"records": [{"company_name": "VARCHAR", "complex_name": "VARCHAR"}]}').records) AS r
        FROM search_factories)
  WHERE coalesce(trim(r.company_name), '') <> ''
  GROUP BY pnu, trim(r.company_name)
) f
UNION ALL
-- A road is one name in one 시군구, found for the words typed before a building number: the service
-- reads its numbers from its own copy. Its place is the 시군구's centre.
SELECT 'road:' || r.sigungu || ':' || r.road_name, 'road', r.road_name,
       coalesce(d.full_name || ' ', '') || r.road_name, '[]',
       left(r.sigungu, 2), r.sigungu, NULL, NULL, NULL, p.lon, p.lat
FROM (SELECT DISTINCT sigungu, road_name FROM search_road_addresses('search_roads')) r
LEFT JOIN search_dong_levels d ON d.level = 'sigungu' AND d.code = r.sigungu || '00000'
LEFT JOIN search_region_points p ON p.scope_kind = 'sigungu' AND p.canonical_code = r.sigungu;

CREATE OR REPLACE TABLE built AS
SELECT name_id, kind, name, display_name, aliases_json, search_chosung(name) AS chosung, sido, sigungu,
       legal_dong_code, place_id, complex_id, CAST(lon AS DOUBLE) AS lon, CAST(lat AS DOUBLE) AS lat,
       '@source_snapshot_id@' AS source_snapshot_id,
       CAST('@published_at_utc@' AS TIMESTAMP) AS published_at_utc,
       -- The row's content, not its stamps: a build appends only the names that moved.
       sha256(to_json({'name_id': name_id, 'kind': kind, 'name': name, 'display_name': display_name,
         'aliases_json': aliases_json, 'sido': sido, 'sigungu': sigungu,
         'legal_dong_code': legal_dong_code, 'place_id': place_id, 'complex_id': complex_id,
         'lon': round(lon, 6), 'lat': round(lat, 6)})::VARCHAR) AS row_digest
FROM search_rows;
