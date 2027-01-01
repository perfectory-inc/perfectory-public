-- 등록공장(한 장소의 한 회사)마다 한 줄. 장소를 못 찾은 공장은 등록부의 주소가 자리다.
WITH said AS (
  SELECT true AS registered, company_name, factory_address_raw AS address, pnu, complex_name,
         NULL AS industry_code, NULL AS workers, NULL AS business
  FROM factories
  UNION ALL
  SELECT false, company_name, workplace_address_raw, pnu, NULL, industry_code,
         greatest(employment_worker_count, accident_worker_count),
         -- 사업자번호가 없는 줄은 저마다 다른 사업자로 센다.
         coalesce(business_first_line, -source_line_number)
  FROM workplaces
), entries AS (
  SELECT s.* EXCLUDE (address), nullif(trim(address), '') AS address,
         array_to_string(string_split_regex(trim(address), '\s+')[1:3], ' ') AS head,
         -- 회사 이름에서 회사의 종류와 괄호 안의 말(보험은 공장마다 "(안산공장)"처럼 덧붙인다)과 부호를 뺀 것.
         regexp_replace(regexp_replace(company_name, '^\s*주\)|\([^)]*\)|㈜|주식회사|유한회사|농업회사법인', '', 'g'),
                        '[\s().,·&-]', '', 'g') AS company,
         -- 길 이름과 건물번호. 띄어 쓴 번길은 붙인다(산단로 12번길).
         regexp_extract(regexp_replace(address, '(로|길)\s+(\d+[가-힣]*길)', '\1\2'),
                        '(\S*[가-힣]\S*(?:로|길))\s*(\d+(?:-\d+)?)', ['road', 'number']) AS door,
         regexp_extract_all(address, '([가-힣0-9]+(?:읍|면|동|가|리))(?:[\s,)]|$)', 1) AS dong_names
  FROM said s
), heads AS (
  -- 필지가 없는 줄의 주소가 앞 세 낱말에서 말하는 시군구(place_named).
  SELECT address AS head, arg_max(left(code, 5), pos) AS sigungu
  FROM place_named((SELECT list(DISTINCT head) FROM entries WHERE pnu IS NULL))
  WHERE right(code, 5) = '00000' GROUP BY address
), placed AS (
  -- 필지의 동은 그 장소의 지금 번호가 말한다. 장소를 못 찾은 번호는 적힌 동을 지금 코드로 읽는다.
  SELECT e.* EXCLUDE (pnu, head), n.place_id,
         -- 같은 땅인지는 장소로 본다. 장소를 못 찾은 번호는 적힌 그대로가 땅이다.
         coalesce(n.place_id, e.pnu) AS lot,
         coalesce(left(n.shown_pnu, 10), p.current_code, left(e.pnu, 10)) AS dong,
         coalesce(left(dong, 5), h.sigungu) AS sigungu
  FROM entries e
  LEFT JOIN door n ON n.pnu = e.pnu
  LEFT JOIN dong_moves p ON p.code = left(e.pnu, 10) AND p.current_code IS NOT NULL
  LEFT JOIN heads h ON e.pnu IS NULL AND h.head = e.head
), register AS (
  SELECT concat_ws(':', coalesce(place_id, ''), trim(company_name), CASE WHEN place_id IS NULL THEN address END)
           AS factory_id,
         any_value(place_id) AS place_id, any_value(trim(company_name)) AS company_name, any_value(company) AS company,
         -- 등록부는 한 공장을 주소가 다른 여러 줄로 적는다. 돌릴 때마다 같고, 길 이름이 있는 주소가 이기는 max 로 고른다.
         max(lot) AS lot, max(coalesce(dong, sigungu || '00000')) AS legal_dong_code, max(sigungu) AS sigungu,
         min(address) AS address, max(door) AS door, max(dong_names) AS dong_names,
         bool_or(coalesce(trim(complex_name), '') <> '') AS in_complex, count(*)::INTEGER AS factory_count
  FROM placed
  WHERE registered AND coalesce(trim(company_name), '') <> ''
  GROUP BY 1
), insured AS (
  SELECT * FROM placed WHERE NOT registered AND company <> '' AND company IN (SELECT company FROM register)
), in_country AS (
  SELECT company FROM insured GROUP BY 1 HAVING count(DISTINCT business) = 1
), in_sigungu AS (
  SELECT company, sigungu FROM insured WHERE sigungu IS NOT NULL GROUP BY 1, 2 HAVING count(DISTINCT business) = 1
), found AS (
  SELECT r.factory_id, 1 AS step, 'same_place' AS basis, i.industry_code, i.workers
  FROM register r
  JOIN insured i ON i.company = r.company
       AND (i.lot = r.lot OR (i.sigungu = r.sigungu AND i.door = r.door AND r.door.road <> ''))
  UNION ALL
  -- 이름만 같은 남남을 막는다: 그 시군구에 사업자가 하나뿐이고, 전국에도 하나뿐이거나 읍면동이나 길 이름이 같을 때만.
  SELECT r.factory_id, 2, CASE WHEN n.company IS NOT NULL THEN 'one_business_in_country' ELSE 'same_dong_or_road' END,
         i.industry_code, i.workers
  FROM register r
  JOIN in_sigungu s ON s.company = r.company AND s.sigungu = r.sigungu
  JOIN insured i ON i.company = r.company AND i.sigungu = r.sigungu
  LEFT JOIN in_country n ON n.company = r.company
  WHERE n.company IS NOT NULL OR i.dong = r.legal_dong_code OR i.door.road = nullif(r.door.road, '')
     OR list_has_any(i.dong_names, r.dong_names)
), industries AS (
  SELECT factory_id, arg_min(basis, step) AS basis, max(workers) AS workers,
         to_json(list_sort(list_distinct(list(industry_code))))::VARCHAR AS codes
  FROM (SELECT * FROM found QUALIFY step = min(step) OVER (PARTITION BY factory_id))
  GROUP BY 1
)
SELECT r.factory_id, r.place_id, r.legal_dong_code, r.company_name, r.in_complex, r.factory_count,
       coalesce(i.codes, '[]') AS industry_codes_json, i.basis AS industry_basis, i.workers AS worker_count
FROM register r LEFT JOIN industries i USING (factory_id)
