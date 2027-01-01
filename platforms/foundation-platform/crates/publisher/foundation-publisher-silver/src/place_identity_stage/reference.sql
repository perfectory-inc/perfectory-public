-- What the one place-identity resolver reads once a run, as DuckDB tables: the code
-- crosswalk of the legal-dong code pairs in force, the earlier forms of each code a pair touches, and
-- the address readings of the newest 법정동 snapshot. It was `place_identity_resolver.crosswalk_of`,
-- `served_forms` and `address_pnu.sido_prefixes` / `legal_dong_index` (Python over collected rows).
--
-- Input: code_current (silver.legal_dong_code_current's columns: each code's resolution as of the
-- run's day, the one resolution every reader reads, SSOT item 1); place_dong_names(region_cd,
-- full_name, status): every row of the newest snapshot of silver.legal_dong_code.
-- Output: place_remap(old_code, current_code), place_ambiguous(code), place_forms(code10, form10, rank),
-- place_sido_prefixes(prefix, sido), place_dongs(sido, place, code), place_regions(sido, sigungu, code),
-- place_whole_names(name, code, current_code).

-- code_crosswalk: each code resolved to its current code by the one resolution; a split or a cycle
-- is ambiguous. A code recorded as changing to itself is no change.
CREATE OR REPLACE TEMP TABLE place_remap AS
SELECT code AS old_code, current_code FROM code_current WHERE status = 'current' AND hops > 0;
CREATE OR REPLACE TEMP TABLE place_ambiguous AS
SELECT code FROM code_current WHERE status IN ('split', 'cycle');

-- The moves the 시도 and 법정동 readings below follow: the same resolution, not the pairs walked again.
CREATE OR REPLACE TEMP TABLE place_pairs AS
SELECT old_code, current_code AS new_code FROM place_remap;

-- served_forms: (code, an earlier form of it, rank) for every code a recorded pair touches: rank 1
-- the code itself when it is superseded, rank 2 every other code the pairs carry to the same current.
CREATE OR REPLACE TEMP TABLE place_forms AS
WITH codes AS (
  SELECT old_code AS code FROM place_remap UNION SELECT current_code FROM place_remap
), currents AS (
  SELECT c.code, coalesce(r.current_code, c.code) AS current_code
  FROM codes c LEFT JOIN place_remap r ON r.old_code = c.code
)
SELECT code AS code10, code AS form10, 1 AS rank FROM currents WHERE current_code <> code
UNION ALL
SELECT c.code, r.old_code, 2 FROM currents c JOIN place_remap r ON r.current_code = c.current_code
WHERE r.old_code <> c.code;

-- Python's str.split() of a name: its words, split at runs of whitespace, none blank.
CREATE OR REPLACE MACRO place_words(t) AS
  list_filter(regexp_split_to_array(coalesce(t, ''), '[' || py_ws() || ']+'), lambda w: w <> '');

-- '가나리(佳那)' and '가나리 (佳那)' as one word that still ends as a place does: '佳那가나리'. Two 리 of one 읍 can share
-- their hangul, and only the 한자 tells them apart.
CREATE OR REPLACE MACRO place_hanja_first(t) AS
  regexp_replace(t, '([가-힣]*[읍면동리가])' || '[' || py_ws() || ']*\(([\p{Han}]+)\)', '\2\1', 'g');

-- address_pnu.without_gu: the place names without a 구 word first or after a 시 word.
CREATE OR REPLACE MACRO place_without_gu(place) AS
  array_to_string(list_filter(place_words(place), lambda w, i:
    NOT (suffix(w, '구') AND (i = 1 OR suffix(place_words(place)[i - 1], '시')))), ' ');

-- region_pairs(rows, digits): the (old, new) regions a pair moves a code between.
CREATE OR REPLACE TEMP TABLE place_sido_moves AS
SELECT DISTINCT left(old_code, 2) AS old_code, left(new_code, 2) AS new_code FROM place_pairs
WHERE left(old_code, 2) <> left(new_code, 2);
CREATE OR REPLACE TEMP TABLE place_dong_moves AS
SELECT DISTINCT left(old_code, 10) AS old_code, left(new_code, 10) AS new_code FROM place_pairs
WHERE left(old_code, 10) <> left(new_code, 10);

CREATE OR REPLACE TEMP TABLE place_names AS
SELECT region_cd AS code, place_words(place_hanja_first(full_name)) AS words, status FROM place_dong_names
WHERE length(coalesce(region_cd, '')) = 10;

-- A whole name in one spacing, for a source whose address is a 법정동's whole name and no more (MOLIT's deals): a
-- full-width parenthesis is '(' or ')', no whitespace stands before or inside one, and every other run is one space. The list
-- writes a 리 two places share with its 한자, '가리(加)', where the source writes '가리 (加)'.
CREATE OR REPLACE MACRO place_whole_name(t) AS
  trim(regexp_replace(regexp_replace(regexp_replace(replace(replace(coalesce(t, ''), '（', '('), '）', ')'),
    '[\s\pZ]*\([\s\pZ]*', '(', 'g'), '[\s\pZ]+\)', ')', 'g'), '[\s\pZ]+', ' ', 'g'));

