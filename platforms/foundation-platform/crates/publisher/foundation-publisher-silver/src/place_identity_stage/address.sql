-- The macros that read a Korean address: `offers.sql` reads each row's address
-- with them, and a source that parses a lot itself (the court auction search rows) uses the same
-- pattern. Needs `python_values.sql` (py_ws) and nothing else: DuckDB binds a macro's calls when it is
-- made, so `place_address_words` (it reads reference.sql's place_words) stays in offers.sql.

-- Python's \s, \S and \d in a text pattern: Unicode whitespace (str.isspace) and decimal digits.
CREATE OR REPLACE MACRO place_s() AS '[' || py_ws() || ']';
CREATE OR REPLACE MACRO place_ns() AS '[^' || py_ws() || ']';
-- int() of a run of Python digits (the full-width ones are the ones a Korean text holds).
CREATE OR REPLACE MACRO place_int(t) AS TRY_CAST(translate(t, '０１２３４５６７８９', '0123456789') AS BIGINT);

-- The length of the text before the first match of `re` (its group 1 is what comes before), or the
-- whole text's when it does not match.
CREATE OR REPLACE MACRO place_cut(a, re) AS
  CASE WHEN regexp_matches(a, re) THEN length(regexp_extract(a, re, 1)) ELSE length(a) END;

-- address_words, step one: re.split(r"[(,]|\s외\s|(?<=\d)외|외(?=\d)", address, maxsplit=1)[0], the
-- text before the leftmost of the four; the 외 of a road name (남외1길) cuts nothing.
CREATE OR REPLACE MACRO place_head(a) AS
  left(a, least(place_cut(a, '(?s)^(.*?)[(,]'),
                place_cut(a, '(?s)^(.*?)' || place_s() || '외' || place_s()),
                place_cut(a, '(?s)^(.*?\p{Nd})외'),
                place_cut(a, '(?s)^(.*?)외\p{Nd}+(?:번[^길]|번$|[^\p{Nd}번로길]|$)')));

-- One lot or building number is one word after the place it is in, however the source spaced or dashed it:
-- '가나리 63 -10', '가나동번지 63-10번지', '가나리 -63번지'. A number that goes on ('63 -10층') is another one.
CREATE OR REPLACE MACRO place_dash() AS place_s() || '*[-－‐‑‒–—―−]' || place_s() || '*';
CREATE OR REPLACE MACRO place_number_joined(h) AS
  regexp_replace(regexp_replace(h,
    '(\p{Nd})' || place_dash() || '(\p{Nd}+)(번지|' || place_s() || '|$)', '\1-\2\3', 'g'),
    '([^\p{Nd}](?:동|리|가))(?:번지' || place_s() || '*|' || place_dash() || ')(\p{Nd})', '\1 \2', 'g');

-- Step two: re.sub(r"(?<=\s)산(?=\d)", "산 ", head).
CREATE OR REPLACE MACRO place_mountain_split(h) AS
  regexp_replace(h, '(' || place_s() || ')산(\p{Nd})', '\1산 \2', 'g');

-- Step three, per word: re.sub(r"(?<=\S시)(?=\S+구(?:\s|$))", " ", …): a word that ends in 구 is cut
-- after every 시 that has a letter before it and at least two after it (천안시서북구 -> 천안시 서북구).
CREATE OR REPLACE MACRO place_city_cuts(w) AS
  CASE WHEN suffix(w, '구') THEN
    list_filter(range(2, length(w) - 1), lambda i: substr(w, i, 1) = '시')
  ELSE []::BIGINT[] END;
CREATE OR REPLACE MACRO place_city_pieces(w, cuts) AS
  list_transform(range(1, len(cuts) + 2), lambda k:
    substr(w, ([0] || cuts || [length(w)])[k] + 1, ([0] || cuts || [length(w)])[k + 1] - ([0] || cuts || [length(w)])[k]));

-- A road name is one word: '가나로 22번길' and '가나로22번길' are the same road.
CREATE OR REPLACE MACRO place_road_joined(t) AS
  regexp_replace(t, '(로|길)' || place_s() || '+(\p{Nd}+(?:번)?[가-하]?길)(' || place_s() || ')', '\1\2\3', 'g');

-- The register's road address as [도로명, 건물 본번, 부번]: 시도, the 시군구 words if any (세종 has none), the
-- three, then anything. Where it stands is the title's own PNU, not these words: the register writes a
-- 시군구's newest name over an older code.
CREATE OR REPLACE MACRO place_register_road(t) AS
  regexp_extract(place_road_joined(t),
    '^[^ \t\n\x0B\f\r]+[ \t\n\x0B\f\r]+(?:[^\n\r\x{85}\x{2028}\x{2029}]+?[ \t\n\x0B\f\r]+)?([^ \t\n\x0B\f\r]+(?:로|길))[ \t\n\x0B\f\r]+([0-9]+)(?:-([0-9]+))?',
    ['road_name', 'main_no', 'sub_no']);

CREATE OR REPLACE MACRO place_lot_re() AS '^(산)?(\p{Nd}+)(?:-(\p{Nd}+))?(?:번지)?$';
CREATE OR REPLACE MACRO place_lot_word(w, i) AS
  CASE WHEN w[i] = '산' AND i + 1 <= len(w) THEN w[i + 1] ELSE w[i] END;
