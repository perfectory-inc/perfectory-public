"""One question of production, asked once and deleted with this file (contract_check.ONCE): of the building registers'
titles whose number no lot holds, the lot the land history says their land went to and the lot today's road address
ledger gives the address they carry; whether the building stands there already, whether what stands there is older than
the merger, and whether a closure or demolition record tells of the building. The road address is asked of the titles
whose number a lot does hold too: how often it gives that lot is how far it can be trusted. Beside it, whether a
renumbered lot's page under its new number holds all the former one said, and how many factories stand on lots before
and after their documents by place. The door and its second look are door_comparison.py's; the answer is counts alone."""

import json
import tempfile

from foundation_dagster import door_comparison

NAME = "unplaced_titles"
TITLES = "silver.building_register_title"
CLOSED, RAZED = "silver.building_register_closed_main", "silver.building_permit_demolition_loss"
ROADS, FURTHER = "silver.juso_road_address", "silver.juso_related_lot"
HISTORY = "(SELECT *, TRY_CAST(pnu AS UBIGINT) AS lot FROM lakehouse.silver.land_transfer_history " \
          "WHERE row_state IS DISTINCT FROM 'removed')"
# When an entry was made, as one number to order the entries of a lot by.
MADE = "coalesce(date_diff('day', DATE '1900-01-01', TRY_CAST(moved_at AS DATE)), 0)"
# The lot an entry names, in its own dong: a conversion goes from the forest ledger (2) to the land ledger (1), and
# lots of two ledgers are never merged.
NAMED = """(lot // 1000000000 * 1000000000 + coalesce(TRY_CAST(named.main AS UBIGINT), 0) * 10000
    + coalesce(TRY_CAST(named.sub AS UBIGINT), 0) + 100000000 * CASE WHEN named.hill = '산' OR reason_code = '10' THEN 2
      WHEN reason_code = '11' THEN 1 ELSE lot // 100000000 % 10 END)"""
# The table already built by place, and its last snapshot by number.
FACTORIES, BY_NUMBER_LAST = "gold.parcel_factory", 5_520_746_073_863_675_535
SENTENCE = "regexp_extract(trim(reason), '^(산)? ?([0-9]{1,4})(?:-([0-9]{1,4}))? ?번', ['hill', 'main', 'sub']) AS named"
DIGITS = "nullif(regexp_replace(coalesce({}, ''), '[^0-9]', '', 'g'), '')"
# The register's road address as the loads read it (place_identity_stage/address.sql's place_register_road): the road,
# one word however it was spaced, and the building's two numbers. An underground one is not read.
ROAD = r"""regexp_extract(regexp_replace(road_address_raw, '(로|길)\s+([0-9]+번?[가-하]?길)(\s)', '\1\2\3', 'g'),
        '^\S+\s+(?:.+?\s+)?(\S+(?:로|길))\s+([0-9]+)(?:-([0-9]+))?', ['name', 'main', 'sub'])"""
USE = "CASE left(use, 2) WHEN '17' THEN 'factory' WHEN '18' THEN 'warehouse' ELSE 'other' END"


def by_road(rows):
    """`rows` with the lot today's road address ledger gives the address each carries, or why it gives none."""
    return f"""SELECT r.*, stands.lot AS road_lot, wider, if(lots = 1, stands.place, NULL) AS road_place,
    CASE WHEN NOT written THEN 'none written' WHEN r.road IS NULL THEN 'not read' WHEN stands.road IS NULL THEN 'no such address'
      WHEN lots = 0 THEN 'its lot does not stand' WHEN lots > 1 THEN 'several lots' WHEN ended THEN 'one lot, the address ended'
      ELSE 'one lot' END AS found
  FROM (SELECT t.*, coalesce(now, pnu // 1000000000) AS dong FROM {rows} t LEFT JOIN codes ON code = pnu // 1000000000) r
    LEFT JOIN stands ON sigungu = dong // 100000 AND stands.road = r.road"""


