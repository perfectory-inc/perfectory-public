-- What each row's address offers the address joins, and every PNU the run asks the served parcels
-- about. It was `address_pnu.candidates` (Python's regexes over the
-- text) and `place_identity_resolver.candidate_pnus`; reference.sql runs first.
--
-- Input: place_rows(_row BIGINT, pnu VARCHAR, address VARCHAR): a format-valid source PNU or null,
-- and the address text.
-- Output: place_offers(_row, jibun_pnu, jibun_code, reason, road_sido, road_sigungu, road_name,
-- road_main_no, road_sub_no, road_lot), place_asked(pnu), place_roads(road_name). jibun_code is the 법정동 the
-- lot's names read as, also for a lot over 9999 that names no PNU. road_lot is the lot the words of a road
-- address name as well, where the text does not say which it is: '가나로 7' is building 7 of the road and lot 7 of
-- the 법정동 of that name.

-- The address macros are `address.sql`'s; it runs first.

-- '가나시 다라구마바로 7' is a road of that 구. Only a 구 the 시 has is cut off: a road's own name may hold 구.
CREATE OR REPLACE MACRO place_gu_split(t) AS
  CASE WHEN regexp_matches(t, '시 [가-힣]{1,3}구[가-힣][^ ]*(?:로|길) ') THEN
    regexp_replace(t, (SELECT '(' || string_agg(DISTINCT sigungu, '|') || ')([가-힣])' FROM place_regions
                       WHERE contains(sigungu, ' ')), '\1 \2')
  ELSE t END;

-- address_words: the words before any parenthesis, comma or 외, with 산 split from a glued lot and a
-- 시 split from its 구.
CREATE OR REPLACE MACRO place_address_words(a) AS
  flatten(list_transform(place_words(place_gu_split(place_road_joined(place_mountain_split(place_number_joined(place_head(a)))))),
                         lambda w: place_city_pieces(w, place_city_cuts(w))));

CREATE OR REPLACE TEMP TABLE place_words_of AS
SELECT _row, pnu, address, place_address_words(read) AS words
-- A 한자 in parentheses is not where the address ends: '가나리(佳那) 63'. Read here, once: the macro repeats its argument.
FROM (SELECT _row, pnu, coalesce(address, '') AS address,
             regexp_replace(place_hanja_first(coalesce(address, '')), '\(\p{Han}+\)', ' ', 'g') AS read FROM place_rows);

-- sido_code: the 시도 a first word starts with; the longest prefix wins (two prefixes of one length
-- that both start a word are the same prefix).
CREATE OR REPLACE TEMP TABLE place_sido_of AS
SELECT w._row, arg_max(p.sido, length(p.prefix)) AS sido
FROM place_words_of w JOIN place_sido_prefixes p ON len(w.words) > 0 AND starts_with(w.words[1], p.prefix)
GROUP BY w._row;

CREATE OR REPLACE TEMP TABLE place_parsed AS
SELECT _row, pnu, address, words, sido,
       -- jibun_key: the first word from the third on that reads as a lot.
       CASE WHEN len(words) >= 3 AND sido IS NOT NULL THEN
         list_filter(range(3, len(words) + 1), lambda i: regexp_matches(place_lot_word(words, i), place_lot_re()))[1]
       END AS lot_at,
       -- road_key: the first word after the 시도 that is a road with a building number after it.
       CASE WHEN len(words) >= 3 AND sido IS NOT NULL THEN
         list_filter(range(2, len(words)), lambda i:
           length(words[i]) >= 2 AND (suffix(words[i], '로') OR suffix(words[i], '길'))
           AND regexp_matches(words[i + 1], '^(\p{Nd}+)(?:-(\p{Nd}+))?$'))[1]
       END AS road_at
FROM place_words_of LEFT JOIN place_sido_of USING (_row);

CREATE OR REPLACE TEMP TABLE place_keys AS
SELECT _row, pnu, address, sido,
       -- A number after a road name is a building number, not a lot: the place before it must end
       -- in 읍·면·동·리·가.
       CASE WHEN lot_at IS NOT NULL AND regexp_matches(words[lot_at - 1], '(읍|면|동|리|가)$') THEN true
            WHEN lot_at IS NOT NULL THEN false END AS jibun_read,
       -- The 한자 stays where a 법정동 is named with it: without it the name is two places.
       CASE WHEN lot_at IS NOT NULL THEN array_to_string(
         CASE WHEN (sido, array_to_string(words[2:lot_at - 1], ' ')) IN (SELECT (sido, place) FROM place_dongs) THEN words[2:lot_at - 1]
              ELSE list_transform(words[2:lot_at - 1], lambda w: regexp_replace(w, '\p{Han}+', '', 'g')) END, ' ') END AS jibun_place,
       CASE WHEN lot_at IS NOT NULL THEN
         words[lot_at] = '산' OR regexp_extract(place_lot_word(words, lot_at), place_lot_re(), 1) <> '' END AS mountain,
       CASE WHEN lot_at IS NOT NULL THEN place_int(regexp_extract(place_lot_word(words, lot_at), place_lot_re(), 2)) END AS bonbun,
       CASE WHEN lot_at IS NOT NULL THEN coalesce(place_int(nullif(regexp_extract(place_lot_word(words, lot_at), place_lot_re(), 3), '')), 0) END AS bubun,
       CASE WHEN road_at IS NOT NULL THEN
         place_sigungu(words[2:road_at - 1]) END AS road_sigungu,
       CASE WHEN road_at IS NOT NULL THEN words[road_at] END AS road_name,
       CASE WHEN road_at IS NOT NULL THEN place_int(regexp_extract(words[road_at + 1], '^(\p{Nd}+)(?:-(\p{Nd}+))?$', 1)) END AS road_main_no,
       CASE WHEN road_at IS NOT NULL THEN coalesce(place_int(nullif(regexp_extract(words[road_at + 1], '^(\p{Nd}+)(?:-(\p{Nd}+))?$', 2), '')), 0) END AS road_sub_no
