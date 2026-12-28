"""One question of production, asked once and deleted with this file (contract_check.ONCE): of the building registers'
titles whose number no lot holds, how the land history says that lot ended, the lot its land went to, whether that lot
has the building already, and whether a closure or demolition record tells of it. Beside it, how many of the documents
made by number a lot keeps, which bounds what their rebuild by place may lose, and how many factories stand on lots
before and after theirs. The door and its second look are door_comparison.py's; the answer is counts alone."""

import json
import tempfile

from foundation_dagster import door_comparison

NAME = "unplaced_titles"
TITLES = "silver.building_register_title"
CLOSED, RAZED = "silver.building_register_closed_main", "silver.building_permit_demolition_loss"
HISTORY = "(SELECT *, TRY_CAST(pnu AS UBIGINT) AS lot FROM lakehouse.silver.land_transfer_history " \
          "WHERE row_state IS DISTINCT FROM 'removed')"
# When an entry was made, as one number to order the entries of a lot by.
MADE = "coalesce(date_diff('day', DATE '1900-01-01', TRY_CAST(moved_at AS DATE)), 0)"
# The lot an entry names, in its own dong: a conversion goes from the forest ledger (2) to the land ledger (1), and
# lots of two ledgers are never merged.
NAMED = """(lot // 1000000000 * 1000000000 + coalesce(TRY_CAST(named.main AS UBIGINT), 0) * 10000
    + coalesce(TRY_CAST(named.sub AS UBIGINT), 0) + 100000000 * CASE WHEN named.hill = '산' OR reason_code = '10' THEN 2
      WHEN reason_code = '11' THEN 1 ELSE lot // 100000000 % 10 END)"""
# The tables served by number whose rebuild by place is still to come.
BY_NUMBER = ("gold.building_profile", "gold.parcel_building_permit", "gold.parcel_demolition", "gold.parcel_energy_use",
             "gold.parcel_ownership", "gold.parcel_register_master", "gold.parcel_sub_parcel", "gold.unit_official_price")
# The table already built by place, and its last snapshot by number.
FACTORIES, BY_NUMBER_LAST = "gold.parcel_factory", 5_520_746_073_863_675_535
SENTENCE = "regexp_extract(trim(reason), '^(산)? ?([0-9]{1,4})(?:-([0-9]{1,4}))? ?번', ['hill', 'main', 'sub']) AS named"
DIGITS = "nullif(regexp_replace(coalesce({}, ''), '[^0-9]', '', 'g'), '')"