-- The code a whole name has in the snapshot, which a source's lots are numbered under, and the one it is carried to (NULL for
-- a split). A name in force wins over an abolished one, and a name two codes of one standing share is left out. No lot
-- is of a 시도 or 시군구, nor of a 읍·면 that holds 리.
CREATE OR REPLACE TEMP TABLE place_whole_names AS
WITH named AS (
  SELECT DISTINCT place_whole_name(full_name) AS name, region_cd AS code, status IS NOT DISTINCT FROM '@exists@' AS in_force
  FROM place_dong_names WHERE regexp_full_match(region_cd, '[0-9]{10}')
), held AS (
  SELECT name, code FROM named
  WHERE right(code, 5) <> '00000'
    AND (right(code, 2) <> '00' OR left(code, 8) NOT IN (SELECT left(code, 8) FROM named WHERE right(code, 2) <> '00'))
  QUALIFY in_force = bool_or(in_force) OVER (PARTITION BY name)
)
SELECT name, h.code, CASE WHEN h.code NOT IN (SELECT code FROM place_ambiguous) THEN coalesce(r.current_code, h.code) END AS current_code
FROM (SELECT name, min(code) AS code FROM held GROUP BY name HAVING count(DISTINCT code) = 1) h
LEFT JOIN place_remap r ON r.old_code = h.code;

-- sido_prefixes: {address word prefix: current 시도}, from every row of the newest snapshot and the
-- 시도 pairs in force.
CREATE OR REPLACE MACRO place_stem(name) AS
  CASE WHEN suffix(name, '특별자치시') THEN left(name, length(name) - 5)
       WHEN suffix(name, '특별자치도') THEN left(name, length(name) - 5)
       WHEN suffix(name, '특별시') THEN left(name, length(name) - 3)
       WHEN suffix(name, '광역시') THEN left(name, length(name) - 3)
       WHEN suffix(name, '직할시') THEN left(name, length(name) - 3)
       WHEN suffix(name, '도') THEN left(name, length(name) - 1)
       ELSE '' END;

CREATE OR REPLACE MACRO place_sido_aliases(name) AS
  list_distinct(list_filter([
    name,
    CASE WHEN length(place_stem(name)) >= 2 THEN place_stem(name) END,
    CASE WHEN length(place_stem(name)) = 3 THEN substr(place_stem(name), 1, 1) || substr(place_stem(name), 3, 1) END
  ], lambda a: a IS NOT NULL));

CREATE OR REPLACE TEMP TABLE place_current_sido AS
SELECT DISTINCT left(code, 2) AS sido FROM place_names WHERE status = '@exists@';

CREATE OR REPLACE TEMP TABLE place_sido_names AS
SELECT DISTINCT left(code, 2) AS sido, words[1] AS name FROM place_names WHERE len(words) > 0;

-- current_successors over the 시도 moves: the current 시도 a 시도 is, itself or through its moves.
CREATE OR REPLACE TEMP TABLE place_sido_successors AS
WITH RECURSIVE reach(start, node, path) AS (
  SELECT DISTINCT sido, sido, [sido] FROM place_sido_names
  UNION ALL
  SELECT r.start, m.new_code, list_append(r.path, m.new_code)
  FROM reach r JOIN place_sido_moves m ON m.old_code = r.node
  WHERE r.node NOT IN (SELECT sido FROM place_current_sido) AND NOT list_contains(r.path, m.new_code)
)
SELECT DISTINCT start AS sido, node AS successor FROM reach WHERE node IN (SELECT sido FROM place_current_sido);

CREATE OR REPLACE TEMP TABLE place_current_stems AS
SELECT DISTINCT n.sido, unnest(place_sido_aliases(n.name)) AS stem
FROM place_sido_names n WHERE n.sido IN (SELECT sido FROM place_current_sido);

CREATE OR REPLACE TEMP TABLE place_sido_claims AS
WITH named AS (
  SELECT sido, name, place_sido_aliases(name) AS aliases FROM place_sido_names
), found AS (
  -- A 시도 the record carries leads where its moves do; one it does not is the current 시도 whose
  -- name stem it shares.
  SELECT n.name, n.aliases, s.successor AS target FROM named n JOIN place_sido_successors s ON s.sido = n.sido
  UNION ALL
  SELECT n.name, n.aliases, t.sido FROM named n JOIN place_current_stems t
    ON list_contains(list_filter(n.aliases, lambda a: a <> n.name), t.stem)
  WHERE NOT EXISTS (SELECT 1 FROM place_sido_successors s WHERE s.sido = n.sido)
)
SELECT DISTINCT unnest(aliases) AS prefix, target FROM found;

-- A prefix that would name two current 시도 is left out.
CREATE OR REPLACE TEMP TABLE place_sido_prefixes AS
SELECT prefix, min(target) AS sido FROM place_sido_claims GROUP BY prefix HAVING count(DISTINCT target) = 1;