def on_it(name):
    """Whether the building stands on a lot already, by `name`, what stands there beside it."""
    return f"""WHEN {name}.pk IS NULL THEN 'no building there' WHEN {name}.same THEN 'the same building'
      WHEN coalesce(area, 0) = 0 OR approved IS NULL OR use = '' THEN 'cannot be told' WHEN {name}.alike THEN 'nearly the same'
      ELSE 'another building' END"""


def statements():
    current = door_comparison.current_rows
    yield f"""CREATE TABLE numbers AS SELECT TRY_CAST(pnu AS UBIGINT) AS pnu, hash(place_id) AS place
  FROM ({current(door_comparison.NUMBERS, 'pnu, place_id', 'TRUE', f'lakehouse.{door_comparison.NUMBERS}')})"""
    columns = "mgm_bldrgst_pk, pnu, purpose_code_raw, floor_area_m2, approval_date_raw, road_address_raw"
    yield f"""CREATE TABLE titles AS SELECT * EXCLUDE (road),
    if(road.name <> '', hash(road.name, TRY_CAST(road.main AS INTEGER), coalesce(TRY_CAST(road.sub AS INTEGER), 0)), NULL) AS road
  FROM (SELECT mgm_bldrgst_pk AS pk, TRY_CAST(pnu AS UBIGINT) AS pnu,
      regexp_full_match(pnu, '[0-9]{{10}}[1289][0-9]{{8}}') AND substr(pnu, 12, 4) <> '0000' AS whole,
      trim(coalesce(purpose_code_raw, '')) AS use, round(floor_area_m2, 2) AS area, {DIGITS.format('approval_date_raw')} AS approved,
      trim(coalesce(road_address_raw, '')) <> '' AS written, {ROAD} AS road
    FROM ({current(TITLES, columns, 'TRUE', '{source}')}) WHERE regexp_full_match(pnu, '[0-9]{{19}}'))"""
    yield "CREATE TABLE registered AS SELECT DISTINCT pnu // 1000000000 AS code FROM numbers"
    yield """CREATE TABLE other_codes AS WITH former AS (
    SELECT TRY_CAST(code AS UBIGINT) AS code, TRY_CAST(current_code AS UBIGINT) AS current_code, hops
    FROM lakehouse.silver.legal_dong_code_current WHERE status = 'current' AND hops > 0
    QUALIFY count(*) OVER (PARTITION BY current_code ORDER BY hops) = hops),
  dong AS (FROM former UNION ALL SELECT DISTINCT current_code, current_code, 0 FROM former),
  known AS (SELECT code AS held, current_code, hops AS held_hops FROM dong WHERE code IN (FROM registered))
  SELECT code, held FROM dong JOIN known USING (current_code) WHERE hops > held_hops OR code NOT IN (SELECT held FROM known)"""
    yield """CREATE TABLE lost AS WITH missed AS (SELECT * FROM titles ANTI JOIN numbers USING (pnu)),
  again AS (SELECT asked, count(DISTINCT place) AS places FROM (
      SELECT DISTINCT missed.pnu AS asked, held * 1000000000 + missed.pnu % 1000000000 AS pnu
      FROM missed JOIN other_codes ON code = missed.pnu // 1000000000) JOIN numbers USING (pnu) GROUP BY asked)
  SELECT missed.* FROM missed LEFT JOIN again ON asked = pnu WHERE places IS DISTINCT FROM 1"""
    # Today's road addresses, each with its lot: an address that ended stands where it last did, and is read only where
    # none is in force (place_identity_stage/place.sql). The code of a dong is the one in force on both sides.
    yield """CREATE TABLE codes AS SELECT TRY_CAST(code AS UBIGINT) AS code, TRY_CAST(current_code AS UBIGINT) AS now
  FROM lakehouse.silver.legal_dong_code_current WHERE status = 'current' AND hops > 0"""
    columns = "road_address_management_no, pnu, road_name, building_main_no, building_sub_no, ended"
    ledger = f"(SELECT * REPLACE (NULL::VARCHAR AS row_state), row_state IS NOT NULL AS ended FROM lakehouse.{ROADS})"
    yield f"""CREATE TABLE addresses AS SELECT address, pnu, coalesce(now, pnu // 1000000000) AS dong, road, ended
  FROM (SELECT hash(road_address_management_no) AS address, TRY_CAST(pnu AS UBIGINT) AS pnu, ended,
      hash(road_name, CAST(building_main_no AS INTEGER), CAST(building_sub_no AS INTEGER)) AS road
    FROM ({current(ROADS, columns, 'NOT underground', ledger)})) LEFT JOIN codes ON code = pnu // 1000000000"""
    yield f"""CREATE TABLE further AS SELECT hash(road_address_management_no) AS address, TRY_CAST(pnu AS UBIGINT) AS pnu
  FROM ({current(FURTHER, 'road_address_management_no, pnu', 'TRUE', f'lakehouse.{FURTHER}')})"""
    yield """CREATE TABLE lots AS WITH named AS (SELECT pnu FROM addresses UNION SELECT pnu FROM further),
  missed AS (FROM named ANTI JOIN numbers USING (pnu))
  SELECT pnu, place FROM named JOIN numbers USING (pnu)
  UNION ALL SELECT named, min(place) FROM (SELECT DISTINCT missed.pnu AS named, held * 1000000000 + missed.pnu % 1000000000 AS pnu
      FROM missed JOIN other_codes ON code = missed.pnu // 1000000000) JOIN numbers USING (pnu)
    GROUP BY named HAVING count(DISTINCT place) = 1"""
    yield """CREATE TABLE stands AS SELECT dong // 100000 AS sigungu, road, bool_and(ended) AS ended,
    bool_or(address IN (SELECT address FROM further)) AS wider, count(DISTINCT place) AS lots, min(place) AS place,
    arg_min(dong * 1000000000 + pnu % 1000000000, place) AS lot
  FROM (SELECT *, bool_and(ended) OVER (PARTITION BY dong // 100000, road) AS none_now FROM addresses) LEFT JOIN lots USING (pnu)
  WHERE ended = none_now GROUP BY ALL"""
    yield """CREATE TABLE further_lots AS SELECT DISTINCT dong // 100000 AS sigungu, road, place
  FROM addresses JOIN (SELECT address, place FROM further JOIN lots USING (pnu)) USING (address) WHERE NOT ended"""
    yield f"CREATE TABLE led AS {by_road('lost')}"
    # A number and the other spellings of its dong: the history is written again under the code in force.
    yield """CREATE TABLE spelled AS SELECT pnu AS asked, pnu AS lot FROM lost
  UNION SELECT pnu, held * 1000000000 + pnu % 1000000000 FROM lost JOIN other_codes ON code = pnu // 1000000000"""
    # Every lot's last closing entry and the lot it names; where a lot's own page names none, the lot whose page says it
    # took that one in (`12-3, 산 4번과 합병`, `산 5번에서 등록전환`); with the place the named one is today.
    yield f"""CREATE TABLE steps AS WITH entries AS (SELECT lot, reason_code, moved_at, {MADE} * 1000000
      + least(coalesce(transfer_history_seq, 0), 999999) AS made, {SENTENCE}
    FROM {HISTORY} WHERE contains(reason, '말소') OR contains(reason, '폐쇄')),
  closings AS (SELECT lot, max(made) // 1000000 AS day, arg_max(coalesce(TRY_CAST(reason_code AS INTEGER), 0), made) AS code,
      nullif(arg_max(CASE WHEN named.main <> '' THEN {NAMED} ELSE 0 END, made), 0) AS went
    FROM entries WHERE lot IS NOT NULL GROUP BY lot),
  said AS (SELECT lot, reason_code, {MADE} AS day,
      unnest(string_split(regexp_extract(trim(reason), '^(.+?) ?번(?:과 합병|에서 등록전환)$', 1), ',')) || '번' AS reason
    FROM {HISTORY} WHERE reason_code IN ('30', '10') AND lot IS NOT NULL),
  taken AS (SELECT {NAMED} AS lot, max(day) AS day, if(arg_max(reason_code, day) = '30', 31, 11) AS code, arg_max(lot, day) AS went
    FROM (SELECT *, {SENTENCE} FROM said) WHERE named.main <> '' GROUP BY ALL),
  pages AS (SELECT lot, if(closings.went IS NULL AND taken.went IS NOT NULL, taken, closings) AS told,
      closings.went IS NULL AND taken.went IS NOT NULL AS other_page FROM closings FULL JOIN taken USING (lot))
  SELECT lot, told.day, told.code, told.went, other_page, place FROM pages LEFT JOIN numbers ON pnu = told.went"""
    yield """CREATE TABLE ends AS WITH RECURSIVE walk(asked, start, first_code, day, first_went, lot, hops, merged, other_page, place) AS (
    SELECT asked, lot, NULL::INTEGER, NULL::BIGINT, NULL::UBIGINT, lot, 0, FALSE, FALSE, NULL::UBIGINT FROM spelled
    UNION ALL SELECT asked, start, coalesce(first_code, code), coalesce(walk.day, steps.day), coalesce(first_went, went), went,
      hops + 1, merged OR code <> 11, walk.other_page OR steps.other_page, steps.place
    FROM walk JOIN steps USING (lot) WHERE walk.place IS NULL AND went IS NOT NULL AND hops < 20)
  SELECT walk.*, steps.code AS closed_by FROM walk LEFT JOIN steps ON steps.lot = walk.start
  QUALIFY row_number() OVER (PARTITION BY asked ORDER BY walk.place IS NULL, hops DESC, closed_by NULLS LAST, start) = 1"""
    yield f"""CREATE TABLE heard AS SELECT asked, bool_or(coalesce(erased_at, '') <> '') AS erased,
    arg_max(coalesce(reason_code, ''), {MADE} * 1000000 + least(coalesce(transfer_history_seq, 0), 999999)) AS last_code
  FROM {HISTORY} JOIN spelled USING (lot) GROUP BY asked"""
    yield """CREATE TABLE reached AS SELECT pk, 'merger' AS way, place, strftime(DATE '1900-01-01' + CAST(nullif(day, 0) AS INTEGER), '%Y%m%d') AS went_on
  FROM lost JOIN ends ON asked = pnu WHERE place IS NOT NULL
  UNION ALL SELECT pk, 'road', road_place, NULL FROM led WHERE road_place IS NOT NULL"""
    yield """CREATE TABLE there AS SELECT DISTINCT place, use, area, approved FROM titles
  JOIN (SELECT * FROM numbers WHERE place IN (SELECT place FROM reached)) USING (pnu)"""
    closed = "mgmt_key, pnu, main_purps_cd, tot_area, use_apr_day"
    yield f"""CREATE TABLE closed AS SELECT DISTINCT mgmt_key AS pk, TRY_CAST(pnu AS UBIGINT) AS pnu,
    trim(coalesce(main_purps_cd, '')) AS use, round(TRY_CAST(tot_area AS DOUBLE), 2) AS area, {DIGITS.format('use_apr_day')} AS approved
  FROM ({current(CLOSED, closed, 'TRUE', f'lakehouse.{CLOSED}')})"""
    razed = "pnu, total_floor_area_m2, demolition_loss_date, demolition_end_date"
    yield f"""CREATE TABLE razed AS SELECT DISTINCT TRY_CAST(pnu AS UBIGINT) AS pnu, round(TRY_CAST(total_floor_area_m2 AS DOUBLE), 2) AS area,
    coalesce({DIGITS.format('demolition_loss_date')}, {DIGITS.format('demolition_end_date')}) AS razed_on
  FROM ({current(RAZED, razed, 'TRUE', f'lakehouse.{RAZED}')})"""
    yield f"""CREATE TABLE judged AS WITH
  beside AS (SELECT pk, way, bool_or(coalesce(lost.area > 0 AND there.area = lost.area AND there.approved = lost.approved AND there.use = lost.use, FALSE)) AS same,
      bool_or(coalesce(lost.area > 0 AND there.area = lost.area AND (there.approved = lost.approved OR there.use = lost.use), FALSE)) AS alike,
      bool_or(there.approved < went_on) AS older, bool_or(there.approved >= went_on) AS newer
    FROM lost JOIN reached USING (pk) JOIN there USING (place) GROUP BY pk, way),
  shut AS (SELECT pk, bool_or(itself) AS itself FROM (SELECT pk, TRUE AS itself FROM lost SEMI JOIN closed USING (pk)
      UNION ALL SELECT pk, FALSE FROM lost SEMI JOIN closed USING (pnu, use, area, approved) WHERE area > 0) GROUP BY pk),
  gone AS (SELECT pk, bool_or(coalesce(razed.area = lost.area AND lost.area > 0, FALSE)) AS same, bool_or(here) AS here FROM lost JOIN (
      SELECT pk, razed.*, TRUE AS here FROM lost JOIN spelled ON asked = lost.pnu JOIN razed ON razed.pnu = lot
      UNION ALL SELECT pk, razed.*, FALSE FROM reached JOIN numbers USING (place) JOIN razed USING (pnu)) razed USING (pk)
    WHERE (here OR (razed.area = lost.area AND lost.area > 0)) AND (razed_on >= approved) IS DISTINCT FROM FALSE GROUP BY pk)
  SELECT pk, led.pnu, ends.place, {USE} AS use,
    CASE WHEN NOT whole THEN 'no lot number' WHEN hops > 0 THEN if(merged, 'merged', 'converted') WHEN closed_by IS NOT NULL THEN 'closed, names no lot'
      WHEN last_code IS NULL THEN 'no entry' WHEN erased THEN 'erased, no closing entry' ELSE 'entries, none closes it' END AS ended, ends.other_page,
    CASE WHEN ends.place IS NULL THEN 'no lot reached' {on_it('merger')} AS there,
    CASE WHEN merger.older AND merger.newer THEN 'some built since' WHEN merger.older THEN 'all built before'
      WHEN merger.newer THEN 'all built since' WHEN merger.pk IS NOT NULL THEN 'no day known' END AS stood, approved >= went_on AS built_since,
    CASE WHEN itself THEN 'closed itself' WHEN shut.pk IS NOT NULL THEN 'the same one closed' END AS closed,
    CASE WHEN gone.same AND here THEN 'razed, the same area' WHEN gone.same THEN 'razed after it went, the same area'
      WHEN gone.pk IS NOT NULL THEN 'something razed on the lot' END AS razed,
    shut.pk IS NOT NULL OR coalesce(gone.same, FALSE) AS gone, found, wider, road_place,
    CASE WHEN road_place IS NOT NULL THEN CASE {on_it('road')} END AS road_there,
    CASE WHEN road_place = ends.place THEN 'the same lot' WHEN further_lots.place IS NOT NULL THEN 'a further lot of it'
      WHEN road_place <> ends.place THEN 'another lot' END AS road_says
  FROM led JOIN ends ON asked = pnu LEFT JOIN heard USING (asked) LEFT JOIN shut USING (pk) LEFT JOIN gone USING (pk)
    LEFT JOIN (FROM beside WHERE way = 'merger') merger USING (pk) LEFT JOIN (FROM beside WHERE way = 'road') road USING (pk)
    LEFT JOIN (SELECT pk, went_on FROM reached WHERE way = 'merger') USING (pk)
    LEFT JOIN further_lots ON road_place IS NOT NULL AND sigungu = dong // 100000 AND further_lots.road = led.road AND further_lots.place = ends.place"""


