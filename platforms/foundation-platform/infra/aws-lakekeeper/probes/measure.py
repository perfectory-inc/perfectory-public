"""Read-only measurements on both catalogs (root ADR-0646, W129), steps of prod's acceptance task (acceptance.py).

The task's loader reads this file from the release image and loads it as the module `measure` (probes.tf), as it
does common.py; acceptance.py opens the session (`measured`) and runs a step on it. Steps: lake-parcel-coverage (today's
parcels against the sources that describe them); lake-place-inference-shape (what the declared placing rules leave);
lake-table-history <namespace.table> [column] (a table on each catalog); lake-court-unit-area (whether a court auction
unit's area text carries the unit's exclusive area); lake-takeover-accounting <old> <new> (each one-side key of the 실거래
takeover by its cause); lake-filter-attributes <시도[,시도|all...]> (the filter table and tiles, ADR-0655). Each step takes the session as its first argument.
"""

import json
import os

from common import check, emit


# Today's parcels against the sources that describe them (coordinator 2026-12-09, the owner's priority; W129): the
# current polygons are each 시도's latest V-World edition of silver.parcel_boundary (valid_from_utc is the edition's
# first day, vworld_parcel_editions.rs); a source's current rows are its contract's current_rows_sql, each row dated
# by its edition column. Report name: (table, the SQL that dates a row).
COVERAGE_POLYGONS = "silver.parcel_boundary"
# A one-side PNU's land category is the land register's (its current row); one the register does not hold reads so.
NOT_IN_REGISTER = "(not in the land register)"
DATED_STRING = "coalesce(try_cast({column} AS DATE), try_strptime({column}, '%Y%m%d')::DATE)"
# The last element says whether the date is an edition's: a building title's valid_from is when its row last changed,
# so an older one is not a stale edition.
COVERAGE_SOURCES = {
    "land_register": ("silver.land_forest_ledger", DATED_STRING.format(column="data_reference_date"), True),
    "land_price": ("silver.land_individual_price", DATED_STRING.format(column="data_reference_date"), True),
    "land_characteristic": ("silver.land_characteristic", DATED_STRING.format(column="data_reference_date"), True),
    "land_use_plan": ("silver.land_use_plan", DATED_STRING.format(column="data_reference_date"), True),
    "building_register": ("silver.building_register_title", "CAST(valid_from_utc AS DATE)", False),
}
# Why a PNU is on one side only, the first that holds:
# - area_missing: the other side has no row in its 시군구 at all (a collection gap, not a parcel's);
# - stale_row: the source's row is of an older edition than the source's latest in its 시군구 (a PNU the newer edition
#   no longer has, still current because no removal came), for a source whose date is an edition's;
# - edition_window: a recorded change of the PNU (parcel_number_change_history, parcel_lineage) falls between the two
#   sides' editions, so one side is before it and the other after;
# - reorganized_one_side: the PNU has a recorded change, outside that window: both editions should show it alike;
# - no_history: neither history names the PNU.
COVERAGE_CAUSE = """CASE
    WHEN u.side = 'polygon_only' AND NOT u.source_area THEN 'area_missing'
    WHEN u.side = 'source_only' AND NOT u.polygon_area THEN 'area_missing'
    WHEN u.side = 'source_only' AND {editioned} AND u.row_edition < u.source_edition THEN 'stale_row'
    WHEN h.in_window THEN 'edition_window'
    WHEN h.pnu IS NOT NULL THEN 'reorganized_one_side'
    ELSE 'no_history' END"""


# A 법정동 code in force, as silver.legal_dong_code writes its status (legal_dong_code_snapshot_stage.rs EXISTS).
IN_FORCE = "존재"
# The rows of a source whose PNU's 법정동 code (its first ten digits) is not in force: `old_code` when the code list
# holds it abolished, `unlisted` when the list does not hold it; `as_is` of them name a current polygon as they are,
# `rewritten` once a recorded code change (a whole-code or prefix pair of equal length) rewrites the code.
COVERAGE_CODES = (
    "CREATE OR REPLACE TEMP TABLE coded AS SELECT substr(pnu, 1, 10) AS code, year({dated}) AS yr, count(*) AS n "
    "FROM {source} WHERE pnu IS NOT NULL AND (row_state IS NULL OR row_state <> 'removed') GROUP BY ALL",
    "CREATE OR REPLACE TEMP TABLE cur_coded AS SELECT substr(pnu, 1, 10) AS code, year(edition) AS yr, count(*) AS n "
    "FROM cur GROUP BY ALL",
    "CREATE OR REPLACE TEMP TABLE stale_code AS SELECT a.code, o.code IS NOT NULL AS listed FROM (SELECT DISTINCT code "
    "FROM coded) a LEFT JOIN official o ON o.code = a.code WHERE o.in_force IS NOT TRUE",
    "CREATE OR REPLACE TEMP TABLE code_map AS SELECT DISTINCT s.code, c.new_code || substr(s.code, length(c.old_code) "
    "+ 1) AS new_code FROM stale_code s JOIN code_change c ON starts_with(s.code, c.old_code) "
    "AND length(c.new_code) = length(c.old_code)",
    "CREATE OR REPLACE TEMP TABLE stale_rows AS SELECT r.pnu, {dated} AS edition, s.listed FROM {source} r "
    "JOIN stale_code s ON s.code = substr(r.pnu, 1, 10) WHERE r.row_state IS NULL OR r.row_state <> 'removed'",
)
COVERAGE_CODE_COUNTS = (
    "SELECT 'latest', NULL, sum(c.n), coalesce(sum(c.n) FILTER (WHERE s.listed), 0), "
    "coalesce(sum(c.n) FILTER (WHERE NOT s.listed), 0) FROM cur_coded c LEFT JOIN stale_code s ON s.code = c.code "
    "UNION ALL SELECT 'past', a.yr, sum(a.n - coalesce(c.n, 0)), "
    "coalesce(sum(a.n - coalesce(c.n, 0)) FILTER (WHERE s.listed), 0), "
    "coalesce(sum(a.n - coalesce(c.n, 0)) FILTER (WHERE NOT s.listed), 0) FROM coded a "
    "LEFT JOIN cur_coded c ON c.code = a.code AND c.yr IS NOT DISTINCT FROM a.yr "
    "LEFT JOIN stale_code s ON s.code = a.code GROUP BY a.yr")
COVERAGE_CODE_REACH = (
    "SELECT CASE WHEN EXISTS (SELECT 1 FROM cur c WHERE c.pnu = o.pnu AND c.edition IS NOT DISTINCT FROM o.edition) "
    "THEN 'latest' ELSE 'past' END AS part, year(o.edition) AS yr, count(*), "
    "count(*) FILTER (WHERE EXISTS (SELECT 1 FROM poly p WHERE p.pnu = o.pnu)), "
    "count(*) FILTER (WHERE EXISTS (SELECT 1 FROM code_map m JOIN poly p ON p.pnu = m.new_code || substr(o.pnu, 11) "
    "WHERE m.code = substr(o.pnu, 1, 10))) FROM stale_rows o GROUP BY ALL")


def coverage_codes(name, source, dated, step):
    """A source's rows by whether their PNU's 법정동 code is in force (COVERAGE_CODES): the latest edition's and each
    past year's rows, old_code and unlisted among them, and how many of those reach a current polygon."""
    for number, sql in enumerate(COVERAGE_CODES):
        if step(f"{name}: codes, step {number + 1}", sql.format(source=source, dated=dated)) is None:
            return None
    counts = step(f"{name}: codes, counted", COVERAGE_CODE_COUNTS)
    reach = step(f"{name}: codes, reach", COVERAGE_CODE_REACH)
    if counts is None or reach is None:
        return None
    codes = {"latest": {}, "past_by_year": {}}
    for part, year, rows, old_code, unlisted in counts:
        into = codes["latest"] if part == "latest" else codes["past_by_year"].setdefault(str(year), {})
        into.update(rows=rows, old_code=old_code, unlisted=unlisted)
    for part, year, stale, as_is, rewritten in reach:
        into = codes["latest"] if part == "latest" else codes["past_by_year"].setdefault(str(year), {})
        into["stale_reach"] = {"rows": into.get("stale_reach", {}).get("rows", 0) + stale,
                               "as_is": into.get("stale_reach", {}).get("as_is", 0) + as_is,
                               "rewritten": into.get("stale_reach", {}).get("rewritten", 0) + rewritten}
    codes["past_by_year"] = dict(sorted(codes["past_by_year"].items()))
    return codes