def statements():
    current = door_comparison.current_rows
    yield f"""CREATE TABLE numbers AS SELECT TRY_CAST(pnu AS UBIGINT) AS pnu, hash(place_id) AS place
  FROM ({current(door_comparison.NUMBERS, 'pnu, place_id', 'TRUE', f'lakehouse.{door_comparison.NUMBERS}')})"""
    yield f"""CREATE TABLE titles AS SELECT mgm_bldrgst_pk AS pk, TRY_CAST(pnu AS UBIGINT) AS pnu,
    trim(coalesce(purpose_code_raw, '')) AS use, round(floor_area_m2, 2) AS area, {DIGITS.format('approval_date_raw')} AS approved
  FROM ({current(TITLES, 'mgm_bldrgst_pk, pnu, purpose_code_raw, floor_area_m2, approval_date_raw', 'TRUE', '{source}')})
  WHERE regexp_full_match(pnu, '[0-9]{{10}}[1289][0-9]{{8}}') AND substr(pnu, 12, 4) <> '0000'"""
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
    # Why the door does not take a conversion of one lot into one: place_id_release_stage/former_numbers.sql's rules.
    yield f"""CREATE TABLE conversions AS WITH pairs AS (SELECT asked, start AS old, first_went AS new, day FROM ends
      WHERE first_code = 11),
  entries AS (SELECT lot, reason_code, {MADE} AS day, {SENTENCE} FROM {HISTORY}
    WHERE lot IN (SELECT old FROM pairs UNION SELECT new FROM pairs)),
  told AS (SELECT lot, reason_code, day, CASE WHEN named.main <> '' THEN {NAMED} END AS other FROM entries),
  linked AS (SELECT DISTINCT TRY_CAST(predecessor_pnu AS UBIGINT) AS lot FROM lakehouse.silver.parcel_lineage WHERE grade = 'official'),
  kept AS (SELECT asked FROM pairs JOIN (SELECT TRY_CAST(pnu AS UBIGINT) AS old,
        max(date_diff('day', DATE '1900-01-01', TRY_CAST(data_reference_date AS DATE))) AS seen
      FROM lakehouse.silver.land_forest_ledger WHERE TRY_CAST(pnu AS UBIGINT) IN (SELECT old FROM pairs) GROUP BY 1) USING (old)
    WHERE seen > day)
  SELECT asked, concat_ws(', ', if(any_value(old) IN (FROM linked), 'linked', 'not linked'),
      CASE WHEN asked IN (FROM kept) THEN 'on the ledger since' END,
      CASE WHEN NOT coalesce(bool_or(told.lot = new AND reason_code = '10' AND other = old), FALSE) THEN 'one side says so' END,
      CASE WHEN count(DISTINCT other) FILTER (WHERE told.lot = new AND reason_code = '10') > 1
        OR any_value(new) IN (SELECT went FROM steps WHERE code = 11 GROUP BY went HAVING count(*) > 1) THEN 'several into one' END,
      CASE WHEN bool_or(reason_code = '20' AND told.day >= pairs.day) THEN 'split that day or later' END,
      CASE WHEN bool_or(reason_code IN ('30', '31') AND told.day >= pairs.day) THEN 'merged that day or later' END,
      CASE WHEN bool_or(told.lot = old AND told.day > pairs.day AND reason_code NOT IN ('20', '30', '31', '50', '51', '52'))
        THEN 'given again' END) AS why
  FROM (SELECT *, unnest([old, new]) AS lot FROM pairs) AS pairs LEFT JOIN told USING (lot) GROUP BY asked"""
    yield """CREATE TABLE there AS SELECT DISTINCT place, use, area, approved FROM titles
  JOIN (SELECT * FROM numbers WHERE place IN (SELECT place FROM ends WHERE place IS NOT NULL)) USING (pnu)"""
    closed = "mgmt_key, pnu, main_purps_cd, tot_area, use_apr_day"
    yield f"""CREATE TABLE closed AS SELECT DISTINCT mgmt_key AS pk, TRY_CAST(pnu AS UBIGINT) AS pnu,
    trim(coalesce(main_purps_cd, '')) AS use, round(TRY_CAST(tot_area AS DOUBLE), 2) AS area, {DIGITS.format('use_apr_day')} AS approved
  FROM ({current(CLOSED, closed, 'TRUE', f'lakehouse.{CLOSED}')})"""
    razed = "pnu, total_floor_area_m2, demolition_loss_date, demolition_end_date"
    yield f"""CREATE TABLE razed AS SELECT DISTINCT TRY_CAST(pnu AS UBIGINT) AS pnu, round(TRY_CAST(total_floor_area_m2 AS DOUBLE), 2) AS area,
    coalesce({DIGITS.format('demolition_loss_date')}, {DIGITS.format('demolition_end_date')}) AS razed_on
  FROM ({current(RAZED, razed, 'TRUE', f'lakehouse.{RAZED}')})"""
    yield """CREATE TABLE judged AS WITH
  beside AS (SELECT pk, bool_or(coalesce(lost.area > 0 AND there.area = lost.area AND there.approved = lost.approved AND there.use = lost.use, FALSE)) AS same,
      bool_or(coalesce(lost.area > 0 AND there.area = lost.area AND (there.approved = lost.approved OR there.use = lost.use), FALSE)) AS alike
    FROM lost JOIN ends ON asked = pnu JOIN there USING (place) GROUP BY pk),
  shut AS (SELECT pk, bool_or(itself) AS itself FROM (SELECT pk, TRUE AS itself FROM lost SEMI JOIN closed USING (pk)
      UNION ALL SELECT pk, FALSE FROM lost SEMI JOIN closed USING (pnu, use, area, approved) WHERE area > 0) GROUP BY pk),
  gone AS (SELECT pk, bool_or(coalesce(razed.area = lost.area AND lost.area > 0, FALSE)) AS same, bool_or(here) AS here FROM lost JOIN (
      SELECT asked, razed.*, TRUE AS here FROM spelled JOIN razed ON pnu = lot
      UNION ALL SELECT asked, razed.*, FALSE FROM ends JOIN numbers USING (place) JOIN razed USING (pnu)) razed ON asked = lost.pnu
    WHERE (here OR (razed.area = lost.area AND lost.area > 0)) AND (razed_on >= approved) IS DISTINCT FROM FALSE GROUP BY pk)
  SELECT lost.pk, lost.pnu, ends.place,
    CASE left(use, 2) WHEN '17' THEN 'factory' WHEN '18' THEN 'warehouse' ELSE 'other' END AS use,
    CASE WHEN registered.code IS NOT NULL THEN 'stands' WHEN lost.pnu // 1000000000 IN (SELECT code FROM other_codes) THEN 'renamed'
      ELSE 'other' END AS dong,
    CASE WHEN hops > 0 THEN if(merged, 'merged', 'converted') WHEN closed_by IS NOT NULL THEN 'closed, names no lot'
      WHEN last_code IS NULL THEN 'no entry' WHEN erased THEN 'erased, no closing entry' ELSE 'entries, none closes it' END AS ended,
    hops > 1 AS in_steps, ends.other_page, coalesce(last_code IN ('50', '51', '52'), FALSE) AS renamed_last, conversions.why AS conversion,
    CASE WHEN hops = 0 THEN coalesce(lpad(closed_by::VARCHAR, 2, '0'), last_code) END AS entry,
    CASE WHEN ends.place IS NULL THEN 'no lot reached' WHEN beside.pk IS NULL THEN 'no building there' WHEN beside.same THEN 'the same building'
      WHEN coalesce(area, 0) = 0 OR approved IS NULL OR use = '' THEN 'cannot be told' WHEN alike THEN 'nearly the same'
      ELSE 'another building' END AS there,
    CASE WHEN itself THEN 'closed itself' WHEN shut.pk IS NOT NULL THEN 'the same one closed' END AS closed,
    CASE WHEN gone.same AND here THEN 'razed, the same area' WHEN gone.same THEN 'razed after it went, the same area'
      WHEN gone.pk IS NOT NULL THEN 'something razed on the lot' END AS razed
  FROM lost JOIN ends ON asked = pnu LEFT JOIN registered ON registered.code = pnu // 1000000000 LEFT JOIN heard USING (asked)
    LEFT JOIN conversions USING (asked) LEFT JOIN beside USING (pk) LEFT JOIN shut USING (pk) LEFT JOIN gone USING (pk)"""