-- legal_dong_index: (시도, the names after the 시도) -> 법정동 code; a name two codes share is left
-- out; the names without the 구 where that still names one code; an abolished name read as the one
-- current code its pairs lead to. A current name wins over a looser and a former one.
CREATE OR REPLACE TEMP TABLE place_exact AS
SELECT left(code, 2) AS sido, array_to_string(words[2:], ' ') AS place, code
FROM place_names WHERE status = '@exists@' AND len(words) >= 2 AND regexp_full_match(code, '[0-9]{10}');

CREATE OR REPLACE TEMP TABLE place_loose AS
SELECT DISTINCT sido, place_without_gu(place) AS place, code FROM place_exact
WHERE place_without_gu(place) <> place;

CREATE OR REPLACE TEMP TABLE place_dong_successors AS
WITH RECURSIVE reach(start, node, path) AS (
  SELECT DISTINCT code, code, [code] FROM place_names
  WHERE status <> '@exists@' AND len(words) >= 2 AND regexp_full_match(code, '[0-9]{10}')
  UNION ALL
  SELECT r.start, m.new_code, list_append(r.path, m.new_code)
  FROM reach r JOIN place_dong_moves m ON m.old_code = r.node
  WHERE r.node NOT IN (SELECT code FROM place_exact) AND NOT list_contains(r.path, m.new_code)
)
SELECT DISTINCT start AS code, node AS successor FROM reach WHERE node IN (SELECT code FROM place_exact);

CREATE OR REPLACE TEMP TABLE place_former AS
SELECT DISTINCT n.sido, n.place, s.successor AS code
FROM (SELECT code, words[1] AS sido_name, array_to_string(words[2:], ' ') AS place FROM place_names
      WHERE status <> '@exists@' AND len(words) >= 2 AND regexp_full_match(code, '[0-9]{10}')) f
JOIN place_dong_successors s ON s.code = f.code
LEFT JOIN place_sido_prefixes p ON p.prefix = f.sido_name,
-- Under the 시도 it is in now, and under the one the name was written with (a 군 another 시도 took).
LATERAL (SELECT DISTINCT unnest([left(s.successor, 2), p.sido]) AS sido, place
         FROM (SELECT unnest([f.place, place_without_gu(f.place)]) AS place)) n
WHERE n.sido IS NOT NULL;

CREATE OR REPLACE TEMP TABLE place_dongs AS
WITH exact AS (SELECT sido, place, min(code) AS code, count(DISTINCT code) AS codes FROM place_exact GROUP BY ALL),
     loose AS (SELECT sido, place, min(code) AS code, count(DISTINCT code) AS codes FROM place_loose GROUP BY ALL),
     former AS (SELECT sido, place, min(code) AS code, count(DISTINCT code) AS codes FROM place_former GROUP BY ALL)
SELECT sido, place, code FROM exact WHERE codes = 1
UNION ALL
SELECT l.sido, l.place, l.code FROM loose l
WHERE l.codes = 1 AND NOT EXISTS (SELECT 1 FROM exact e WHERE e.sido = l.sido AND e.place = l.place)
UNION ALL
SELECT f.sido, f.place, f.code FROM former f
WHERE f.codes = 1 AND NOT EXISTS (SELECT 1 FROM exact e WHERE e.sido = f.sido AND e.place = f.place)
  AND NOT EXISTS (SELECT 1 FROM loose l WHERE l.sido = f.sido AND l.place = f.place);

-- The 시군구 of an address's or a name's words after the 시도: '화성시 만세구', '' for one without any (세종).
CREATE OR REPLACE MACRO place_sigungu(words) AS
  array_to_string(list_filter(words, lambda w: suffix(w, '시') OR suffix(w, '군') OR suffix(w, '구')), ' ');

-- region_index: (the 시도 an address names, its 시군구) -> the 법정동 in force there. A 시군구 in force
-- wins, then a 시 named without its 구, then a former 시군구: the 법정동 its own were carried to, so
-- two 시군구 that became one stay apart. The 시도 is the one the name's own first word reads as.
CREATE OR REPLACE TEMP TABLE place_regions AS
WITH named AS (
  SELECT n.code, n.status = '@exists@' AS in_force, p.sido, place_sigungu(n.words[2:]) AS sigungu
  FROM place_names n JOIN place_sido_prefixes p ON p.prefix = n.words[1]
  WHERE len(n.words) >= 2 AND regexp_full_match(n.code, '[0-9]{10}') AND right(n.code, 5) <> '00000'
), read AS (
  SELECT sido, sigungu, code, 1 AS tier FROM named WHERE in_force
  UNION SELECT sido, regexp_extract(sigungu, '^([^ ]+시) [^ ]+구$', 1), code, 2 FROM named
        WHERE in_force AND regexp_matches(sigungu, '^[^ ]+시 [^ ]+구$')
  UNION SELECT n.sido, n.sigungu, s.successor, 3 FROM named n JOIN place_dong_successors s ON s.code = n.code
        WHERE NOT n.in_force
)
SELECT sido, sigungu, code FROM read QUALIFY tier = min(tier) OVER (PARTITION BY sido, sigungu);
