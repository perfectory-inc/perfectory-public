-- The 법정동 each industrial complex is in, from official words only, never from its drawn boundary.
--
-- Inputs: @complexes@ (complex_id, name, address_text: the location ILIS lists), @dongs@ (region_cd, full_name,
--   status: every code of the 법정동 code table, abolished ones too), @codes@ (code, current_code: a renumbered
--   code's code in force, no row for one never renumbered), @factories@ (complex_name, legal_dong_code: the
--   registered factories, each with the complex it is registered in).
-- Output: @target@(complex_id, code), each complex's codes in the order the address says them, a 읍 or 면 only where
-- it names no 리 of it. The address is read first; the factories answer for a complex whose address names no 법정동.
-- A name that fits two towns, or two 리 of one, says neither: such a complex has no row.
CREATE TABLE @target@ AS
WITH in_force AS (SELECT DISTINCT region_cd AS code FROM (@dongs@) WHERE status = '존재'), names AS (
  SELECT DISTINCT coalesce(c.current_code, d.region_cd) AS code, string_split(trim(d.full_name), ' ') AS parts,
    d.status = '존재' AS stands
  FROM (@dongs@) d LEFT JOIN (@codes@) c ON c.code = d.region_cd
  WHERE coalesce(c.current_code, d.region_cd) IN (SELECT code FROM in_force)
), sidos AS (
  SELECT parts[1] AS name, any_value(left(code, 2)) AS sido FROM names
  WHERE len(parts) = 1 GROUP BY 1 HAVING count(DISTINCT left(code, 2)) = 1
), dongs AS (
  -- 팔복동 stands for 팔복동1가, 팔복동2가, ...
  SELECT DISTINCT code, parts, stands, unnest([parts[-1], regexp_replace(parts[-1], '[0-9]+가$', '')]) AS name
  FROM names WHERE right(code, 5) <> '00000'
), words AS (
  SELECT complex_id, unnest(said) AS word, unnest(range(len(said))) AS pos FROM (
    SELECT complex_id, list_filter([regexp_replace(w, '일원$', '')
      FOR w IN regexp_split_to_array(address_text, '[\s,、·ㆍ․∙/()\[\]]+')], lambda w: w <> '') AS said
    FROM (@complexes@))
), placed AS (
  -- Each word with the 시도, the town and the 읍면 last said before it, and with the ending it shares with the words
  -- after it: "진곡, 고룡, 하남동" are three 동.
  SELECT w.complex_id, w.pos, last_value(s.sido IGNORE NULLS) OVER so_far AS sido,
    last_value(CASE WHEN w.word ~ '[시군구]$' AND s.sido IS NULL THEN w.word END IGNORE NULLS) OVER so_far AS town,
    last_value(CASE WHEN w.word ~ '[읍면]$' THEN w.word WHEN w.word ~ '[시군구]$' THEN '' END IGNORE NULLS)
      OVER so_far AS township,
    CASE WHEN w.word ~ '[동리가읍면시군구도]$' THEN w.word ELSE w.word || coalesce(first_value(
      CASE WHEN w.word ~ '[동리가읍면시군구도]$' THEN right(w.word, 1) END IGNORE NULLS) OVER (
      PARTITION BY w.complex_id ORDER BY w.pos ROWS BETWEEN 1 FOLLOWING AND UNBOUNDED FOLLOWING), '') END AS name
  FROM words w LEFT JOIN sidos s ON s.name = w.word
  WINDOW so_far AS (PARTITION BY w.complex_id ORDER BY w.pos ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)
), matched AS (
  -- A name in force before one abolished.
  SELECT p.complex_id, p.pos, d.code FROM placed p JOIN dongs d USING (name)
  WHERE (p.sido IS NULL OR left(d.code, 2) = p.sido) AND (p.town IS NULL OR list_contains(d.parts, p.town))
    AND (right(d.code, 2) = '00' OR coalesce(p.township, '') = '' OR list_contains(d.parts, p.township))
  QUALIFY d.stands = max(d.stands) OVER (PARTITION BY p.complex_id, p.pos)
), told AS (
  SELECT complex_id, code, min(pos) AS pos FROM (
    SELECT complex_id, pos, unnest(list(DISTINCT code)) AS code FROM matched GROUP BY complex_id, pos
    HAVING count(DISTINCT left(code, 5)) = 1 AND (count(DISTINCT code) = 1 OR max(right(code, 2)) = '00'))
  GROUP BY complex_id, code
), registered AS (
  -- The names a complex whose address says no 법정동 is registered under, with or without its town: 천안직산농공단지 is
  -- 직산농공단지 of 천안시. What follows in brackets is ILIS's own note.
  SELECT DISTINCT c.complex_id, town || regexp_replace(replace(c.name, ' ', ''), '(\[[^\]]*\])+$', '') AS name
  FROM (@complexes@) c JOIN (SELECT complex_id, unnest(['',
      regexp_replace(word, '(특별자치시|특별시|광역시|시|군)$', '')]) AS town FROM words WHERE word ~ '[시군]$') USING (complex_id)
  WHERE c.complex_id NOT IN (SELECT complex_id FROM told)
), by_factory AS (
  SELECT c.complex_id, coalesce(m.current_code, f.legal_dong_code) AS code, sum(f.n) AS n
  FROM registered c JOIN (
    SELECT replace(complex_name, ' ', '') AS name, legal_dong_code, count(*) AS n FROM (@factories@)
    WHERE legal_dong_code IS NOT NULL GROUP BY ALL) f USING (name)
  LEFT JOIN (@codes@) m ON m.code = f.legal_dong_code
  GROUP BY 1, 2
  -- A few factories registered under a lot elsewhere are not where the complex is.
  QUALIFY sum(f.n) * 10 >= max(sum(f.n)) OVER (PARTITION BY c.complex_id)
)
SELECT complex_id, code FROM (
SELECT complex_id, code, pos FROM told t
WHERE right(code, 2) <> '00' OR NOT EXISTS (
  SELECT 1 FROM told o WHERE o.complex_id = t.complex_id AND left(o.code, 8) = left(t.code, 8) AND o.code <> t.code)
UNION ALL
SELECT complex_id, code, row_number() OVER (PARTITION BY complex_id ORDER BY n DESC, code) FROM by_factory
WHERE code IN (SELECT code FROM in_force))
ORDER BY complex_id, pos, code;
