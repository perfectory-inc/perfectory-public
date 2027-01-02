-- The files the data API finds a land by, part by part (`place_files_stage`). A land is written by the 시도 it was born in,
-- which its first record's need not be, so every region asked is read before the first file is written.

-- step: changed
-- What was written since the documents were: of each land, whether the registry or its numbers say something new, and
-- where it was born by the numbers it had then.
CREATE OR REPLACE TEMP TABLE changed AS
SELECT place_id, true AS anew FROM @registry_all@ WHERE unit = 'parcel' AND @regions@ AND version_seq > @registry_said@
UNION ALL SELECT place_id, true FROM @bridge_all@ WHERE unit = 'parcel' AND @regions@ AND version_seq > @bridge_said@
UNION ALL SELECT place_id, false FROM @marker_all@ WHERE version_seq > @marker_said@;
INSERT INTO born_before SELECT * FROM (SELECT place_id, @born_in@ AS born_in FROM (@lines_said@) GROUP BY place_id)
WHERE substr(born_in, 1, 2) IN (@said@);

-- step: region
CREATE OR REPLACE TEMP TABLE lands AS @lands@;
CREATE OR REPLACE TEMP TABLE lines AS @lines@;

-- step: told
-- The lands of one first digit of the id: the numbers of a whole 시도 put in lists at once are more than the memory holds.
CREATE OR REPLACE TEMP TABLE told AS
SELECT l.place_id, l.status, l.redirect_to, l.now_at, n.born_in, n.numbers, coalesce(l.current_code, n.numbers[1].pnu) AS shown
FROM (SELECT * FROM lands WHERE starts_with(place_id, '@digit@')) l LEFT JOIN (
  SELECT place_id, @born_in@ AS born_in,
    list({'pnu': code, 'from': nullif(valid_from, '@unknown@'), 'until': valid_to}
      ORDER BY valid_to IS NOT NULL, valid_to DESC, valid_from DESC, code) AS numbers
  FROM lines WHERE starts_with(place_id, '@digit@') GROUP BY place_id) n USING (place_id);
INSERT INTO counted SELECT substr(born_in, 1, 2), count(*) FILTER (status = 'current'), count(*) FROM told GROUP BY 1;
INSERT INTO merged SELECT place_id, redirect_to FROM told WHERE redirect_to IS NOT NULL AND born_in IS NOT NULL;

-- step: places
SELECT born_in || place_id AS key, place_id, status, shown, numbers, now_at, redirect_to FROM told
WHERE born_in IS NOT NULL AND (substr(born_in, 1, 2) NOT IN (@said@)
  OR place_id IN (SELECT place_id FROM changed WHERE starts_with(place_id, '@digit@')))

-- step: numbers
SELECT n.pnu, place_id, born_in, shown, status, now_at, redirect_to, n."until" AS valid_to
FROM (SELECT * EXCLUDE (numbers), unnest(numbers) AS n FROM told WHERE born_in IS NOT NULL)

-- step: targets
-- shortcut: one redirect is followed, as the registry does; a chain of them is refused.
CREATE OR REPLACE TEMP TABLE targets AS
SELECT m.place_id AS merged, t.place_id, t.born_in, t.shown, t.status, t.now_at
FROM merged m LEFT JOIN (
  SELECT DISTINCT place_id, born_in, shown, status, now_at FROM @numbers@
  WHERE redirect_to IS NULL AND place_id IN (SELECT redirect_to FROM merged)) t ON t.place_id = m.redirect_to;

-- step: write numbers
SELECT n.pnu AS key, coalesce(t.born_in, n.born_in) AS born_in, coalesce(t.place_id, n.place_id) AS place_id,
  CASE WHEN coalesce(t.shown, n.shown) <> n.pnu THEN coalesce(t.shown, n.shown) ELSE '' END AS pnu,
  CASE coalesce(t.status, n.status) WHEN 'current' THEN 'standing' ELSE 'ended' END AS status,
  coalesce(t.now_at, n.now_at, '') AS now_at
FROM (SELECT * FROM (SELECT *, @newest@ AS newest FROM @numbers@) WHERE newest = 1) n
  LEFT JOIN targets t ON t.merged = n.place_id

-- step: write ids
SELECT i.place_id AS key, coalesce(t.born_in, i.born_in) AS born_in, coalesce(t.place_id, '') AS place_id
FROM @ids@ i LEFT JOIN targets t ON t.merged = i.place_id

-- step: points
CREATE OR REPLACE TEMP TABLE points AS
SELECT place_id, round(marker_lon, 6) AS lon, round(marker_lat, 6) AS lat FROM (@markers@) WHERE marker_lon IS NOT NULL;

-- step: write places
SELECT t.key, CASE WHEN t.redirect_to IS NULL THEN to_json({
    'place_id': t.place_id, 'status': CASE t.status WHEN 'current' THEN 'standing' ELSE 'ended' END, 'pnu': t.shown,
    'numbers': t.numbers, 'lon': p.lon, 'lat': p.lat, 'now_at': t.now_at})::VARCHAR END AS value, false AS other_source
FROM @places@ t LEFT JOIN points p ON p.place_id = t.place_id AND t.status = 'current'
UNION ALL SELECT key, NULL, false
FROM (SELECT born_in || place_id AS key FROM born_before WHERE starts_with(born_in, '@sido@')) ANTI JOIN @places@ t USING (key)