COUNTS = "count(*) AS rows, count(DISTINCT pnu) AS numbers, count(DISTINCT {}) AS places"
ANSWER = f"""SELECT 'there' AS part, ended, other_page, there, closed, razed, use, {COUNTS.format('place')} FROM judged GROUP BY ALL
UNION ALL BY NAME SELECT 'days' AS part, ended, there, stood, built_since, road_says, gone, use, {COUNTS.format('place')}
FROM judged WHERE place IS NOT NULL GROUP BY ALL
UNION ALL BY NAME SELECT 'road' AS part, ended, found, wider, road_says, road_there, gone, use, {COUNTS.format('road_place')}
FROM judged GROUP BY ALL
UNION ALL BY NAME SELECT 'all' AS part, use, {COUNTS.format('place')} FROM judged GROUP BY ALL ORDER BY ALL"""
# The same address asked of the titles that hang on a lot by their number: `took_in`, a lot other land was merged into.
PLACED = f"""SELECT 'placed' AS part, *, count(*) AS rows FROM (SELECT {USE} AS use, found, wider, own IN (SELECT went FROM steps WHERE went IS NOT NULL) AS took_in,
  CASE WHEN road_place = own_place THEN 'the same lot' WHEN further_lots.place IS NOT NULL THEN 'a further lot of it'
    WHEN road_lot // 10000 = own // 10000 THEN 'the same main number' WHEN road_lot // 1000000000 = dong THEN 'the same dong'
    WHEN road_place IS NOT NULL THEN 'another dong' END AS road_says
FROM (SELECT * EXCLUDE (place), place AS own_place, dong * 1000000000 + pnu % 1000000000 AS own FROM ({by_road('titles')}) JOIN numbers USING (pnu)) t
  LEFT JOIN further_lots ON sigungu = dong // 100000 AND further_lots.road = t.road AND further_lots.place = own_place)
GROUP BY ALL ORDER BY ALL"""