def lake_session(connect, attach_both, table_contracts):
    """A DuckDB session on both catalogs for a read-only measurement (acceptance.py gives its connect, attach_both and
    TABLE_CONTRACTS): (contracts, relation, step), or None when the catalogs do not attach. `relation(table, required=True)` names the table on this catalog when it has rows here,
    else on Basin, else None (a failed check when required), and says once which catalog it read; `step(label, sql)` runs a statement as a check and gives
    its rows, or None when it fails."""
    with open(table_contracts, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    con = connect()
    con.execute("SET preserve_insertion_order=false")
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return None

    read = {}

    def relation(table, required=True):
        if table in read:
            return read[table]
        for catalog in ("lk", "basin"):
            status, rows = run(f"SELECT count(*) FROM (SELECT 1 FROM {catalog}.{table} LIMIT 1)")
            if status == 200 and rows[0][0]:
                read[table] = f"{catalog}.{table}"
                emit(note="read", table=table, catalog=catalog)
                return read[table]
        if required:
            check(f"{table} has rows on a catalog", "lk or basin", None)
        else:
            emit(note=f"{table} has no rows on either catalog, it is left out")
        return None

    def step(label, sql):
        status, rows = run(sql)
        return rows if check(label, 200, status) else None

    return contracts, relation, step


def recorded_history(relation, step):
    """The temp tables `hist` (pnu, changed, why, kind: either end of a recorded number change, quarantined ones left
    out, kind `number_change`, and of a lineage link, kind `lineage`) and `code_change` (old_code, new_code: the recorded 법정동 code changes), each empty when
    its table has no rows; False when a statement fails."""
    changes = relation("silver.parcel_number_change_history", required=False)
    lineage = relation("silver.parcel_lineage", required=False)
    code_changes = relation("silver.legal_dong_code_change", required=False)
    lineage_date = DATED_STRING.format(column="effective_date")
    recorded = [*([f"SELECT old_pnu AS pnu, changed_on AS changed, reason_code AS why, 'number_change' FROM {changes} "
                   "WHERE quarantine_reason IS NULL AND old_pnu IS NOT NULL",
                   f"SELECT new_pnu, changed_on, reason_code, 'number_change' FROM {changes} "
                   "WHERE quarantine_reason IS NULL AND new_pnu IS NOT NULL"] if changes else []),
                *([f"SELECT predecessor_pnu, {lineage_date}, relation, 'lineage' FROM {lineage} "
                   "WHERE predecessor_pnu IS NOT NULL",
                   f"SELECT successor_pnu, {lineage_date}, relation, 'lineage' FROM {lineage} "
                   "WHERE successor_pnu IS NOT NULL"] if lineage else [])]
    for label, sql in (
            ("the recorded changes", "CREATE TEMP TABLE hist (pnu VARCHAR, changed DATE, why VARCHAR, kind VARCHAR)"),
            *((("the recorded changes, read", f"INSERT INTO hist {select}") for select in recorded)),
            ("the code changes", "CREATE TEMP TABLE code_change (old_code VARCHAR, new_code VARCHAR)"),
            *((("the code changes, read", f"INSERT INTO code_change SELECT DISTINCT old_code, new_code FROM "
                                         f"{code_changes} WHERE old_code IS NOT NULL AND new_code IS NOT NULL "
                                         "AND old_code <> new_code"),) if code_changes else ())):
        if step(label, sql) is None:
            return False
    return True


def step_lake_parcel_coverage(session):
    """How complete today's parcels are, read only: the current polygons against the land register (NA/29), the
    individual land price (NA/6), the land characteristics (NA/4), the land use plan (NA/14) and the building register
    (its title part's PNUs), each a count of PNUs on both sides, on the polygons only and on the source only, by 시도
    (the PNU's first two digits), the one-side PNUs by cause (COVERAGE_CAUSE) and by cause and the land register's
    land category (a source that values only some land leaves the rest on the polygons); the source-only PNUs no
    history names, by whether the land register holds them, a current polygon shares their main lot (법정동, 산, 본번)
    and an earlier polygon edition held them; each side's edition dates;
    and two examples of every cause as their 시군구, editions and change, never a PNU. Each table is read on this
    catalog when it has rows here, else on Basin.

    These sources are not normalised (their pnu_resolution exemption: the PNU is used as given; coordinator
    2026-12-09), so each also counts its rows whose PNU's 법정동 code is not in force in the latest code list
    (COVERAGE_CODES), for its current rows (the latest edition) and its other rows (the past years, by the year of
    their edition), and of those how many reach a current polygon as they are and once the recorded code change
    (silver.legal_dong_code_change) rewrites their code."""
    contracts, relation, step = session
    polygons = relation(COVERAGE_POLYGONS)
    official = relation("silver.legal_dong_code")
    register_table = COVERAGE_SOURCES["land_register"][0]
    register = relation(register_table)
    if not polygons or not official or not register or not recorded_history(relation, step):
        return
    register_rows = (contracts[register_table]["current_rows_sql"].replace("{columns}", "pnu, land_category")
                     .replace("{source}", register).replace("{filter}", "TRUE"))
    for label, sql in (
            ("the land register's categories", "CREATE TEMP TABLE category AS SELECT pnu, any_value(land_category) AS "
                                               f"category FROM ({register_rows}) WHERE pnu IS NOT NULL GROUP BY pnu"),
            ("the codes in force", f"CREATE TEMP TABLE official AS SELECT region_cd AS code, status = '{IN_FORCE}' AS "
                                   f"in_force FROM {official} WHERE snapshot_date = (SELECT max(snapshot_date) FROM "
                                   f"{official})"),
            ("the polygons' editions", f"CREATE TEMP TABLE poly_edition AS SELECT sido_code, max(valid_from_utc) AS "
                                       f"edition FROM {polygons} GROUP BY sido_code"),
            ("the 시도 left out", "CREATE TEMP TABLE poly_retired AS SELECT sido_code, CAST(edition AS DATE)::VARCHAR "
                                 "AS edition FROM poly_edition WHERE sido_code NOT IN (SELECT DISTINCT substr(code, 1, 2) "
                                 "FROM official WHERE in_force)"),
            ("the 시도 in force", "DELETE FROM poly_edition WHERE sido_code IN (SELECT sido_code FROM poly_retired)"),
            ("the current polygons", f"CREATE TEMP TABLE poly AS SELECT DISTINCT p.pnu, CAST(e.edition AS DATE) AS "
                                     f"edition FROM {polygons} p JOIN poly_edition e ON p.sido_code = e.sido_code "
                                     f"AND p.valid_from_utc = e.edition WHERE p.pnu IS NOT NULL"),
            ("the polygons' 시군구", "CREATE TEMP TABLE poly_area AS SELECT DISTINCT substr(pnu, 1, 5) AS sigungu FROM poly"),
            ("the polygons' main lots", "CREATE TEMP TABLE poly_lot AS SELECT DISTINCT substr(pnu, 1, 15) AS lot FROM poly")):
        if step(label, sql) is None:
            return
    rows = step("the polygons' editions, listed", "SELECT sido_code, CAST(edition AS DATE)::VARCHAR, "
                "(SELECT count(*) FROM poly WHERE substr(pnu, 1, 2) = e.sido_code) FROM poly_edition e ORDER BY 1")
    retired = step("the 시도 left out, listed", "SELECT sido_code, edition FROM poly_retired ORDER BY 1")
    if rows is None or retired is None:
        return
    # A 시도 whose code is no longer in force (광주 29 and 전남 46 became 12 on 2026-07-01) keeps its last edition in
    # the table; that edition is not today's parcels.
    emit(note="coverage: polygons", table=polygons, by_sido={sido: {"edition": edition, "parcels": parcels}
                                                             for sido, edition, parcels in rows},
         retired_sido=dict(retired))
    for name, (table, dated, editioned) in COVERAGE_SOURCES.items():
        source = relation(table)
        template = contracts[table].get("current_rows_sql")
        if source is None or not check(f"{table} has a current-row rule", True, bool(template)):
            continue
        current = template.replace("{columns}", "*").replace("{source}", source).replace("{filter}", "TRUE")
        for label, sql in (
                (f"{name}: current rows", f"CREATE OR REPLACE TEMP TABLE cur AS SELECT pnu, {dated} AS edition "
                                          f"FROM ({current}) WHERE pnu IS NOT NULL"),
                (f"{name}: current PNUs", "CREATE OR REPLACE TEMP TABLE src AS SELECT pnu, max(edition) AS edition "
                                          "FROM cur GROUP BY pnu"),
                (f"{name}: editions by 시군구", "CREATE OR REPLACE TEMP TABLE src_area AS SELECT substr(pnu, 1, 5) AS "
                                             "sigungu, max(edition) AS edition FROM src GROUP BY 1"),
                (f"{name}: one side only", "CREATE OR REPLACE TEMP TABLE unmatched AS SELECT j.pnu, j.side, "
                 "substr(j.pnu, 1, 5) AS sigungu, CAST(pe.edition AS DATE) AS polygon_edition, sa.edition AS "
                 "source_edition, j.row_edition, pa.sigungu IS NOT NULL AS polygon_area, sa.sigungu IS NOT NULL AS "
                 "source_area FROM (SELECT coalesce(p.pnu, s.pnu) AS pnu, CASE WHEN s.pnu IS NULL THEN 'polygon_only' "
                 "ELSE 'source_only' END AS side, s.edition AS row_edition FROM poly p FULL JOIN src s ON p.pnu = s.pnu "
                 "WHERE p.pnu IS NULL OR s.pnu IS NULL) j "
                 "LEFT JOIN poly_edition pe ON pe.sido_code = substr(j.pnu, 1, 2) "
                 "LEFT JOIN poly_area pa ON pa.sigungu = substr(j.pnu, 1, 5) "
                 "LEFT JOIN src_area sa ON sa.sigungu = substr(j.pnu, 1, 5)"),
                (f"{name}: causes", "CREATE OR REPLACE TEMP TABLE caused AS SELECT u.*, " + COVERAGE_CAUSE.format(editioned=editioned) + " AS cause, "
                 "h.changed, h.why FROM unmatched u LEFT JOIN (SELECT u2.pnu, bool_or(h2.changed > "
                 "least(u2.polygon_edition, u2.source_edition) AND h2.changed <= greatest(u2.polygon_edition, "
                 "u2.source_edition)) AS in_window, max(h2.changed) AS changed, arg_max(h2.why, h2.changed) AS why "
                 "FROM unmatched u2 JOIN hist h2 ON h2.pnu = u2.pnu GROUP BY u2.pnu) h ON h.pnu = u.pnu")):
            if step(label, sql) is None:
                return
        both = step(f"{name}: on both sides", "SELECT substr(p.pnu, 1, 2), count(*) FROM poly p JOIN src s "
                    "ON p.pnu = s.pnu GROUP BY 1")
        one = step(f"{name}: one side by cause", "SELECT substr(pnu, 1, 2), side, cause, count(*) FROM caused "
                   "GROUP BY ALL")
        editions = step(f"{name}: editions by 시도", "SELECT substr(sigungu, 1, 2), min(edition)::VARCHAR, "
                        "max(edition)::VARCHAR, mode(edition)::VARCHAR, count(*) FROM src_area GROUP BY 1")
        examples = step(f"{name}: examples", "SELECT side, cause, sigungu, polygon_edition::VARCHAR, "
                        "source_edition::VARCHAR, row_edition::VARCHAR, changed::VARCHAR, why FROM (SELECT *, "
                        "row_number() OVER (PARTITION BY side, cause ORDER BY hash(pnu)) AS n FROM caused) "
                        "WHERE n <= 2 ORDER BY side, cause")
        categories = step(f"{name}: one side by land category", "SELECT c.side, c.cause, coalesce(g.category, "
                          f"'{NOT_IN_REGISTER}'), count(*) FROM caused c LEFT JOIN category g ON g.pnu = c.pnu "
                          "GROUP BY ALL ORDER BY 4 DESC")
        diagnosed = None
        if step(f"{name}: the unrecorded on an earlier polygon", "CREATE OR REPLACE TEMP TABLE seen AS SELECT DISTINCT "
                f"pnu FROM {polygons} WHERE pnu IN (SELECT pnu FROM caused WHERE side = 'source_only' AND cause = "
                "'no_history')") is not None:
            diagnosed = step(f"{name}: the unrecorded, diagnosed", "SELECT g.pnu IS NOT NULL, m.lot IS NOT NULL, "
                             "e.pnu IS NOT NULL, count(*) FROM caused c LEFT JOIN category g ON g.pnu = c.pnu LEFT JOIN "
                             "poly_lot m ON m.lot = substr(c.pnu, 1, 15) LEFT JOIN seen e ON e.pnu = c.pnu WHERE "
                             "c.side = 'source_only' AND c.cause = 'no_history' GROUP BY ALL ORDER BY 4 DESC")
        if None in (both, one, editions, examples, categories, diagnosed):
            return
        codes = coverage_codes(name, source, dated, step)
        if codes is None:
            return
        by_sido = {}
        for sido, count in both:
            by_sido.setdefault(sido, {})["both"] = count
        for sido, side, cause, count in one:
            by_sido.setdefault(sido, {}).setdefault(side, {})[cause] = count
        by_category = {}
        for side, cause, category, count in categories:
            by_category.setdefault(side, {}).setdefault(cause, {})[category] = count
        emit(note=f"coverage: {name}", table=source, by_sido=dict(sorted(by_sido.items(), key=lambda item: item[0] or "")),
             by_category=by_category,
             no_history_source_only=[{"in_land_register": registered, "main_lot_today": lot, "on_earlier_polygon": seen,
                                      "pnus": count} for registered, lot, seen, count in diagnosed],
             editions={sido: {"min": low, "max": high, "most": most, "sigungu": count}
                       for sido, low, high, most, count in editions},
             examples=[dict(zip(("side", "cause", "sigungu", "polygon_edition", "source_edition", "row_edition",
                                 "changed", "why"), row, strict=True)) for row in examples], codes=codes)

# What the declared placing rules leave, measured before any matching engine is chosen for it (root ADR-0646,
# coordinator 2026-12-09: an exact unique match on declared fields is a plain declared rule, an engine only where the
# remainder's volume and variety call for one). Nothing here places a row, and no PNU is written out.
#
# Inference B: a parcel gone from one polygon edition to the next, and one new in it, neither named by a recorded change
# nor under a changed 법정동 code, matched on the same 시군구, land category and area (INFERENCE_TRAIT): the gone
# parcels by how many new ones match them, and whether that one match is matched by nothing else. A parcel gone and back
# in a later edition (or new and there in an earlier one) is an edition's gap, not a change: it is counted apart.
INFERENCE_TRAITS = "silver.land_characteristic"
# A PNU's traits from one table, its latest row: the land register holds this month's parcels (a new one's traits), the
# land characteristics hold January's (a gone one's); the register's are taken first.
INFERENCE_TRAIT = ("SELECT pnu, arg_max(lpad(trim(land_category_code), 2, '0'), source_snapshot_id) AS category, "
                   "arg_max(round(area_m2, 1), source_snapshot_id) AS area{extra} FROM {table} WHERE (row_state IS NULL "
                   "OR row_state <> 'removed') AND pnu IN (SELECT pnu FROM loose) GROUP BY pnu")
OWNERSHIP = ", arg_max(ownership_kind_code, source_snapshot_id) AS ownership"
INFERENCE_B_SHAPE = """CASE
    WHEN k.category IS NULL OR k.area IS NULL THEN 'no_traits'
    WHEN c.matches IS NULL THEN 'no_match'
    WHEN c.matches = 1 AND c.sole AND c.same_dong THEN 'unique_both_ways_same_dong'
    WHEN c.matches = 1 AND c.sole THEN 'unique_both_ways_other_dong'
    WHEN c.matches = 1 THEN 'unique_one_way'
    WHEN c.matches <= 5 THEN 'several_2_5'
    ELSE 'several_6_plus' END"""
# A lot or address text's class (the hidden-rules inventory's B4 classes), first match wins.
TEXT_SHAPE = r"""CASE
    WHEN {text} IS NULL OR trim({text}) = '' THEN 'empty'
    WHEN regexp_matches({text}, '외\s*\d+\s*필지') THEN 'several_lots'
    WHEN regexp_matches({text}, '\*') THEN 'masked'
    WHEN regexp_matches({text}, '(?i)\d\s*(BL|블록|블럭|롯트|LOT)|(BL|블록|블럭)\s*\d') THEN 'block_lot'
    WHEN regexp_matches({text}, '(^|\s)산\s*\d+(-\d+)?(번지)?(\s|,|$)') THEN 'mountain_lot'
    WHEN regexp_matches({text}, '(^|\s)\d+(-\d+)?(번지)?(\s|,|$)') THEN 'plain_lot'
    WHEN regexp_matches({text}, '(^|\s)[가-힣]\s*-\s*\d') THEN 'letter_lot'
    ELSE 'no_lot' END"""
# Each placing source: its table, its lot or address text, how a placed row was placed, its candidate count or None.
PLACING_REMAINDERS = {
    "court_auction": ("silver.court_auction_item", "representative_lot_raw", "pnu_basis", "pnu_candidate_count"),
    "public_auction": ("silver.onbid_real_estate_item", "item_name", "pnu_basis", None),
    "real_transaction": ("silver.real_transaction", "jibun_raw", "place_identity_grade", None),
}
CANDIDATES = ("CASE WHEN {count} IS NULL THEN NULL WHEN {count} <= 1 THEN {count}::VARCHAR WHEN {count} <= 5 THEN '2-5' "
              "ELSE '6+' END")
# A building or unit name as a key: spaces out, a 제 before a digit and the trailing 동 or 호 dropped, upper case.
NAME_KEY = (r"upper(regexp_replace(regexp_replace(regexp_replace(coalesce({name}, ''), '\s', '', 'g'), '^제(\d)', '\1'), "
            r"'{suffix}$', ''))")
NAME_DIGITS = r"nullif(regexp_replace(coalesce({name}, ''), '\D', '', 'g'), '')"
# A given name against the register's names on its PNU: the exact key, then the loose one (the 동's digits; for a unit,
# its 호 alone).
NAME_SHAPE = """CASE
    WHEN m.names IS NULL THEN 'no_register_row'
    WHEN m.exact = 1 THEN 'exact_unique'
    WHEN m.exact > 1 THEN 'exact_several'
    WHEN m.loose = 1 THEN 'loose_unique'
    WHEN m.loose > 1 THEN 'loose_several'
    WHEN m.names = 1 THEN 'sole_row_named_otherwise'
    ELSE 'unmatched' END"""
# The 동 and 호 a court auction item's printed address ends in.
COURT_UNIT = r"(?:(\S+)동\s*)?(\S+)호(?:\s|,|\(|$)"
# Each source of building names: its table, the rows that give one, its 동 text, its 호 text or None; the register's
# table, its 동 column and its 호 column or None. A register row is read by the source's PNUs, so a building whose PNU
# changed counts on its earlier PNU too.
BUILDING_NAMES = {
    "real_transaction_dong": ("silver.real_transaction", "apt_dong IS NOT NULL AND trim(apt_dong) <> ''", "apt_dong", None,
                              "silver.building_register_title", "dong_name_raw", None),
    "court_auction_unit": ("silver.court_auction_item", f"regexp_matches(print_address_raw, '{COURT_UNIT}')",
                           f"regexp_extract(print_address_raw, '{COURT_UNIT}', 1)",
                           f"regexp_extract(print_address_raw, '{COURT_UNIT}', 2)",
                           "silver.building_register_exclusive_unit", "dong_name", "ho_name"),
}


def name_keys(dong, unit):
    """A building name's exact and loose keys (NAME_SHAPE): its 동 key and digits; for a unit, its 동 and 호 keys
    together and its 호 key alone, a floor before it dropped (a court item writes 5층502 where the register has 502)."""
    exact = NAME_KEY.format(name=dong, suffix="동")
    if unit is None:
        return exact, NAME_DIGITS.format(name=dong)
    unit_key = NAME_KEY.format(name=unit, suffix="호")
    return f"{exact} || '|' || {unit_key}", f"regexp_replace({unit_key}, '^(지하|B)?[0-9]+층', '')"


def inference_b(polygons, register, traits, step):
    """Inference B's volume and shape (INFERENCE_B_SHAPE) by 시도 and polygon edition pair, emitted; False when a
    statement fails."""
    sidos = step("the polygons' 시도", f"SELECT DISTINCT sido_code FROM {polygons} WHERE sido_code IS NOT NULL ORDER BY 1")
    if sidos is None or step("the parcels gone or new", "CREATE TEMP TABLE moved (sido VARCHAR, a DATE, b DATE, "
                             "side VARCHAR, pnu VARCHAR, returned BOOLEAN)") is None:
        return False
    for (sido,) in sidos:
        for label, sql in (
                (f"{sido}: editions", "CREATE OR REPLACE TEMP TABLE ed AS SELECT DISTINCT CAST(valid_from_utc AS DATE) "
                                      f"AS edition, pnu FROM {polygons} WHERE sido_code = '{sido}' AND pnu IS NOT NULL"),
                (f"{sido}: edition pairs", "CREATE OR REPLACE TEMP TABLE pairs AS SELECT a, b FROM (SELECT edition AS a, "
                 "lead(edition) OVER (ORDER BY edition) AS b FROM (SELECT DISTINCT edition FROM ed)) WHERE b IS NOT NULL"),
                (f"{sido}: parcels gone or new", f"INSERT INTO moved SELECT '{sido}', p.a, p.b, 'gone', x.pnu, EXISTS "
                 "(SELECT 1 FROM ed z WHERE z.edition > p.b AND z.pnu = x.pnu) FROM pairs p JOIN ed x ON x.edition = p.a "
                 "WHERE NOT EXISTS (SELECT 1 FROM ed y WHERE y.edition = p.b AND y.pnu = x.pnu) "
                 f"UNION ALL SELECT '{sido}', p.a, p.b, 'new', y.pnu, EXISTS (SELECT 1 FROM ed z WHERE z.edition < p.a "
                 "AND z.pnu = y.pnu) FROM pairs p JOIN ed y ON y.edition = p.b "
                 "WHERE NOT EXISTS (SELECT 1 FROM ed x WHERE x.edition = p.a AND x.pnu = y.pnu)")):
            if step(label, sql) is None:
                return False
    for label, sql in (
            ("the changed codes they are under", "CREATE TEMP TABLE recoded AS SELECT DISTINCT m.code, m.side FROM "
             "(SELECT DISTINCT substr(pnu, 1, 10) AS code, side FROM moved) m JOIN code_change c ON starts_with(m.code, "
             "CASE m.side WHEN 'gone' THEN c.old_code ELSE c.new_code END)"),
            ("why they moved", "CREATE TEMP TABLE moved_why AS SELECT m.*, CASE WHEN m.returned THEN 'returned' "
             "WHEN h.kind IS NOT NULL THEN h.kind WHEN r.code IS NOT NULL THEN 'recoded' ELSE 'unexplained' END AS reason "
             "FROM moved m LEFT JOIN (SELECT pnu, CASE WHEN bool_or(kind = 'number_change') THEN 'number_change' ELSE "
             "'lineage' END AS kind FROM hist GROUP BY pnu) h ON h.pnu = m.pnu LEFT JOIN recoded r ON r.code = "
             "substr(m.pnu, 1, 10) AND r.side = m.side"),
            ("the unexplained", "CREATE TEMP TABLE loose AS SELECT sido, a, b, side, pnu FROM moved_why "
             "WHERE reason = 'unexplained'"),
            ("their traits", "CREATE TEMP TABLE trait AS SELECT coalesce(r.pnu, c.pnu) AS pnu, coalesce(r.category, "
             "c.category) AS category, coalesce(r.area, c.area) AS area, r.ownership, CASE WHEN r.pnu IS NULL THEN "
             f"'characteristic' ELSE 'register' END AS source FROM ({INFERENCE_TRAIT.format(table=register, extra=OWNERSHIP)}) "
             f"r FULL JOIN ({INFERENCE_TRAIT.format(table=traits, extra='')}) c ON c.pnu = r.pnu"),
            ("keyed", "CREATE TEMP TABLE keyed AS SELECT l.*, substr(l.pnu, 1, 5) AS sigungu, t.category, t.area, "
                      "t.ownership, t.source FROM loose l LEFT JOIN trait t ON t.pnu = l.pnu"),
            ("matched", "CREATE TEMP TABLE matched AS SELECT g.a, g.pnu AS gone, n.pnu AS new, substr(g.pnu, 1, 10) = "
             "substr(n.pnu, 1, 10) AS same_dong FROM keyed g JOIN keyed n ON n.side = 'new' AND n.sido = g.sido AND "
             "n.a = g.a AND n.sigungu = g.sigungu AND n.category = g.category AND n.area = g.area WHERE g.side = 'gone'"),
            ("shaped", "CREATE TEMP TABLE shaped AS SELECT k.sido, k.sigungu, k.a, k.b, k.pnu, " + INFERENCE_B_SHAPE +
             " AS shape FROM keyed k LEFT JOIN (SELECT gone, a, count(*) AS matches, bool_and(per_new = 1) AS sole, "
             "bool_and(same_dong) AS same_dong FROM (SELECT *, count(*) OVER (PARTITION BY a, new) AS per_new FROM "
             "matched) GROUP BY ALL) c ON c.gone = k.pnu AND c.a = k.a WHERE k.side = 'gone'")):
        if step(label, sql) is None:
            return False
    totals = step("gone or new, by why", "SELECT sido, a::VARCHAR, b::VARCHAR, side, reason, count(*) FROM moved_why "
                  "GROUP BY ALL")
    sourced = step("the unexplained, by where their traits come from", "SELECT side, coalesce(source, 'none'), "
                   "count(*), count(ownership) FROM keyed GROUP BY ALL ORDER BY ALL")
    shapes = step("the unexplained gone, by match", "SELECT sido, a::VARCHAR, shape, count(*) FROM shaped GROUP BY ALL")
    examples = step("the unexplained gone, examples", "SELECT shape, sigungu, a::VARCHAR, b::VARCHAR FROM (SELECT *, "
                    "row_number() OVER (PARTITION BY shape ORDER BY hash(pnu)) AS n FROM shaped) WHERE n <= 2 ORDER BY 1")
    if None in (totals, sourced, shapes, examples):
        return False
    by_sido = {}
    for sido, a, b, side, reason, count in totals:
        by_sido.setdefault(sido, {}).setdefault(a, {"to": b}).setdefault(side, {})[reason] = count
    for sido, a, shape, count in shapes:
        by_sido[sido][a].setdefault("gone_unexplained_by_match", {})[shape] = count
    emit(note="inference: B", traits=[register, traits], by_sido=dict(sorted(by_sido.items())),
         traits_from={f"{side} {source}": {"parcels": count, "with_ownership": owned}
                      for side, source, count, owned in sourced},
         examples=[dict(zip(("shape", "sigungu", "from", "to"), row, strict=True)) for row in examples])
    return True


def current_rows_of(contracts, relation, table, condition="TRUE", columns="*"):
    """The current rows of `table` (its contract's current_rows_sql) on the catalog `relation` names, as a query, or
    None when it has no rows on either catalog or no current-row rule."""
    source = relation(table)
    if source is None:
        return None
    template = contracts[table].get("current_rows_sql")
    if not check(f"{table} has a current-row rule", True, bool(template)):
        return None
    return template.replace("{columns}", columns).replace("{source}", source).replace("{filter}", condition)


def step_lake_place_inference_shape(session):
    """The volume and shape of what the declared placing rules leave, read only, before any matching engine is chosen
    (root ADR-0646): inference B by 시도 and polygon edition pair (inference_b); each placing source's rows by how they
    were placed and, unplaced, by reason, text class (TEXT_SHAPE) and candidate count, with three digit-masked texts of
    each class; and the building 동 and unit 호 names sources give against the register's (NAME_SHAPE), with five that
    match none. Each table is read on this catalog when it has rows here, else on Basin."""
    contracts, relation, step = session
    polygons = relation(COVERAGE_POLYGONS)
    register = relation(COVERAGE_SOURCES["land_register"][0])
    traits = relation(INFERENCE_TRAITS)
    if not polygons or not register or not traits or not recorded_history(relation, step) or \
            not inference_b(polygons, register, traits, step):
        return

    def current(table, condition="TRUE"):
        return current_rows_of(contracts, relation, table, condition)

    for name, (table, text, basis, candidates) in PLACING_REMAINDERS.items():
        rows = current(table)
        shape = TEXT_SHAPE.format(text="text")
        if rows is None or step(f"{name}: placing", f"CREATE OR REPLACE TEMP TABLE placings AS SELECT {basis} AS basis, "
                                f"pnu_unresolved_reason AS reason, pnu IS NOT NULL AS placed, CASE WHEN pnu IS NULL THEN "
                                f"{text} END AS text, CASE WHEN pnu IS NULL THEN "
                                f"{CANDIDATES.format(count=candidates) if candidates else 'NULL'} END AS candidates, "
                                f"count(*) AS n FROM ({rows}) GROUP BY ALL") is None:
            continue
        counts = step(f"{name}: placing, counted", f"SELECT basis, reason, placed, CASE WHEN NOT placed THEN {shape} END, "
                      "candidates, sum(n) FROM placings GROUP BY ALL")
        examples = step(f"{name}: unplaced, examples", f"SELECT shape, left(regexp_replace(text, '\\d', '9', 'g'), 60) "
                        f"FROM (SELECT {shape} AS shape, text, row_number() OVER (PARTITION BY {shape} ORDER BY "
                        "hash(text)) AS k FROM placings WHERE NOT placed) WHERE k <= 3 ORDER BY 1, 2")
        if counts is None or examples is None:
            continue
        placed, unplaced = {}, {}
        for how, reason, is_placed, text_shape, bucket, n in counts:
            if is_placed:
                placed[how or "unrecorded"] = placed.get(how or "unrecorded", 0) + n
            else:
                into = unplaced.setdefault(reason or "unrecorded", {}).setdefault(text_shape, {})
                into[bucket or "-"] = into.get(bucket or "-", 0) + n
        emit(note=f"inference: {name} placing", table=table, placed=placed, unplaced=unplaced,
             examples=[{"shape": text_shape, "text": masked} for text_shape, masked in examples])

    for name, (table, gives, dong, unit, register, register_dong, register_unit) in BUILDING_NAMES.items():
        given = current(table, f"pnu IS NOT NULL AND {gives}")
        if given is None:
            continue
        (exact, loose), (register_exact, register_loose) = name_keys(dong, unit), name_keys(register_dong, register_unit)
        if step(f"{name}: names given", f"CREATE OR REPLACE TEMP TABLE named AS SELECT pnu, {exact} AS k, {loose} AS d, "
                f"count(*) AS n FROM ({given}) GROUP BY ALL") is None:
            continue
        registered = current(register, "pnu IN (SELECT pnu FROM named)")
        if registered is None or step(f"{name}: names registered", "CREATE OR REPLACE TEMP TABLE registered AS SELECT "
                                      f"pnu, {register_exact} AS k, {register_loose} AS d FROM ({registered})") is None:
            continue
        if step(f"{name}: names matched", "CREATE OR REPLACE TEMP TABLE name_shape AS SELECT s.*, " + NAME_SHAPE +
                " AS shape FROM named s LEFT JOIN (SELECT s2.pnu, s2.k, s2.d, count(*) AS names, count(*) FILTER "
                "(WHERE r.k = s2.k) AS exact, count(*) FILTER (WHERE r.d = s2.d) AS loose FROM named s2 JOIN registered r "
                "ON r.pnu = s2.pnu GROUP BY ALL) m ON m.pnu = s.pnu AND m.k = s.k AND m.d IS NOT DISTINCT FROM s.d") is None:
            continue
        counts = step(f"{name}: names, counted", "SELECT shape, count(*), sum(n) FROM name_shape GROUP BY 1 ORDER BY 1")
        examples = step(f"{name}: names, examples", "SELECT s.k, s.d, (SELECT list_sort(list_distinct(list(r.k)))[1:5] "
                        "FROM registered r WHERE r.pnu = s.pnu) FROM name_shape s WHERE shape IN ('unmatched', "
                        "'sole_row_named_otherwise') ORDER BY hash(s.pnu, s.k) LIMIT 5")
        if counts is None or examples is None:
            continue
        emit(note=f"inference: {name} names", table=table, register=register,
             by_shape={shape: {"names": names, "rows": rows} for shape, names, rows in counts},
             examples=[{"given": k, "loose": d, "registered": names} for k, d, names in examples])



def step_lake_table_history(session, table, group=None):
    """One table on each catalog, read only: its snapshots (how many, the first and the last, the last eight), its rows,
    its current rows (the contract's current-row rule) and, given a column, its rows by that column. lake_session reads
    a table on whichever catalog has rows; this says what each catalog held and since when (root ADR-0646: the real
    transaction counts that differed between 12-09 and 12-10)."""
    contracts, _relation, step = session
    template = contracts.get(table, {}).get("current_rows_sql")
    for catalog in ("lk", "basin"):
        source = f"{catalog}.{table}"
        snapshots = step(f"{source}: snapshots", "SELECT count(*), min(timestamp_ms)::VARCHAR, max(timestamp_ms)::VARCHAR "
                         f"FROM iceberg_snapshots({source})")
        recent = step(f"{source}: the last snapshots", "SELECT sequence_number, timestamp_ms::VARCHAR FROM "
                      f"iceberg_snapshots({source}) ORDER BY sequence_number DESC LIMIT 8")
        rows = step(f"{source}: rows", f"SELECT count(*) FROM {source}")
        current = template and step(f"{source}: current rows", template.replace("{columns}", "count(*)")
                                    .replace("{source}", source).replace("{filter}", "TRUE"))
        grouped = group and step(f"{source}: rows by {group}",
                                 f"SELECT {group}::VARCHAR, count(*) FROM {source} GROUP BY 1 ORDER BY 1")
        if snapshots is None or recent is None or rows is None:
            continue
        count, first, last = snapshots[0]
        emit(note=f"history: {table}", catalog=catalog, snapshots=count, first=first, last=last,
             recent=[[sequence, at] for sequence, at in recent], rows=rows[0][0],
             current_rows=current[0][0] if current else None, by=group,
             by_group={key: n for key, n in grouped} if grouped else None)


# An area text's class: empty, no ㎡ number, one, or several.
AREA_SHAPE = r"""CASE
    WHEN {text} IS NULL OR trim({text}) = '' THEN 'empty'
    WHEN NOT regexp_matches({text}, '[0-9]\s*㎡') THEN 'no_m2'
    WHEN len(regexp_extract_all({text}, '[0-9]\s*㎡')) = 1 THEN 'one_m2'
    ELSE 'several_m2' END"""
# Every ㎡ number in an area text, to two decimals.
AREA_NUMBERS = (r"list_transform(regexp_extract_all({text}, '([0-9][0-9,]*(?:\.[0-9]+)?)\s*㎡', 1), "
                r"lambda x: TRY_CAST(replace(x, ',', '') AS DECIMAL(14, 2)))")
# A unit row's register area against the units on its PNU: for a name that gives one unit, whether one of the text's
# ㎡ numbers is that unit's exclusive area; for a 호 several units share, how many of them have it.
AREA_AGREEMENT = """CASE
    WHEN len(areas) = 0 THEN 'no_area'
    WHEN shape = 'exact_unique' THEN CASE WHEN exact_area = 1 THEN 'agrees' ELSE 'differs' END
    WHEN shape = 'loose_unique' THEN CASE WHEN loose_area = 1 THEN 'agrees' ELSE 'differs' END
    WHEN shape IN ('exact_several', 'loose_several') THEN CASE
        WHEN (CASE WHEN shape = 'exact_several' THEN exact_area ELSE loose_area END) = 1 THEN 'leaves_one'
        WHEN (CASE WHEN shape = 'exact_several' THEN exact_area ELSE loose_area END) = 0 THEN 'leaves_none'
        ELSE 'leaves_several' END
    ELSE '-' END"""


def step_lake_court_unit_area(session):
    """Whether a court auction unit's area text carries the unit's exclusive area, read only (root ADR-0646 §8: the
    second declared key for a 호 several units share). The unit rows (BUILDING_NAMES court_auction_unit) by area text
    class (AREA_SHAPE), with three digit-masked texts of each; then each row against the register's units on its PNU
    (silver.building_register_unit_area, area_kind exclusive, summed per unit) by name (NAME_SHAPE) and area
    (AREA_AGREEMENT)."""
    contracts, relation, step = session
    table, gives, dong, unit, _register, _dong, _unit = BUILDING_NAMES["court_auction_unit"]
    given = current_rows_of(contracts, relation, table, f"pnu IS NOT NULL AND {gives}")
    if given is None:
        return
    (exact, loose), (register_exact, register_loose) = name_keys(dong, unit), name_keys("dong_name_raw", "unit_name_raw")
    if step("court units: given", "CREATE OR REPLACE TEMP TABLE unit_given AS SELECT row_number() OVER () AS rid, pnu, "
            f"{exact} AS k, {loose} AS d, {AREA_SHAPE.format(text='area_raw')} AS area_shape, "
            f"{AREA_NUMBERS.format(text='area_raw')} AS areas, regexp_replace(left(area_raw, 80), '[0-9]', '9', 'g') "
            f"AS masked FROM ({given})") is None:
        return
    areas = current_rows_of(contracts, relation, "silver.building_register_unit_area",
                            "area_kind = 'exclusive' AND pnu IN (SELECT pnu FROM unit_given)")
    if areas is None or step("court units: the register's exclusive areas", "CREATE OR REPLACE TEMP TABLE unit_area AS "
                             f"SELECT pnu, mgm_bldrgst_pk, any_value({register_exact}) AS k, any_value({register_loose}) "
                             f"AS d, round(sum(area_m2), 2)::DECIMAL(14, 2) AS area FROM ({areas}) GROUP BY ALL") is None:
        return
    if step("court units: matched", "CREATE OR REPLACE TEMP TABLE unit_shape AS SELECT *, " + AREA_AGREEMENT +
            " AS by_area FROM (SELECT *, " + NAME_SHAPE + " AS shape FROM (SELECT g.rid, any_value(g.area_shape) AS "
            "area_shape, any_value(g.areas) AS areas, nullif(count(r.pnu), 0) AS names, count(*) FILTER (WHERE r.k = g.k) "
            "AS exact, count(*) FILTER (WHERE r.d = g.d) AS loose, count(*) FILTER (WHERE r.k = g.k AND "
            "list_contains(g.areas, r.area)) AS exact_area, count(*) FILTER (WHERE r.d = g.d AND list_contains(g.areas, "
            "r.area)) AS loose_area FROM unit_given g LEFT JOIN unit_area r ON r.pnu = g.pnu GROUP BY g.rid) m)") is None:
        return
    counts = step("court units: counted", "SELECT shape, area_shape, by_area, count(*) FROM unit_shape GROUP BY ALL "
                  "ORDER BY ALL")
    examples = step("court units: area texts", "SELECT area_shape, masked FROM (SELECT area_shape, masked, row_number() "
                    "OVER (PARTITION BY area_shape ORDER BY hash(rid)) AS n FROM unit_given) WHERE n <= 3 ORDER BY ALL")
    if counts is None or examples is None:
        return
    by_shape = {}
    for shape, area_shape, by_area, n in counts:
        by_shape.setdefault(shape, {}).setdefault(area_shape, {})[by_area] = n
    emit(note="court units: area", table=table, register="silver.building_register_unit_area", by_shape=by_shape,
         examples=[{"area_shape": area_shape, "text": masked} for area_shape, masked in examples])


# The 실거래 takeover's accounting (coordinator 2026-12-15 msg_61b9909e34c1, W129): the key-level verdict cannot pass
# when the two sides read different inputs, so every one-side key is given its cause, by side, first that holds:
ACCOUNT_DEALS = "silver.real_transaction"
ACCOUNT_LAND = "silver.land_characteristic"
ACCOUNT_POLYGONS = "silver.parcel_boundary"
ACCOUNT_INDUSTRIAL = "('공장용지', '창고용지')"
ACCOUNT_DEAL_KEY = "concat_ws(chr(31), dataset_slug, CAST(deal_ym AS VARCHAR), row_key)"
ACCOUNT_GROUP_GRADES = "['inferred_same_main_lot_group', 'inferred_same_main_lot_group_below_bar']"
# - old side: parcel_not_in_served_edition (no current polygon holds it: its deals follow the lineage);
#   comparables_only:land_category_changed / :no_comparables_in_dong (a row without deals of its own, eligible no
#   more); deals_placed_elsewhere_now / deals_withheld:<reason> / deals_dropped_from_input (what this catalog's
#   Silver holds now for the deals Basin's Silver placed on it);
# - new side: comparables_only:industrial_land (a row without deals, eligible by the land register);
#   deals_added:history_months (a deal Basin's Silver never held, older than its first month of the dataset) /
#   deals_added:new_rows / deals_newly_placed:was_<reason> / deals_placed_here_now:was_elsewhere.
# A row whose deals are all 본번 group deals (ACCOUNT_GROUP_GRADES) has no Silver PNU to link them by, so it is
# judged by its 본번 group on the other side: group_member_gone:not_in_new_group / group_member_new:not_in_old_group
# (the other side links the group's deals, to a membership without this parcel); new side,
# deals_newly_placed:group_old_build_linked_none (the old build linked no deal to the group while Basin's Silver
# held masked deals of its 법정동 unplaced).
# Anything else is the residual (NULL), counted by its facts with up to 20 sample keys.
ACCOUNT_CAUSE = """CASE WHEN side = 'old' THEN CASE
    WHEN NOT served THEN 'parcel_not_in_served_edition'
    WHEN total = 0 AND NOT industrial THEN 'comparables_only:land_category_changed'
    WHEN total = 0 AND NOT dong_comparables THEN 'comparables_only:no_comparables_in_dong'
    WHEN group_only AND group_other_rows > 0 AND NOT group_member THEN 'group_member_gone:not_in_new_group'
    WHEN total = 0 OR coalesce(linked, 0) = 0 OR other_same > 0 THEN NULL
    WHEN other_elsewhere > 0 THEN 'deals_placed_elsewhere_now'
    WHEN other_withheld > 0 THEN 'deals_withheld:' || coalesce(reason, 'none')
    WHEN other_absent > 0 THEN 'deals_dropped_from_input' END
  ELSE CASE
    WHEN total = 0 AND industrial THEN 'comparables_only:industrial_land'
    WHEN group_only AND group_other_rows = 0 AND old_masked THEN 'deals_newly_placed:group_old_build_linked_none'
    WHEN group_only AND group_other_rows > 0 AND NOT group_member THEN 'group_member_new:not_in_old_group'
    WHEN total = 0 OR coalesce(linked, 0) = 0 OR other_same > 0 THEN NULL
    WHEN other_history > 0 THEN 'deals_added:history_months'
    WHEN other_absent > 0 THEN 'deals_added:new_rows'
    WHEN other_withheld > 0 THEN 'deals_newly_placed:was_' || coalesce(reason, 'none')
    WHEN other_elsewhere > 0 THEN 'deals_placed_here_now:was_elsewhere' END
  END"""


def step_lake_takeover_accounting(session, old, new, renumbering, current_rows):
    """The accounting of the 실거래 takeover (coordinator 2026-12-15, W129), read only: per 시도 of the served codes,
    each side's current rows, the keys both hold, Basin's keys the code change table moved (acceptance's
    t17_renumbering, given as `renumbering`), and every key one side holds by its cause (ACCOUNT_CAUSE); the residual
    must be 0, else its facts and 20 sample keys.

    Basin's Silver is read at its newest snapshot no later than Basin's Gold head: the deals the old build read."""
    contracts, _relation, ask = session
    contract = contracts[new]

    def rule(table, source, columns="*", condition="TRUE"):
        return "(" + contracts[table]["current_rows_sql"].format(columns=columns, source=source, filter=condition) + ")"

    held = {}
    for side, catalog, table in (("old", "basin", old), ("new", "lk", new), ("old_deals", "basin", ACCOUNT_DEALS)):
        described = ask(f"columns of {catalog}.{table}", f"DESCRIBE {catalog}.{table}")
        if described is None:
            return
        held[side] = [row[0] for row in described]
    renumbered = renumbering(lambda sql, what: ask(what, sql) or [[0]], contract, new, {"old": held["old"], "new": held["new"]},
                             "TRUE")
    if renumbered is None:
        check("the takeover table has a PNU column", "pnu", None)
        return
    head = ask("Basin's Gold head", f"SELECT max(timestamp_ms)::VARCHAR FROM iceberg_snapshots(basin.{old})")
    pin = ask("Basin's Silver read by the old build", "SELECT snapshot_id, timestamp_ms::VARCHAR FROM "
              f"iceberg_snapshots(basin.{ACCOUNT_DEALS}) WHERE timestamp_ms <= (SELECT max(timestamp_ms) FROM "
              f"iceberg_snapshots(basin.{old})) ORDER BY timestamp_ms DESC LIMIT 1")
    if not head or not pin:
        return
    emit(note="takeover accounting: inputs", basin_gold_head=head[0][0], basin_silver_snapshot=pin[0][0],
         basin_silver_at=pin[0][1], codes_renumbered=renumbered[1])
    old_cur = current_rows(contract, f"basin.{old}", held["old"], None)
    new_cur = current_rows(contract, f"lk.{new}", held["new"], None)
    old_src, new_src = f"basin.{ACCOUNT_DEALS} AT (VERSION => {int(pin[0][0])})", f"lk.{ACCOUNT_DEALS}"
    reason = ("pnu_unresolved_reason" if "pnu_unresolved_reason" in held["old_deals"] else "place_identity_grade"
              if "place_identity_grade" in held["old_deals"] else "NULL")
    old_cols = f"pnu, {ACCOUNT_DEAL_KEY} AS deal, CAST(deal_ym AS VARCHAR) AS deal_ym, dataset_slug, {reason} AS reason"
    new_cols = old_cols.replace(f"{reason} AS reason", "pnu_unresolved_reason AS reason")
    # A deal's key is the Silver's key, so a filter on it goes below the current-row rule; so does the Gold's PNU.
    old_one = current_rows(contract, f"basin.{old}", held["old"], "WHERE pnu IN (SELECT pnu_orig FROM one_side WHERE side = 'old')")
    new_one = current_rows(contract, f"lk.{new}", held["new"], "WHERE pnu IN (SELECT pnu FROM one_side WHERE side = 'new')")
    new_dongs = current_rows(contract, f"lk.{new}", held["new"], "WHERE substr(pnu, 1, 10) IN (SELECT substr(pnu, 1, 10) "
                             "FROM one_side WHERE side = 'old' AND total = 0)")
    # A 본번 group's rows on the other side: the old side's by its keys after the move.
    old_groups = current_rows(contract, f"basin.{old}", held["old"], "WHERE pnu IN (SELECT pnu_orig FROM old_keys WHERE "
                              "substr(pnu, 1, 15) IN (SELECT grp FROM group_only WHERE side = 'new'))")
    new_groups = current_rows(contract, f"lk.{new}", held["new"], "WHERE substr(pnu, 1, 15) IN (SELECT grp FROM group_only "
                              "WHERE side = 'old')")
    group_of = ("json_extract_string({t}.real_transaction_json, '$.transactions[*].place_identity_grade') AS g, "
                "list_transform(coalesce(json_extract_string({t}.real_transaction_json, '$.main_lot_group_pnus[*]'), []), "
                "lambda p: substr(p, 11)) AS m")
    statements = (
        ("the renumbering as a macro", "CREATE OR REPLACE TEMP MACRO renum(c) AS coalesce((SELECT dst FROM renumbering "
         "WHERE src = substr(c, 1, 10)) || substr(c, 11), c)"),
        ("the old side's keys", "CREATE OR REPLACE TEMP TABLE old_keys AS SELECT o.pnu AS pnu_orig, coalesce(r.dst || "
         f"substr(o.pnu, 11), o.pnu) AS pnu, o.transaction_total AS total FROM {old_cur} o LEFT JOIN renumbering r ON "
         "substr(o.pnu, 1, 10) = r.src"),
        ("the new side's keys", f"CREATE OR REPLACE TEMP TABLE new_keys AS SELECT pnu, transaction_total AS total FROM {new_cur} s"),
        ("the one-side keys", "CREATE OR REPLACE TEMP TABLE one_side AS SELECT 'old' AS side, o.pnu, o.pnu_orig, o.total "
         "FROM old_keys o ANTI JOIN new_keys n USING (pnu) UNION ALL SELECT 'new', n.pnu, NULL, n.total FROM new_keys n "
         "ANTI JOIN old_keys o USING (pnu)"),
        ("the one-side rows' grades", "CREATE OR REPLACE TEMP TABLE grades AS SELECT s.side, s.pnu, array_to_string("
         "list_sort(list_distinct(json_extract_string(d.real_transaction_json, '$.transactions[*].place_identity_grade'))), "
         f"'+') AS grades FROM one_side s JOIN (SELECT pnu, real_transaction_json, 'old' AS side FROM {old_one} o UNION ALL "
         f"SELECT pnu, real_transaction_json, 'new' FROM {new_one} n) d ON d.side = s.side AND d.pnu = coalesce(s.pnu_orig, s.pnu)"),
        ("the one-side rows of 본번 group deals only", "CREATE OR REPLACE TEMP TABLE group_only AS SELECT side, pnu, "
         "substr(pnu, 1, 15) AS grp FROM grades WHERE coalesce(grades, '') <> '' AND len(list_filter(string_split(grades, "
         f"'+'), lambda x: NOT list_contains({ACCOUNT_GROUP_GRADES}, x))) = 0"),
        # A member is its PNU after the 법정동 (the group key holds the 법정동, moved on the old side).
        ("those groups on the other side", "CREATE OR REPLACE TEMP TABLE group_other AS SELECT side, grp, count(*) FILTER "
         f"(list_has_any(g, {ACCOUNT_GROUP_GRADES})) AS linked_rows, list_distinct(flatten(list(m) FILTER "
         f"(list_has_any(g, {ACCOUNT_GROUP_GRADES})))) AS members FROM (SELECT 'new' AS side, substr(renum(o.pnu), 1, 15) "
         f"AS grp, {group_of.format(t='o')} FROM {old_groups} o UNION ALL SELECT 'old', substr(n.pnu, 1, 15), "
         f"{group_of.format(t='n')} FROM {new_groups} n) GROUP BY ALL"),
        ("the 법정동 whose masked deals Basin's Silver left unplaced", "CREATE OR REPLACE TEMP TABLE old_masked AS SELECT "
         "DISTINCT renum(d.legal_dong_code) AS dong FROM "
         f"{rule(ACCOUNT_DEALS, old_src, 'legal_dong_code, pnu, jibun_raw', 'legal_dong_code IN (SELECT DISTINCT substr(grp, 1, 10) FROM group_only)')} "
         "d WHERE d.pnu IS NULL AND d.jibun_raw LIKE '%*%'"),
        ("the polygons' editions", f"CREATE OR REPLACE TEMP TABLE poly_edition AS SELECT sido_code, max(valid_from_utc) AS "
         f"edition FROM lk.{ACCOUNT_POLYGONS} GROUP BY sido_code"),
        ("the one-side keys a current polygon holds", "CREATE OR REPLACE TEMP TABLE served AS SELECT DISTINCT p.pnu FROM "
         f"lk.{ACCOUNT_POLYGONS} p JOIN poly_edition e ON p.sido_code = e.sido_code AND p.valid_from_utc = e.edition "
         "WHERE p.pnu IN (SELECT pnu FROM one_side)"),
        ("the industrial land among the rows without deals", "CREATE OR REPLACE TEMP TABLE industrial AS SELECT DISTINCT pnu "
         f"FROM {rule(ACCOUNT_LAND, f'lk.{ACCOUNT_LAND}', 'pnu, land_category', 'pnu IN (SELECT pnu FROM one_side WHERE total = 0)')} "
         f"l WHERE land_category IN {ACCOUNT_INDUSTRIAL}"),
        ("the 법정동 with comparables now", "CREATE OR REPLACE TEMP TABLE dong_comparables AS SELECT DISTINCT substr(pnu, 1, 10) "
         f"AS dong FROM {new_dongs} n WHERE json_array_length(real_transaction_json, '$.comparables') > 0"),
        # The old side's deals: Basin's Silver rows on its keys, then what this catalog's Silver says of those deals.
        ("the old keys' deals in Basin's Silver, any version", f"CREATE OR REPLACE TEMP TABLE old_cand AS SELECT DISTINCT "
         f"{ACCOUNT_DEAL_KEY} AS deal FROM {old_src} WHERE pnu IN (SELECT pnu_orig FROM one_side WHERE side = 'old' AND total > 0)"),
        ("the old keys' deals in Basin's Silver", "CREATE OR REPLACE TEMP TABLE old_links AS SELECT s.pnu, d.deal FROM "
         f"{rule(ACCOUNT_DEALS, old_src, old_cols, f'{ACCOUNT_DEAL_KEY} IN (SELECT deal FROM old_cand)')} d JOIN one_side s "
         "ON s.side = 'old' AND s.total > 0 AND d.pnu = s.pnu_orig"),
        ("those deals in this catalog's Silver", "CREATE OR REPLACE TEMP TABLE old_now AS SELECT d.deal, renum(d.pnu) AS pnu, "
         f"d.reason FROM {rule(ACCOUNT_DEALS, new_src, new_cols, f'{ACCOUNT_DEAL_KEY} IN (SELECT deal FROM old_links)')} d"),
        # The new side's deals: this catalog's Silver rows on its keys, then what Basin's Silver said of those deals.
        ("the new keys' deals in this catalog's Silver, any version", "CREATE OR REPLACE TEMP TABLE new_cand AS SELECT DISTINCT "
         f"{ACCOUNT_DEAL_KEY} AS deal FROM {new_src} d LEFT JOIN renumbering m ON substr(d.pnu, 1, 10) = m.src WHERE "
         "coalesce(m.dst || substr(d.pnu, 11), d.pnu) IN (SELECT pnu FROM one_side WHERE side = 'new' AND total > 0)"),
        ("the new keys' deals in this catalog's Silver", "CREATE OR REPLACE TEMP TABLE new_links AS SELECT s.pnu, d.deal, "
         f"d.dataset_slug, d.deal_ym FROM (SELECT *, renum(pnu) AS placed FROM "
         f"{rule(ACCOUNT_DEALS, new_src, new_cols, f'{ACCOUNT_DEAL_KEY} IN (SELECT deal FROM new_cand)')} c) d "
         "JOIN one_side s ON s.side = 'new' AND s.total > 0 AND d.placed = s.pnu"),
        ("those deals in Basin's Silver", "CREATE OR REPLACE TEMP TABLE new_before AS SELECT d.deal, renum(d.pnu) AS pnu, "
         f"d.reason FROM {rule(ACCOUNT_DEALS, old_src, old_cols, f'{ACCOUNT_DEAL_KEY} IN (SELECT deal FROM new_links)')} d"),
        ("Basin's first month by dataset", "CREATE OR REPLACE TEMP TABLE first_month AS SELECT dataset_slug, "
         f"min(CAST(deal_ym AS VARCHAR)) AS first FROM {old_src} GROUP BY 1"),
        ("the links by key", "CREATE OR REPLACE TEMP TABLE links AS "
         "SELECT 'old' AS side, l.pnu, count(*) AS linked, count(*) FILTER (n.deal IS NULL) AS other_absent, "
         "count(*) FILTER (n.deal IS NOT NULL AND n.pnu IS NULL) AS other_withheld, "
         "count(*) FILTER (n.pnu IS NOT NULL AND n.pnu <> l.pnu) AS other_elsewhere, count(*) FILTER (n.pnu = l.pnu) AS other_same, "
         "0 AS other_history, mode(n.reason) FILTER (n.deal IS NOT NULL AND n.pnu IS NULL) AS reason "
         "FROM old_links l LEFT JOIN old_now n USING (deal) GROUP BY ALL "
         "UNION ALL SELECT 'new', l.pnu, count(*), count(*) FILTER (b.deal IS NULL), "
         "count(*) FILTER (b.deal IS NOT NULL AND b.pnu IS NULL), count(*) FILTER (b.pnu IS NOT NULL AND b.pnu <> l.pnu), "
         "count(*) FILTER (b.pnu = l.pnu), count(*) FILTER (b.deal IS NULL AND l.deal_ym < f.first), "
         "mode(b.reason) FILTER (b.deal IS NOT NULL AND b.pnu IS NULL) "
         "FROM new_links l LEFT JOIN new_before b USING (deal) LEFT JOIN first_month f USING (dataset_slug) GROUP BY ALL"),
        ("the one-side keys' facts", "CREATE OR REPLACE TEMP TABLE facts AS SELECT s.side, s.pnu, s.pnu_orig, s.total, "
         "s.pnu IN (SELECT pnu FROM served) AS served, s.pnu IN (SELECT pnu FROM industrial) AS industrial, "
         "substr(s.pnu, 1, 10) IN (SELECT dong FROM dong_comparables) AS dong_comparables, g.grades, k.linked, "
         "k.other_absent, k.other_withheld, k.other_elsewhere, k.other_same, k.other_history, k.reason, "
         "o.pnu IS NOT NULL AS group_only, coalesce(t.linked_rows, 0) AS group_other_rows, "
         "list_contains(coalesce(t.members, []), substr(s.pnu, 11)) AS group_member, "
         "substr(s.pnu, 1, 10) IN (SELECT dong FROM old_masked) AS old_masked "
         "FROM one_side s LEFT JOIN grades g ON g.side = s.side AND g.pnu = s.pnu "
         "LEFT JOIN links k ON k.side = s.side AND k.pnu = s.pnu "
         "LEFT JOIN group_only o ON o.side = s.side AND o.pnu = s.pnu "
         "LEFT JOIN group_other t ON t.side = s.side AND t.grp = o.grp"),
        ("the causes", f"CREATE OR REPLACE TEMP TABLE caused AS SELECT *, {ACCOUNT_CAUSE} AS cause FROM facts"),
    )
    for label, sql in statements:
        if ask(label, sql) is None:
            return
    sides = ask("rows by 시도", "SELECT sido, sum(o), sum(n), sum(b) FROM (SELECT substr(pnu, 1, 2) AS sido, 1 AS o, 0 AS n, "
                "0 AS b FROM old_keys UNION ALL SELECT substr(pnu, 1, 2), 0, 1, 0 FROM new_keys UNION ALL SELECT "
                "substr(pnu, 1, 2), 0, 0, 1 FROM old_keys WHERE pnu IN (SELECT pnu FROM new_keys)) GROUP BY 1 ORDER BY 1")
    moved = ask("Basin's keys the code change table moved", "SELECT substr(pnu_orig, 1, 2), substr(pnu, 1, 2), count(*) "
                "FROM old_keys WHERE pnu <> pnu_orig GROUP BY ALL ORDER BY ALL")
    unique = ask("keys unique after the move", "SELECT count(*), count(DISTINCT pnu) FROM old_keys")
    causes = ask("one-side keys by cause", "SELECT substr(pnu, 1, 2), side, coalesce(cause, 'RESIDUAL'), count(*) FROM caused "
                 "GROUP BY ALL ORDER BY ALL")
    residual = ask("the residual by its facts", "SELECT side, total = 0, served, industrial, dong_comparables, grades, "
                   "linked IS NULL, other_same > 0, group_only, group_other_rows > 0, group_member, old_masked, count(*) "
                   "FROM caused WHERE cause IS NULL GROUP BY ALL ORDER BY 13 DESC LIMIT 60")
    samples = ask("the residual's sample keys", "SELECT side, pnu, pnu_orig, total, served, grades, linked, other_absent, "
                  "other_withheld, other_elsewhere, other_same FROM caused WHERE cause IS NULL ORDER BY hash(pnu) LIMIT 20")
    if None in (sides, moved, unique, causes, residual, samples):
        return
    by_sido = {sido: {"old_rows": o, "new_rows": n, "both": b, "old_only": {}, "new_only": {}} for sido, o, n, b in sides}
    for sido, side, cause, count in causes:
        by_sido.setdefault(sido, {"old_only": {}, "new_only": {}})[f"{side}_only"][cause] = count
    emit(note="takeover accounting: by 시도", table=new, by_sido=by_sido,
         moved={f"{source}->{target}": count for source, target, count in moved})
    emit(note="takeover accounting: the residual by its facts", rows=[list(row) for row in residual])
    emit(note="takeover accounting: the residual's sample keys", rows=[[None if v is None else str(v) for v in row]
                                                                        for row in samples])
    total_residual = sum(count for _, _, cause, count in causes if cause == "RESIDUAL")
    check("takeover accounting: keys unique after the move", unique[0][0], unique[0][1])
    check("takeover accounting: every one-side key has its cause", 0, total_residual)


# ADR-0655 (data API, W143): what the filter table (E1) and its parcel tiles weigh on today's data, read only. The bands
# and steps are the filter catalog's (config/filter-catalog.contract.json, decision 4), in the release image.
FILTER_CATALOG = "/opt/foundation-platform/current/config/filter-catalog.contract.json"


def filter_catalog(path=None):
    """The places section's filters by name, each its x-filter (the column, bands and slider)."""
    with open(path or FILTER_CATALOG, encoding="utf-8") as file:
        return {name: p["x-filter"] for name, p in json.load(file)["places"]["properties"].items()}


def band_sql(attribute, column):
    """The band of `column` by the attribute's upper bounds: 1 below the first, n+1 at or above the last."""
    bounds = attribute["bands"]
    cases = " ".join(f"WHEN {column} < {b} THEN {i}" for i, b in enumerate(bounds, 1))
    return f"CASE WHEN {column} IS NULL THEN NULL {cases} ELSE {len(bounds) + 1} END"


def step_sql(attribute, column):
    """The slider step of `column` by the catalog's formula (the places section's $comment): 1..steps."""
    slider = attribute["slider"]
    f = (lambda v: f"ln({v})") if slider["scale"] == "log" else (lambda v: f"({v})")
    lo, hi, count = slider["min"], slider["max"], slider["steps"]
    value = f"greatest({column}, {lo})" if slider["scale"] == "log" else column
    return (f"CASE WHEN {column} IS NULL THEN NULL ELSE least({count}, greatest(1, 1 + floor({count} * "
            f"({f(value)} - {f(lo)}) / ({f(hi)} - {f(lo)}))::INTEGER)) END")


# The queries a list and a count would run, each timed FILTER_RUNS times with its parameters drawn from the table.
FILTER_RUNS = 30
FILTER_QUERIES = {
    "count: 시군구 + 지목 + 면적": "SELECT count(*) FROM e1 WHERE pnu LIKE '{sigungu}%' AND jimok IN ('08', '09', '05') "
                               "AND area BETWEEN 1000 AND 5000",
    "count: 시도 + 용도지역 + 공시지가 + 최근 거래": "SELECT count(*) FROM e1 WHERE zone = '{zone}' AND price < 300000 "
                                          "AND last_trade_ym IS NOT NULL",
    "list 50: 읍면동 + 지목": "SELECT place_id, pnu, jimok, area, zone, price FROM e1 WHERE pnu LIKE '{emd}%' "
                          "AND jimok IN ('08', '09') ORDER BY pnu LIMIT 50",
    "list 50: 시도 + 면적 + 건물": "SELECT place_id, pnu, jimok, area FROM e1 WHERE area BETWEEN 3000 AND 20000 "
                               "AND has_building ORDER BY pnu LIMIT 50",
}
# The tile attributes, as bands and as raw values, beside today's pnu: the share each adds to a real tile.
FILTER_TILE_PROPERTIES = {
    "pnu": "{'pnu': pnu}",
    "banded": "{'pnu': pnu, 'jimok': jimok, 'area_band': area_band::INTEGER, 'zone': zone, "
              "'price_band': price_band::INTEGER, 'trade_recent': last_trade_ym IS NOT NULL}",
    "steps": "{'pnu': pnu, 'jimok': jimok, 'area_step': area_step::INTEGER, 'zone': zone, "
             "'price_step': price_step::INTEGER, 'trade_recent': last_trade_ym IS NOT NULL}",
    "raw": "{'pnu': pnu, 'jimok': jimok, 'area': area::DOUBLE, 'zone': zone, 'price': price::BIGINT, "
           "'last_trade_ym': last_trade_ym}",
}
FILTER_TILES = 3  # the densest z14 tiles of the 시도


def step_lake_filter_attributes(session, scope, spatial_load, catalog=None):
    """The filter table and tiles on today's data, read only (ADR-0655). `scope` is 시도 codes and `all`, comma-separated;
    the first is a 시도. For each 시도 (every 시도 of the current polygons when `all` is named), E1 is built from the
    current polygons' PNUs and the current rows of the land characteristics (지목·면적), the land use plan (용도지역, the
    lowest included code as the main one), the individual land price, the real transactions (the latest deal month) and
    the building register (whether a title row names the PNU), with place_id from the registry when it has a
    current-row rule, and written as its own Parquet (zstd, ordered by PNU): one 시도 at a time, so memory holds one.
    Then, for each named scope, each FILTER_QUERIES query's p50 and p95 over FILTER_RUNS runs on two threads, over that
    scope's Parquet files as the service reads them; and, for the first 시도, the gzip size of the FILTER_TILES densest
    z14 tiles with each FILTER_TILE_PROPERTIES set, the bands and steps the filter catalog's (DuckDB's ST_AsMVT, extent
    4096, unsimplified: the shares compare, the absolute sizes are not the served tiles')."""
    import gzip
    import random
    import statistics
    import time

    contracts, relation, step = session
    names = [s.strip() for s in (scope or "").split(",") if s.strip()]
    if not check("the scope is 시도 codes and all, the first a 시도", True,
                 bool(names) and all(n == "all" or (len(n) == 2 and n.isdigit()) for n in names) and names[0] != "all"):
        return
    attributes = filter_catalog(catalog)
    polygons = relation(COVERAGE_POLYGONS)
    if not polygons:
        return
    sidos = [n for n in names if n != "all"]
    if "all" in names:
        every = step("filter attributes: every 시도", f"SELECT DISTINCT sido_code FROM {polygons} "
                     "WHERE sido_code IS NOT NULL ORDER BY 1")
        if every is None:
            return
        sidos += [r[0] for r in every if r[0] not in sidos]
    work = os.environ["WORK"]

    def build(sido, with_geometry):
        """One 시도's E1 as the temp table e1 (with the catalog's bands and steps) and its Parquet path, or None."""
        inside = f"pnu LIKE '{sido}%'"

        def current(table, columns, required=True):
            rows = current_rows_of(contracts, relation, table, inside, columns) \
                if required or relation(table, False) else None
            if rows is None:
                emit(note=f"filter attributes: {table} is left out", sido=sido)
            return rows

        traits = current("silver.land_characteristic", "pnu, land_category_code, area_m2")
        plan = current("silver.land_use_plan", "pnu, inclusion_code, zone_code")
        price = current("silver.land_individual_price", "pnu, base_year, base_month, price_per_m2")
        deals = current("silver.real_transaction", "pnu, deal_ym", required=False)
        titles = current("silver.building_register_title", "pnu", required=False)
        registry_rows = None
        if relation("gold.place_id_registry", required=False) and \
                contracts.get("gold.place_id_registry", {}).get("current_rows_sql"):
            registry_rows = current_rows_of(contracts, relation, "gold.place_id_registry",
                                            f"current_code LIKE '{sido}%'", "place_id, current_code")
        if traits is None or plan is None or price is None:
            return None
        parquet = f"{work}/e1-{sido}.parquet"
        area, price_attr = attributes["area_m2"], attributes["price_per_m2"]
        for label, sql in (
                (f"filter attributes: {sido} current polygons",
                 f"CREATE OR REPLACE TEMP TABLE e1_poly AS SELECT DISTINCT ON (pnu) pnu"
                 f"{', geometry_wkb' if with_geometry else ''} FROM {polygons} "
                 f"WHERE sido_code = '{sido}' AND pnu IS NOT NULL AND valid_from_utc = (SELECT max(valid_from_utc) FROM "
                 f"{polygons} WHERE sido_code = '{sido}')"),
                (f"filter attributes: {sido} E1",
                 "CREATE OR REPLACE TEMP TABLE e1 AS WITH "
                 f"c AS (SELECT pnu, any_value(lpad(trim(land_category_code), 2, '0')) AS jimok, any_value(area_m2) AS area "
                 f"FROM ({traits}) GROUP BY pnu), "
                 f"z AS (SELECT pnu, min(zone_code) FILTER (WHERE inclusion_code = '1') AS zone FROM ({plan}) GROUP BY pnu), "
                 # The price and its month are strings in Silver (the provider's text): cast for the arg_max and the bands.
                 f"p AS (SELECT pnu, arg_max(TRY_CAST(price_per_m2 AS DOUBLE), TRY_CAST(base_year AS INTEGER) * 100 "
                 f"+ TRY_CAST(base_month AS INTEGER)) AS price FROM ({price}) GROUP BY pnu), "
                 + (f"t AS (SELECT pnu, max(CAST(deal_ym AS VARCHAR)) AS last_trade_ym FROM ({deals}) GROUP BY pnu), "
                    if deals else "t AS (SELECT NULL::VARCHAR AS pnu, NULL::VARCHAR AS last_trade_ym), ")
                 + (f"b AS (SELECT DISTINCT pnu FROM ({titles})), " if titles else "b AS (SELECT NULL::VARCHAR AS pnu), ")
                 + (f"r AS (SELECT current_code AS pnu, any_value(place_id) AS place_id FROM ({registry_rows}) GROUP BY 1) "
                    if registry_rows else "r AS (SELECT NULL::VARCHAR AS pnu, NULL::VARCHAR AS place_id) ")
                 + "SELECT e.pnu, r.place_id, c.jimok, c.area, z.zone, p.price, t.last_trade_ym, b.pnu IS NOT NULL AS "
                 f"has_building, {band_sql(area, 'c.area')} AS area_band, {band_sql(price_attr, 'p.price')} AS price_band, "
                 f"{step_sql(area, 'c.area')} AS area_step, {step_sql(price_attr, 'p.price')} AS price_step FROM e1_poly e "
                 "LEFT JOIN c USING (pnu) LEFT JOIN z USING (pnu) LEFT JOIN p USING (pnu) LEFT JOIN t USING (pnu) "
                 "LEFT JOIN b USING (pnu) LEFT JOIN r USING (pnu) ORDER BY e.pnu"),
                (f"filter attributes: {sido} E1 as Parquet",
                 f"COPY (SELECT * EXCLUDE (area_band, price_band, area_step, price_step) FROM e1) TO '{parquet}' "
                 "(FORMAT parquet, COMPRESSION zstd)")):
            if step(label, sql) is None:
                return None
        shape = step(f"filter attributes: {sido} E1 shape", "SELECT count(*), count(place_id), count(jimok), count(area), "
                     "count(zone), count(price), count(last_trade_ym), count(*) FILTER (WHERE has_building) FROM e1")
        if shape is None:
            return None
        rows, *filled = shape[0]
        size = os.path.getsize(parquet)
        emit(note="filter attributes: E1", sido=sido, rows=rows, parquet_bytes=size,
             bytes_per_row=round(size / rows, 2) if rows else None,
             filled=dict(zip(("place_id", "jimok", "area", "zone", "price", "last_trade_ym", "has_building"), filled,
                            strict=True)))
        return parquet

    def tiles(sido):
        """The first 시도's densest z14 tiles with each property set; False when a step fails."""
        # z14 tile of a polygon's box centre (EPSG:4326, the column's SRID), the densest first.
        found = step("filter attributes: densest z14 tiles",
                     "SELECT x, y, count(*) FROM (SELECT floor((ST_X(c) + 180) / 360 * 16384)::INT AS x, "
                     "floor((1 - ln(tan(radians(ST_Y(c))) + 1 / cos(radians(ST_Y(c)))) / pi()) / 2 * 16384)::INT AS y "
                     "FROM (SELECT ST_Centroid(ST_Envelope(ST_GeomFromWKB(geometry_wkb))) AS c FROM e1_poly)) "
                     f"GROUP BY ALL ORDER BY 3 DESC LIMIT {FILTER_TILES}")
        if found is None:
            return False
        sizes = []
        for x, y, parcels in found:
            tile = {"z": 14, "x": x, "y": y, "parcels": parcels}
            for name, properties in FILTER_TILE_PROPERTIES.items():
                blob = step(f"filter attributes: tile {x}/{y} {name}",
                            f"SELECT ST_AsMVT(f, 'parcels') FROM (SELECT {properties[:-1]}, 'geom': ST_AsMVTGeom("
                            "ST_Transform(ST_GeomFromWKB(geometry_wkb), 'EPSG:4326', 'EPSG:3857', always_xy := true), "
                            f"ST_Extent(ST_TileEnvelope(14, {x}, {y})), 4096, 64, true)}} AS f FROM e1_poly JOIN e1 "
                            f"USING (pnu) WHERE ST_Intersects(ST_Transform(ST_GeomFromWKB(geometry_wkb), 'EPSG:4326', "
                            f"'EPSG:3857', always_xy := true), ST_TileEnvelope(14, {x}, {y})))")
                if blob is None:
                    return False
                tile[f"{name}_gzip_bytes"] = len(gzip.compress(bytes(blob[0][0] or b""), 6))
            for name in FILTER_TILE_PROPERTIES:
                if name != "pnu":
                    tile[f"{name}_growth_pct"] = round(
                        (tile[f"{name}_gzip_bytes"] / tile["pnu_gzip_bytes"] - 1) * 100, 1) \
                        if tile["pnu_gzip_bytes"] else None
            sizes.append(tile)
        emit(note="filter attributes: tiles", sido=sido, tiles=sizes)
        return True

    if step("filter attributes: spatial", spatial_load) is None:
        return
    files = {}
    for index, sido in enumerate(sidos):
        parquet = build(sido, with_geometry=index == 0)
        if parquet is None:
            return
        files[sido] = parquet
        if index == 0 and not tiles(sido):
            return
    if step("filter attributes: the last 시도's tables go", "DROP TABLE IF EXISTS e1; DROP TABLE IF EXISTS e1_poly") is None \
            or step("filter attributes: two threads", "SET threads = 2") is None:
        return
    draw = random.Random(655)
    for name in names:
        chosen = list(files.values()) if name == "all" else [files[name]]
        listed = ", ".join(f"'{f}'" for f in chosen)
        if step(f"filter attributes: {name} files", f"CREATE OR REPLACE TEMP VIEW e1 AS SELECT * FROM "
                f"read_parquet([{listed}])") is None:
            return
        sigungu = [r[0] for r in step("filter attributes: 시군구", "SELECT DISTINCT substr(pnu, 1, 5) FROM e1") or []]
        emd = [r[0] for r in step("filter attributes: 읍면동", "SELECT DISTINCT substr(pnu, 1, 8) FROM e1") or []]
        zones = [r[0] for r in step("filter attributes: 용도지역", "SELECT zone FROM e1 WHERE zone IS NOT NULL GROUP BY 1 "
                                    "ORDER BY count(*) DESC LIMIT 5") or []]
        if not sigungu or not emd or not zones:
            return
        timings = {}
        for query, template in FILTER_QUERIES.items():
            took = []
            for _ in range(FILTER_RUNS):
                sql = template.format(sigungu=draw.choice(sigungu), emd=draw.choice(emd), zone=draw.choice(zones))
                started = time.perf_counter()
                if step(f"filter attributes: {query}", sql) is None:
                    return
                took.append((time.perf_counter() - started) * 1000)
            took.sort()
            timings[query] = {"p50_ms": round(statistics.median(took), 1),
                              "p95_ms": round(took[int(0.95 * len(took)) - 1], 1)}
        emit(note="filter attributes: queries", scope=name, sido_count=len(chosen), runs=FILTER_RUNS, threads=2,
             parquet_bytes=sum(os.path.getsize(f) for f in chosen), timings=timings)