FROM place_parsed;

-- candidates: a jibun PNU when the address reads as a lot (its 법정동 by name), else a road key, else why
-- neither. A lot over 9999 names no PNU and no reason, as jibun_pnu returned None.
CREATE OR REPLACE TEMP TABLE place_offers AS
SELECT k._row,
       CASE WHEN k.jibun_read THEN k.lot END AS jibun_pnu,
       CASE WHEN k.jibun_read THEN k.code END AS jibun_code,
       CASE WHEN trim(k.address, py_ws()) = '' THEN 'no_address'
            WHEN k.jibun_read AND k.code IS NULL THEN 'no_legal_dong'
            WHEN k.jibun_read THEN NULL
            WHEN k.road_name IS NOT NULL AND k.region_read THEN NULL
            ELSE 'unparsed' END AS reason,
       CASE WHEN trim(k.address, py_ws()) <> '' AND k.jibun_read IS NOT true AND k.region_read THEN k.sido END AS road_sido,
       CASE WHEN trim(k.address, py_ws()) <> '' AND k.jibun_read IS NOT true AND k.region_read THEN k.road_sigungu END AS road_sigungu,
       CASE WHEN trim(k.address, py_ws()) <> '' AND k.jibun_read IS NOT true AND k.region_read THEN k.road_name END AS road_name,
       CASE WHEN trim(k.address, py_ws()) <> '' AND k.jibun_read IS NOT true AND k.region_read THEN k.road_main_no END AS road_main_no,
       CASE WHEN trim(k.address, py_ws()) <> '' AND k.jibun_read IS NOT true AND k.region_read THEN k.road_sub_no END AS road_sub_no,
       CASE WHEN k.jibun_read IS NOT true AND k.region_read AND NOT k.dong_noted THEN k.lot END AS road_lot
FROM (
  -- A 법정동 whose name ends as a road's does is known by that name; words that are no road address then name its lot.
  SELECT k.* REPLACE (k.jibun_read OR (d.code IS NOT NULL AND k.road_name IS NULL) AS jibun_read), d.code,
         CASE WHEN k.bonbun <= 9999 AND k.bubun <= 9999
              THEN d.code || CASE WHEN k.mountain THEN '2' ELSE '1' END || lpad(CAST(k.bonbun AS VARCHAR), 4, '0')
                   || lpad(CAST(k.bubun AS VARCHAR), 4, '0') END AS lot,
         -- A road is read with its 시군구; without one only where the 시도 has none.
         k.road_sigungu <> '' OR (k.sido, '') IN (SELECT (sido, sigungu) FROM place_regions) AS region_read,
         -- '가나로 7 (다라동)': only a road address is followed by the 법정동 it is in.
         coalesce((k.sido, ltrim(k.road_sigungu || ' ' || regexp_extract(k.address, '\(' || place_s() || '*([^,)' || py_ws() || ']+)', 1)))
                  IN (SELECT (sido, place) FROM place_dongs), false) AS dong_noted
  FROM place_keys k
  LEFT JOIN place_dongs d ON d.sido = k.sido AND d.place = k.jibun_place AND (k.jibun_read OR right(d.code, 5) <> '00000')
) k;

-- candidate_pnus: each code carried to its current legal-dong code, and its earlier forms; a code that
-- splits asks about nothing. Asked for the source PNUs and the lots an address names alike.
CREATE OR REPLACE TEMP TABLE place_asked AS
WITH asked AS (
  SELECT pnu FROM place_rows WHERE pnu IS NOT NULL
  UNION SELECT jibun_pnu FROM place_offers WHERE jibun_pnu IS NOT NULL
  UNION SELECT road_lot FROM place_offers WHERE road_lot IS NOT NULL
), open AS (
  SELECT pnu FROM asked WHERE left(pnu, 10) NOT IN (SELECT code FROM place_ambiguous)
)
SELECT coalesce(r.current_code, left(o.pnu, 10)) || substr(o.pnu, 11) AS pnu
FROM open o LEFT JOIN place_remap r ON r.old_code = left(o.pnu, 10)
UNION
SELECT f.form10 || substr(o.pnu, 11) FROM open o JOIN place_forms f ON f.code10 = left(o.pnu, 10);

CREATE OR REPLACE TEMP TABLE place_roads AS
SELECT DISTINCT road_name FROM place_offers WHERE road_name IS NOT NULL;