# A document takes a renumbered lot's rows of a table keyed by the lot under one number (place_door.rs one_number_a_place),
# which leaves nothing out only where the source wrote the lot's whole page again under the new one; its moves it takes
# under both. Of the lots whose dong's code changed since 2026, all of 인천's and one in ONE_IN of the others': the entries
# of the former page that the new one lacks. A right is told by its serial and by its unit, for the serials may be given anew;
# an owner by the unit and the place in its list, for who owns it changes by itself; a move also with its words, for the
# document shows a move told under both numbers once only where they are the same.
ONE_IN = 20
PAGES = [("land_transfer_history", "reason_code, moved_at"), ("land_transfer_history", "reason_code, moved_at, reason"),
         ("land_right_registration", "right_serial_no"),
         ("land_right_registration", "dong_name, floor_name, ho_name, room_name"),
         ("land_right_registration", "dong_name, floor_name, ho_name, room_name", True), ("land_use_plan", "zone_code, inclusion_code"),
         ("land_ownership", "collective_building_serial_no, co_owner_serial_no")]


ASKED = "TRY_CAST(pnu AS UBIGINT) IN (SELECT unnest([former, renumbered]) FROM pairs)"
# The rights of today were written under the key of before 2026-12-26, all of a serial's at once, and no row says that a unit
# left it: by the key of now a unit the serial's last writing left out would still stand.
KEY_OF_NOW, KEY_WRITTEN_BY = "right_serial_no, dong_name, floor_name, ho_name, room_name ORDER BY", "right_serial_no ORDER BY"


