-- The 법정동 whose deals are shown for each industrial complex: those its drawn boundary takes in, else those official
-- words name. Which parcels are the complex's is said nowhere here, and nothing else may read it from here.
--
-- Inputs: @inside@ (complex_id, code, parcels: how many of the 법정동's parcels stand inside the complex's boundary,
--   dong_parcels: how many it has), @complexes@ (complex_id, name, address_text: the location ILIS lists, sigungu_code: the 시군구 it is listed
--   under, official_complex_code, parent_official_complex_code: the complex it is a part of), @dongs@ (region_cd,
--   full_name, status, created_date, abolished_date: every code of the 법정동 code table, abolished ones too), @codes@
--   (code, current_code: a renumbered code's code in force, no row for one never renumbered), @factories@
--   (complex_name, legal_dong_code: the registered factories, each with the complex it is registered in), @roads@
--   (road_name, main_no, code: the building numbers of the official road addresses and the 법정동 in force they are in).
-- Output: @target@(complex_id, code, partial, drawn), each complex's codes: with a boundary, the 법정동 with the most of its
-- parcels first (drawn); without one, those of its parts' boundaries; else in the order the address says them, a 읍 or 면
-- only where it names no 리 of it, then those of its parts. The address is read first, by its 법정동, then by its road; the
-- factories answer for a complex whose address names neither. partial: more of the complex is known to be somewhere no
-- row says, a part no one places or a town its address names and no code is in.
-- A name that fits two towns, or two 리 of one, says neither: such a complex has no row.
CREATE TABLE @target@ AS
WITH drawn AS (
  -- Not a 법정동 the boundary only brushes: less than 2 % of the complex and less than a fifth of the 법정동. Against the
  -- factories registered in 152 complexes, 1 % brought in more 법정동 without one and 3 % lost those of whole complexes.
  SELECT complex_id, code, row_number() OVER (PARTITION BY complex_id ORDER BY parcels DESC, code) AS pos
  FROM (SELECT *, sum(parcels) OVER (PARTITION BY complex_id) AS inside FROM (@inside@))
  WHERE parcels >= 0.02 * inside OR parcels >= 0.2 * dong_parcels
), spoken AS (
  SELECT DISTINCT region_cd, string_split(trim(full_name), ' ') AS parts, status = '존재' AS stands,
    created_date AS made, abolished_date AS ended FROM (@dongs@)
), in_force AS (SELECT DISTINCT region_cd AS code FROM spoken WHERE stands), followed AS (
  SELECT DISTINCT code, current_code FROM (@codes@) WHERE current_code IN (SELECT code FROM in_force)
), renamed AS (
  -- An abolished name the change table leaves off: the one made in its town that very day by the same name, a 면 raised
  -- to a 읍 with its 리, or a 리 made a 동.
  SELECT code, any_value(current_code) AS current_code FROM (
    SELECT o.region_cd AS code, coalesce(f.current_code, n.region_cd) AS current_code
    FROM spoken o JOIN spoken n ON n.made = o.ended AND left(n.region_cd, 5) = left(o.region_cd, 5)
      AND n.ended IS DISTINCT FROM n.made
      AND regexp_replace(n.parts[-1], '[읍면동리]$', '') = regexp_replace(o.parts[-1], '[읍면동리]$', '')
      AND CASE WHEN o.parts[-1] ~ '리$' THEN n.parts[-1] ~ '[동리]$' WHEN o.parts[-1] ~ '[읍면]$'
        THEN n.parts[-1] ~ '[읍면]$' ELSE n.parts[-1] ~ '동$' END
    LEFT JOIN followed f ON f.code = n.region_cd
    WHERE NOT o.stands AND right(o.region_cd, 5) <> '00000' AND o.region_cd NOT IN (SELECT code FROM followed)
    -- 리 to 리 before 리 to 동.
    QUALIFY (right(n.region_cd, 2) = '00') = min(right(n.region_cd, 2) = '00') OVER (PARTITION BY o.region_cd))
  GROUP BY code HAVING count(DISTINCT current_code) = 1
), names AS (
  SELECT DISTINCT coalesce(f.current_code, r.current_code, d.region_cd) AS code, d.parts, d.stands
  FROM spoken d LEFT JOIN followed f ON f.code = d.region_cd LEFT JOIN renamed r ON r.code = d.region_cd
  WHERE coalesce(f.current_code, r.current_code, d.region_cd) IN (SELECT code FROM in_force)
), sidos AS (
  SELECT parts[1] AS name, any_value(left(code, 2)) AS sido FROM names
  WHERE len(parts) = 1 GROUP BY 1 HAVING count(DISTINCT left(code, 2)) = 1
), towns AS (
  -- A 시군구 no code has is a slip of the pen (농산시 for 논산시) and says nothing.
  SELECT DISTINCT unnest(parts[2:]) AS name FROM names WHERE right(code, 5) = '00000'
), dongs AS (
  -- 팔복동 stands for 팔복동1가, 팔복동2가, ..., and 대저동 for 대저1동 and 대저2동 where no 동 is called just that.
  SELECT DISTINCT code, parts, stands, unnest([parts[-1], regexp_replace(parts[-1], '[0-9]+가$', ''),
    regexp_replace(parts[-1], '([0-9]+|[일이삼사오육칠팔구])동$', '동')]) AS name, name = parts[-1] OR parts[-1] ~ '가$' AS whole
  FROM names WHERE right(code, 5) <> '00000'
), words AS (
  SELECT complex_id, unnest(said) AS word, unnest(range(len(said))) AS pos FROM (
    SELECT complex_id, list_filter([regexp_replace(w, '일원$', '') FOR w IN regexp_split_to_array(
      regexp_replace(address_text, '([가-힣][로길])([0-9]+)([\s,(]|$)', '\1 \2\3', 'g'), '[\s,、·ㆍ․∙/()\[\]]+')],
      lambda w: w <> '') AS said
    FROM (@complexes@))
), placed AS (
  -- Each word with the 시도, the town and the 읍면 last said before it, and with the ending it shares with the words
  -- after it: "진곡, 고룡, 하남동" are three 동.
  SELECT w.complex_id, w.pos, w.word, last_value(s.sido IGNORE NULLS) OVER so_far AS sido,
    last_value(CASE WHEN s.sido IS NULL THEN t.name END IGNORE NULLS) OVER so_far AS town,
    last_value(CASE WHEN w.word ~ '[읍면]$' THEN w.word WHEN w.word ~ '[시군구]$' THEN '' END IGNORE NULLS)
      OVER so_far AS township,
    CASE WHEN w.word ~ '[동리가읍면시군구도]$' THEN w.word ELSE w.word || coalesce(first_value(
      CASE WHEN w.word ~ '[동리가읍면시군구도]$' THEN right(w.word, 1) END IGNORE NULLS) OVER (
      PARTITION BY w.complex_id ORDER BY w.pos ROWS BETWEEN 1 FOLLOWING AND UNBOUNDED FOLLOWING), '') END AS name,
    lead(w.word) OVER (PARTITION BY w.complex_id ORDER BY w.pos) AS follows
  FROM words w LEFT JOIN sidos s ON s.name = w.word LEFT JOIN towns t ON t.name = w.word
  WINDOW so_far AS (PARTITION BY w.complex_id ORDER BY w.pos ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW)
), matched AS (
  -- A name in force before one abolished, 대저동 before 대저1동, then the 시군구 the complex is listed under.
  SELECT p.complex_id, p.pos, d.code
  FROM placed p JOIN dongs d USING (name) JOIN (@complexes@) c USING (complex_id)
  WHERE (p.sido IS NULL OR left(d.code, 2) = p.sido) AND (p.town IS NULL OR list_contains(d.parts, p.town))
    AND (right(d.code, 2) = '00' OR coalesce(p.township, '') = '' OR list_contains(d.parts, p.township))
  QUALIFY rank() OVER (PARTITION BY p.complex_id, p.pos
    ORDER BY d.stands DESC, d.whole DESC, coalesce(left(d.code, 5) = c.sigungu_code, false) DESC) = 1
), told AS (
  SELECT complex_id, code, min(pos) AS pos FROM (
    SELECT complex_id, pos, unnest(list(DISTINCT code)) AS code FROM matched GROUP BY complex_id, pos
    HAVING count(DISTINCT left(code, 5)) = 1 AND (count(DISTINCT code) = 1 OR max(right(code, 2)) = '00'))
  GROUP BY complex_id, code
), by_road AS (
  -- 대학로 80, or a whole road that lies in one 법정동.
  SELECT p.complex_id, any_value(r.code) AS code, p.pos
  FROM placed p JOIN (@roads@) r ON r.road_name = p.word
    AND (r.main_no = TRY_CAST(regexp_extract(p.follows, '^([0-9]+)(-[0-9]+)?$', 1) AS INTEGER)
      OR coalesce(p.follows, '') !~ '^[0-9]')
  WHERE p.complex_id NOT IN (SELECT complex_id FROM told) AND (p.sido IS NULL OR left(r.code, 2) = p.sido)
    AND EXISTS (SELECT 1 FROM names n WHERE n.code = r.code AND list_contains(n.parts, p.town))
  GROUP BY p.complex_id, p.pos HAVING count(DISTINCT r.code) = 1
), registered AS (
  -- The names a complex whose address says no 법정동 is registered under, with or without its town: 천안직산농공단지 is
  -- 직산농공단지 of 천안시. What follows in brackets is ILIS's own note.
  SELECT DISTINCT c.complex_id, town || regexp_replace(replace(c.name, ' ', ''), '(\[[^\]]*\])+$', '') AS name
  FROM (@complexes@) c JOIN (SELECT complex_id, unnest(['',
      regexp_replace(word, '(특별자치시|특별시|광역시|시|군)$', '')]) AS town FROM words WHERE word ~ '[시군]$') USING (complex_id)
  WHERE c.complex_id NOT IN (SELECT complex_id FROM told UNION ALL SELECT complex_id FROM by_road)
), by_factory AS (
  SELECT c.complex_id, coalesce(m.current_code, f.legal_dong_code) AS code, sum(f.n) AS n
  FROM registered c JOIN (
    SELECT replace(complex_name, ' ', '') AS name, legal_dong_code, count(*) AS n FROM (@factories@)
    WHERE legal_dong_code IS NOT NULL GROUP BY ALL) f USING (name)
  LEFT JOIN followed m ON m.code = f.legal_dong_code
  GROUP BY 1, 2
  -- A few factories registered under a lot elsewhere are not where the complex is.
  QUALIFY sum(f.n) * 10 >= max(sum(f.n)) OVER (PARTITION BY c.complex_id)
), said AS (
  SELECT complex_id, code, pos FROM told t
  WHERE right(code, 2) <> '00' OR NOT EXISTS (
    SELECT 1 FROM told o WHERE o.complex_id = t.complex_id AND left(o.code, 8) = left(t.code, 8) AND o.code <> t.code)
  UNION ALL SELECT complex_id, code, pos FROM by_road
  UNION ALL SELECT complex_id, code, row_number() OVER (PARTITION BY complex_id ORDER BY n DESC, code) FROM by_factory
  WHERE code IN (SELECT code FROM in_force)
), parts AS (
  SELECT c.complex_id, p.complex_id AS part
  FROM (@complexes@) c JOIN (@complexes@) p ON p.parent_official_complex_code = c.official_complex_code
), bounded AS (
  -- Its own boundary, or its parts': the words of its address, often another year's plan, are not read.
  SELECT complex_id FROM drawn UNION SELECT p.complex_id FROM parts p JOIN drawn d ON d.complex_id = p.part
), own AS (
  SELECT complex_id, code, pos, true AS drawn FROM drawn
  UNION ALL SELECT complex_id, code, pos, false FROM said WHERE complex_id NOT IN (SELECT complex_id FROM bounded)
), every AS (
  SELECT complex_id, code, min(pos) AS pos, bool_or(drawn) AS drawn FROM (
    SELECT complex_id, code, pos, drawn FROM own
    -- A complex's own words say more of a 읍 or 면 than its part's, and its own boundary says it all.
    UNION ALL SELECT p.complex_id, o.code, 1000 + o.pos, o.drawn FROM parts p JOIN own o ON o.complex_id = p.part
    WHERE p.complex_id NOT IN (SELECT complex_id FROM drawn)
      AND NOT EXISTS (SELECT 1 FROM own w WHERE w.complex_id = p.complex_id AND left(w.code, 8) = left(o.code, 8)))
  GROUP BY complex_id, code
), unplaced AS (
  SELECT complex_id FROM parts WHERE part NOT IN (SELECT complex_id FROM own)
    AND complex_id NOT IN (SELECT complex_id FROM drawn)
  UNION SELECT p.complex_id FROM placed p JOIN towns t ON t.name = p.word
  WHERE p.complex_id NOT IN (SELECT complex_id FROM bounded) AND NOT EXISTS (SELECT 1 FROM every e JOIN names n USING (code)
    WHERE e.complex_id = p.complex_id AND list_contains(n.parts, p.word))
)
SELECT complex_id, code, complex_id IN (SELECT complex_id FROM unplaced) AS partial, drawn FROM every e
-- One part's 리 is in the 읍 another part has whole.
WHERE right(code, 2) = '00' OR NOT EXISTS (
  SELECT 1 FROM every w WHERE w.complex_id = e.complex_id AND w.code = left(e.code, 8) || '00')
ORDER BY complex_id, pos, code;