COUNTS = "count(*) AS rows, count(DISTINCT pnu) AS numbers, count(DISTINCT place) AS places"
ANSWER = f"""SELECT 'why' AS part, dong, ended, other_page, entry, renamed_last, in_steps, conversion, place IS NOT NULL AS reached, use, {COUNTS}
FROM judged GROUP BY ALL
UNION ALL BY NAME SELECT 'there' AS part, ended, other_page, there, closed, razed, use, {COUNTS} FROM judged GROUP BY ALL
UNION ALL BY NAME SELECT 'all' AS part, use, {COUNTS} FROM judged GROUP BY ALL ORDER BY ALL"""


def on_a_lot(table):
    """The documents of `table` by 시도, those whose number a lot holds, and how many lots hold them."""
    source = f"(SELECT * REPLACE (TRY_CAST(pnu AS UBIGINT) AS pnu) FROM lakehouse.{table})"
    rows = door_comparison.current_rows(table, "pnu", "TRUE", source).replace("PARTITION BY place_id", "PARTITION BY pnu")
    return f"""SELECT 'documents' AS part, '{table}' AS "table", pnu // 100000000000000000 AS sido, count(*) AS documents,
  count(place) AS on_a_lot, count(DISTINCT place) AS lots
FROM (SELECT DISTINCT pnu FROM ({rows})) LEFT JOIN numbers USING (pnu) GROUP BY ALL ORDER BY sido"""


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
        # A table that is not counted is told, and leaves what was asked first answered.
        for table, answer in [(FACTORIES, factories()), *((table, on_a_lot(table)) for table in BY_NUMBER)]:
            [answer] = read([(TITLES, door_comparison.script(kept, answer), None)])
            tell(answer["rows"] or [{"part": "documents", "table": table, "error": answer.get("error")}])