def of_renumbered(table, columns, said, by_the_key_of_now=False):
    """The start of a SELECT: `pairs`, the two numbers of each lot asked and the day of the change, and `said`, what the
    `columns` of `table` hold under either."""
    rows = door_comparison.current_rows(f"silver.{table}", f"pnu, {columns}", ASKED, f"lakehouse.silver.{table}")
    if table == "land_right_registration" and not by_the_key_of_now:
        assert KEY_OF_NOW in rows, rows
        rows = rows.replace(KEY_OF_NOW, KEY_WRITTEN_BY)
    return f"""WITH dongs AS (SELECT TRY_CAST(code AS UBIGINT) AS code, TRY_CAST(current_code AS UBIGINT) AS now, last_hop_effective AS day
    FROM lakehouse.silver.legal_dong_code_current WHERE status = 'current' AND hops > 0 AND last_hop_effective >= '2026'),
  pairs AS MATERIALIZED (SELECT pnu AS former, now * 1000000000 + pnu % 1000000000 AS renumbered, day
    FROM numbers JOIN dongs ON code = pnu // 1000000000 WHERE code // 100000000 = 28 OR hash(pnu % 1000000000) % {ONE_IN} = 0),
  said AS MATERIALIZED (SELECT DISTINCT TRY_CAST(pnu AS UBIGINT) AS lot, {said}
    FROM ({rows}))"""


