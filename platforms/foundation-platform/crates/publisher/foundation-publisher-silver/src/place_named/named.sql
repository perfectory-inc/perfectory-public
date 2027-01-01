-- place_named(addresses): every place each address of a list names, by the shared address part's own names
-- (place_identity_stage/reference.sql). That part answers with one lot or none; this answers a reader that asks which 법정동 an
-- address is about: a complex, whose address lists several, or a factory whose lot no parcel has.
--
-- Output: address, pos (the word's place in it), code (of a 읍면동, a 리 or, ending in 00000, a 시군구), place (its names in
-- force after the 시도, '' for 세종 itself). A name is read under the 시도, the 시군구 and the 읍면 last said before it. One
-- that fits two 시군구, or two 리 of one, is left out, as is every word before a 시도.
CREATE OR REPLACE TEMP MACRO place_named(addresses) AS TABLE
WITH lists AS (
  -- What a comma or a middle dot joins is one word here.
  SELECT address, list, said FROM (SELECT DISTINCT unnest(addresses) AS address),
    unnest(regexp_split_to_array(regexp_replace(address, '[' || py_ws() || ']*[,、·ㆍ․∙/]+[' || py_ws() || ']*', ',', 'g'),
      '[' || py_ws() || '()\[\]]+')) WITH ORDINALITY AS l(said, list)
), words AS (
  -- '가나, 다라리' are two 리: a word without an ending takes the next one's in its list.
  SELECT address, row_number() OVER (PARTITION BY address ORDER BY list, item) AS pos,
    word || CASE WHEN ending IS NULL THEN coalesce(first_value(ending IGNORE NULLS) OVER (
      PARTITION BY address, list ORDER BY item ROWS BETWEEN CURRENT ROW AND UNBOUNDED FOLLOWING), '') ELSE '' END AS name
  FROM (SELECT address, list, item, regexp_replace(word, '일원$', '') AS word,
          nullif(regexp_extract(word, '([시군구읍면동리가])(일원)?$', 1), '') AS ending
        FROM lists, unnest(string_split(said, ',')) WITH ORDINALITY AS i(word, item))
  WHERE word <> ''
), names AS (
  -- A place by its own name, a former one too, and by the name its numbered ones share: 가나동 is 가나1동 and 가나2동 where no
  -- 동 is called just that, and 가나동1가 and 가나동2가 even where one is.
  SELECT DISTINCT sido, code, now.place, string_split(said.place, ' ') AS within,
    unnest([own, regexp_replace(own, '[0-9]+가$', ''), regexp_replace(own, '([0-9]+|[일이삼사오육칠팔구])동$', '동')]) AS name,
    name <> own AND NOT suffix(own, '가') AS shared, own <> string_split(now.place, ' ')[-1] AS former
  FROM (SELECT *, string_split(place, ' ')[-1] AS own FROM place_dongs) said JOIN (SELECT code, place FROM place_exact) now USING (code)
  -- 세종 is a 시도 and its own 시군구.
  UNION ALL SELECT sido, left(min(code), 5) || '00000', '', [], '', false, false FROM place_regions WHERE sigungu = '' GROUP BY sido
), in_sido AS (
  -- A 시도 may be cut short or run on in the first word, and stands alone after it. Its word is '' from here on.
  SELECT address, pos, CASE WHEN here IS NULL THEN name ELSE '' END AS name,
    last_value(here IGNORE NULLS) OVER (PARTITION BY address ORDER BY pos) AS sido
  FROM (SELECT *, (SELECT arg_max(sido, length(prefix)) FROM place_sido_prefixes
                   WHERE starts_with(words.name, prefix) AND (words.pos = 1 OR words.name = prefix)) AS here FROM words)
), in_town AS (
  SELECT *, last_value(CASE WHEN name = '' OR (sido, name) IN (SELECT (sido, unnest(string_split(sigungu, ' '))) FROM place_regions)
      THEN name END IGNORE NULLS) OVER so_far AS town,
    last_value(CASE WHEN regexp_matches(name, '[읍면]$') THEN name WHEN regexp_matches(name, '[시군구]$|^$') THEN '' END
      IGNORE NULLS) OVER so_far AS township
  FROM in_sido WINDOW so_far AS (PARTITION BY address ORDER BY pos)
), read AS (
  SELECT DISTINCT address, pos, code, place FROM (
    SELECT address, pos, code, place FROM in_town JOIN names USING (sido, name)
    WHERE right(code, 5) = '00000'
       OR ((town = '' OR list_contains(within, town)) AND (right(code, 2) = '00' OR township = '' OR list_contains(within, township)))
    -- A name in force before a former one.
    QUALIFY rank() OVER (PARTITION BY address, pos ORDER BY former, shared) = 1)
)
SELECT * FROM read
QUALIFY count(DISTINCT left(code, 5)) OVER (PARTITION BY address, pos) = 1
  AND (count(*) OVER (PARTITION BY address, pos) = 1 OR max(right(code, 2)) OVER (PARTITION BY address, pos) = '00');