def pages(table, entry, by_the_key_of_now=False):
    """One SELECT: the entries `table` holds of a renumbered lot's former number and not of its new one."""
    told_by = entry + (" (by the key of now)" if by_the_key_of_now else "")
    return f"""{of_renumbered(table, entry, f"hash({entry}) AS entry, CAST({entry.split(',')[0]} AS VARCHAR) AS what",
                              by_the_key_of_now)}
SELECT 'pages' AS part, '{table}' AS source, '{told_by}' AS told_by, former // 100000000000000000 AS sido,
  renumbered IN (SELECT lot FROM said) AS new_page, count(DISTINCT former) AS lots, count(*) AS entries,
  count(*) FILTER (again.lot IS NULL) AS missing, count(DISTINCT former) FILTER (again.lot IS NULL) AS lots_missing_some,
  approx_top_k(said.what, 8) FILTER (again.lot IS NULL) AS mostly
FROM pairs JOIN said ON said.lot = former LEFT JOIN said again ON again.lot = renumbered AND again.entry = said.entry
GROUP BY ALL ORDER BY ALL"""


def new_moves():
    """One SELECT: the moves a renumbered lot's new page tells and its former one does not, by what and when they were."""
    return f"""{of_renumbered("land_transfer_history", "reason_code, moved_at", "reason_code, replace(moved_at, '-', '') AS moved")}
SELECT 'new moves' AS part, former // 100000000000000000 AS sido, reason_code, CASE WHEN coalesce(moved, '') = '' THEN 'no day'
    WHEN moved < day THEN 'before the change' WHEN moved = day THEN 'on its day' ELSE 'after it' END AS moved_on,
  count(DISTINCT former) AS lots, count(*) AS entries
FROM pairs JOIN said ON said.lot = renumbered WHERE NOT EXISTS (FROM said was WHERE was.lot = former
  AND was.reason_code IS NOT DISTINCT FROM said.reason_code AND was.moved IS NOT DISTINCT FROM said.moved)
GROUP BY ALL ORDER BY ALL"""


def lacked_rights():
    """One SELECT: the rights only one of a renumbered lot's two pages tells, where it has both (`lacked`: the former): closed
    or not, whether the other page tells the serial, or the same share of a unit so numbered in a 동 written otherwise, and
    what the new page tells `instead` of all the lot lacks: units named anew lose nothing, and leave the shares the same.
    `told_in` is the edition that last wrote the right, `told_there_in` the last one to tell the unit on the other page:
    none where that page never did."""
    unit = ["dong_name", "floor_name", "ho_name", "room_name"]
    columns = ", ".join(["right_serial_no", *unit, "right_ratio", "closure_kind_name", "source_snapshot_id"])

    def only(page, other):
        def told(*same):
            alike = " AND ".join(f"new.{column} IS NOT DISTINCT FROM was.{column}" for column in same)
            return f"EXISTS (FROM said new WHERE new.lot = {other} AND {alike})"

        return f"""SELECT former, {page} = former AS lacked, right_ratio, closure_kind_name AS closure,
    {told("right_serial_no")} AS serial_told, {told(*unit[1:], "right_ratio")} AS dong_written_otherwise,
    was.source_snapshot_id AS told_in, once.source_snapshot_id AS told_there_in
  FROM pairs JOIN said was ON was.lot = {page} LEFT JOIN once ON once.lot = {other}
    AND {" AND ".join(f"once.{column} IS NOT DISTINCT FROM was.{column}" for column in unit)}
  WHERE {other} IN (SELECT lot FROM said) AND NOT {told(*unit)}"""

    return f"""{of_renumbered("land_right_registration", columns, columns)},
  once AS MATERIALIZED (SELECT TRY_CAST(pnu AS UBIGINT) AS lot, {", ".join(unit)}, max(source_snapshot_id) AS source_snapshot_id
    FROM lakehouse.silver.land_right_registration WHERE row_state IS DISTINCT FROM 'removed' AND {ASKED} GROUP BY ALL),
  apart AS MATERIALIZED ({only("former", "renumbered")} UNION ALL {only("renumbered", "former")}),
  lots AS (SELECT former, CASE WHEN count_if(lacked) = 0 THEN 'only more' WHEN count_if(NOT lacked) = 0 THEN 'nothing'
      WHEN list_sort(list(right_ratio) FILTER (lacked)) = list_sort(list(right_ratio) FILTER (NOT lacked)) THEN 'the same shares'
      WHEN count_if(NOT lacked) >= count_if(lacked) THEN 'as many or more' ELSE 'fewer' END AS instead FROM apart GROUP BY former)
SELECT 'lacked rights' AS part, former // 100000000000000000 AS sido, lacked, instead, closure, serial_told, dong_written_otherwise,
  told_in, told_there_in, count(DISTINCT former) AS lots, count(*) AS rights
FROM apart JOIN lots USING (former) GROUP BY ALL ORDER BY ALL"""


def factories():
    """The factories the documents by number told of, and those the documents by place do."""
    rows = door_comparison.current_rows(FACTORIES, "factory_total", "TRUE", f"lakehouse.{FACTORIES}{{at}}")
    by_number = rows.replace("{at}", f" AT (VERSION => {BY_NUMBER_LAST})").replace("PARTITION BY place_id", "PARTITION BY pnu")
    return f"""SELECT 'factories' AS part, built, count(*) AS documents, CAST(sum(factory_total) AS BIGINT) AS factories
FROM (SELECT 'by number' AS built, * FROM ({by_number}) UNION ALL SELECT 'by place', * FROM ({rows.replace("{at}", "")}))
GROUP BY ALL ORDER BY built"""


def ask(read, log):
    def tell(rows):
        for row in rows:
            log(f"{NAME}: " + json.dumps({key: value for key, value in row.items() if value is not None}, ensure_ascii=False))

    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        kept = [f"ATTACH IF NOT EXISTS '{work}/kept.duckdb' AS kept", "USE kept"]
        tell(door_comparison.answered(read, NAME, TITLES, door_comparison.script([*kept, *statements()], ANSWER)))
        # What is not counted is told, and leaves what was asked first answered.
        for part, answer in [("placed", PLACED), *(("pages", pages(*one)) for one in PAGES), ("new moves", new_moves()),
                             ("lacked rights", lacked_rights()), ("factories", factories())]:
            [answer] = read([(TITLES, door_comparison.script(kept, answer), None)])
            tell(answer["rows"] or [{"part": part, "error": answer.get("error")}])
