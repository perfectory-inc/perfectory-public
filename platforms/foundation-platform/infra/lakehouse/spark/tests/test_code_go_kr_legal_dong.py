"""The code.go.kr parser, the pairing and the crosswalk derivation (root ADR-0143, ADR-0144),
on synthetic data.

Every gate here is proven by planting what it must refuse: a reordered table, a shrunken table, a
split, a 지번 share below the contract's line, a tie, a load unit the registry already holds. Codes
use the synthetic 시도 97–99 and names are made up; the one test that reproduces the real 27 seed
pairs reads their codes from the baseline fixture and invents the names.
"""

from __future__ import annotations

import hashlib
import json
import sys
import tempfile
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock
from xml.sax.saxutils import escape

SPARK_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SPARK_DIR / "jobs"))

import acceptance_gates  # noqa: E402
import code_go_kr_legal_dong as cg  # noqa: E402
import lakehouse_ingest  # noqa: E402
import legal_dong_code_change_pairs as pairs_job  # noqa: E402
import legal_dong_code_change_views as views  # noqa: E402
import vworld_parcel_editions as editions  # noqa: E402

CONTRACT = cg.load_source_contract()
SEED = json.loads((SPARK_DIR.parent / "contracts" / "sigungu-crosswalk-baseline.json").read_text(encoding="utf-8"))
CADASTRAL = pairs_job.cadastral_sido(editions.load())
NOW = datetime(2099, 1, 2, tzinfo=timezone.utc)
DAY = "20990701"


# --- builders ---------------------------------------------------------------------------------


def row(code, name, status="현존", parent="", created="", abolished=""):
    """One full-table row in the site's column order."""

    return [code, name, status, parent, "01", created, abolished, "", name.split()[-1], code, code]


def table_html(rows, headers=None):
    """A page shaped like the site's: a layout table around the result table, unclosed rows."""

    headers = headers or CONTRACT["full_table"]["headers"]
    head = "".join(f'<td class="h">{escape(h)}</td>' for h in headers)
    body = "".join(
        "<tr>" + "".join(f"<td>{escape(c) if c else '&nbsp'}</td>" for c in cells) for cells in rows
    )
    return (
        "<html><body><table><tr><td><table><tr><td>검색</td></tr></table></td></tr></table>"
        f"<table><thead><tr>{head}</tr></thead>{body}</table>"
        "<table><thead><tr><td>분류명</td><td>주제분류명</td></tr></thead><tr><td>공통</td><td>공통</td></tr></table>"
        "</body></html>"
    )


def as_rows(page):
    return cg.parse_full_table_html(page, CONTRACT)


def merged_table(n_extra=0):
    """시도 98 merges into 99 on DAY: one 시군구, two dongs, and filler rows to pass the table's row bound."""

    base = [
        row("9800000000", "합성도", "폐지", "0000000000", abolished=DAY),
        row("9900000000", "합성특별시", parent="0000000000", created=DAY),
        row("9811000000", "합성도 가구", "폐지", "9800000000", abolished=DAY),
        row("9911000000", "합성특별시 가구", parent="9900000000", created=DAY),
        row("9811010100", "합성도 가구 갑동", "폐지", "9811000000", abolished=DAY),
        row("9911010100", "합성특별시 가구 갑동", parent="9911000000", created=DAY),
        row("9811010200", "합성도 가구 을동", "폐지", "9811000000", abolished=DAY),
        row("9911010200", "합성특별시 가구 을동", parent="9911000000", created=DAY),
    ]
    filler = [row(f"97{index:08d}", f"합성채움 {index}동", parent="9700000000", created="20000101") for index in range(n_extra)]
    return base + filler



# --- the full table ---------------------------------------------------------------------------


class FullTableTest(unittest.TestCase):
    def test_the_site_page_becomes_one_row_per_code(self):
        rows = as_rows(table_html(merged_table()))
        self.assertEqual(len(rows), 8)
        first = rows[0]
        self.assertEqual((first["region_cd"], first["status"], first["abolished_date"], first["created_date"]), ("9800000000", cg.ABOLISHED, DAY, ""))
        self.assertEqual(rows[1]["status"], cg.EXISTS)

    def test_a_changed_column_order_is_refused(self):
        # 심은 위반: 생성일과 폐지일 칸이 자리를 바꿨다. 이름으로 옮겨 담지 않고 거부한다.
        headers = list(CONTRACT["full_table"]["headers"])
        headers[5], headers[6] = headers[6], headers[5]
        with self.assertRaisesRegex(cg.SourceFormatError, "columns changed"):
            as_rows(table_html(merged_table(), headers))
        with self.assertRaisesRegex(cg.SourceFormatError, "columns changed"):
            as_rows(table_html(merged_table(), CONTRACT["full_table"]["headers"] + ["새 칸"]))
        with self.assertRaisesRegex(cg.SourceFormatError, "no table headed"):
            as_rows("<html><table><tr><td>점검 중</td></tr></table></html>")

    def test_a_malformed_row_refuses_the_whole_table(self):
        for bad in (
            row("98110101", "합성도 가구 갑동"),  # 10자리가 아님
            row("9811010100", "합성도 가구 갑동", status="미상"),
            row("9811010100", "합성도 가구 갑동", created="2099-07-01"),
        ):
            with self.subTest(bad=bad), self.assertRaises(cg.SourceFormatError):
                as_rows(table_html([bad]))
        with self.assertRaisesRegex(cg.SourceFormatError, "appears twice"):
            as_rows(table_html([row("9811010100", "합성도 가구 갑동")] * 2))

    def test_a_query_that_matches_no_code_is_zero_rows(self):
        # The incident (2026-11-04~07): a changed-since window with no change returned the site's one-cell
        # notice, and the parser refused it as a changed shape, so legal_dong_code_changes failed every day.
        # The page below copies the measured response's result table (2026-11-07, stdate 2026-10-07).
        head = "".join(f'<td class="table_header_center01_blue01">{escape(h)}</td>' for h in CONTRACT["full_table"]["headers"])
        empty = (
            "<table><tr><td colspan=\"2\"><table class=\"table\" width=\"770\"><thead><tr>"
            f"{head}</tr></thead>\n <tr> \n"
            '<td class="table_left" colspan="10" align="center" ><div align="center">'
            f'{CONTRACT["full_table"]["empty_result"]["text"]}</div></td>\n</tr>\n</table></td></tr>'
            '<tr><td width="100" align="right">총 <strong><font color="FF9900">0</font></strong>건</td></tr></table>'
        )
        self.assertEqual(as_rows(empty), [])
        with self.assertRaisesRegex(cg.SourceFormatError, "1 cells"):
            as_rows(empty.replace(CONTRACT["full_table"]["empty_result"]["text"], "점검 중입니다."))
        with self.assertRaises(cg.TableShrunk):
            cg.check_table_size(len(as_rows(empty)), None)  # an empty full table is still refused

    def test_a_table_thirty_percent_smaller_is_refused(self):
        floor, _ = cg.table_size_bounds()
        previous = int(floor.value) * 2
        cg.check_table_size(previous, previous)
        with self.assertRaisesRegex(cg.TableShrunk, "fewer than the previous"):
            cg.check_table_size(int(previous * 0.7), previous)
        with self.assertRaisesRegex(cg.TableShrunk, "below the floor"):
            cg.check_table_size(int(floor.value) - 1, None)



# --- pairing ----------------------------------------------------------------------------------

MIN_SHARE = CONTRACT["pairing"]["jibun_overlap_min_share"]


def lots(*numbers, jimok="대", area=100.0):
    """Lots and their land: ledger kind 1, 본번 n, 부번 0 (`parcel_lineage.lot`), each (지목, m²)."""

    return {f"1{n:04d}0000": (jimok, area) for n in numbers}


def pnu(code, main):
    """A PNU in the synthetic 시도 of `code`: ledger kind 1, 본번 `main`, 부번 0."""

    return f"{code}1{main:04d}0000"


def dong_row(code):
    """A 필지고유번호변동연혁 동-level PNU: the code, 대장구분 0, 본번·부번 0000."""

    return f"{code}000000000"


def dated(links, day=DAY):
    """Official links (old PNU, new PNU) as the pairing reads them: with their 토지이동일자."""

    return [(old, new, day) for old, new in links]


def renamed_table():
    """시도 98 merges into 99 on DAY, and the 동 갑동 is renamed 새갑동 at the same time."""

    rows = merged_table()
    rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
    return as_rows(table_html(rows))


# 갑동's 지번 all left (renumbered), and the parcel-number history is loaded but has no link yet:
# every step had its data and none decided, so a person does (ADR-0144 §3.4).
RENUMBERED = cg.JibunEvidence({"9811010100": lots(1, 2)}, {"9911010100": lots(901, 902)}, "b->a")
# 갑동 held no parcel in the earlier snapshot: the 지번 step had its data and found nothing to weigh,
# and no other step can see it, so a person decides (ADR-0144 §3.4).
NO_PARCELS_BEFORE = cg.JibunEvidence({}, {"9911010100": lots(901)}, "b->a")


class PairingTest(unittest.TestCase):
    def test_the_rule_pairs_a_merger_top_down(self):
        result = cg.pair_changes(as_rows(table_html(merged_table())))
        got = {(p["old_code"], p["new_code"], p["source"].split(":")[0]) for p in result.pairs}
        self.assertEqual(got, {
            ("9800000000", "9900000000", "derived"), ("9811000000", "9911000000", "derived"),
            ("9811010100", "9911010100", "derived"), ("9811010200", "9911010200", "derived"),
        })
        self.assertEqual(result.review, [])

    def test_abolished_the_day_before_is_not_the_same_change_its_dongs_roll_it_up(self):
        rows = merged_table()
        rows[2] = row("9811000000", "합성도 가구", "폐지", "9800000000", abolished="20990630")
        result = cg.pair_changes(as_rows(table_html(rows)))
        got = {p["old_code"]: (p["new_code"], p["source"]) for p in result.pairs}
        self.assertEqual(got["9811000000"], ("9911000000", "derived:children"))

    def test_created_the_day_before_the_abolition_is_not_the_same_change(self):
        # 강원 51 (2023-06): the table dates the new codes the day before the old ones' 폐지일. The rule
        # read that day too until 2026-12-09; the 30527 동 rows carry those 1,485 pairs, and leaving them
        # to it lost no PNU (root ADR-0645 §4, measured 2026-12-09).
        rows = merged_table()
        for cells in rows:
            if cells[2] == "폐지":
                cells[6] = cg._next_day(DAY)
        result = cg.pair_changes(as_rows(table_html(rows)))
        self.assertEqual(result.pairs, [])

    def test_two_days_apart_is_not_the_same_change(self):
        rows = merged_table()
        rows[2] = row("9811000000", "합성도 가구", "폐지", "9800000000", abolished=cg._next_day(cg._next_day(DAY)))
        result = cg.pair_changes(as_rows(table_html(rows)))
        # Its 동 are paired by name in the 시도 and it by the roll-up, never by name at its own level.
        self.assertFalse([p for p in result.pairs if p["old_code"] == "9811000000" and "date+name" in p["source"]])

    def test_a_split_goes_to_the_steward(self):
        rows = merged_table()
        # 심은 분리: 갑동이 같은 가구 아래 같은 이름의 두 동으로 나뉘었다. 시도 범위에서도 둘 사이를 고르지 않는다.
        rows += [row("9911010300", "합성특별시 가구 갑동", parent="9911000000", created=DAY)]
        result = cg.pair_changes(as_rows(table_html(rows)))
        review = {item["old_code"]: item for item in result.review}
        self.assertEqual(review["9811010100"]["reason"], "ambiguous_name_match")
        self.assertEqual(review["9811010100"]["candidates"], ["9911010100", "9911010300"])
        # 시군구 단위 분리: 옛 시군구 하나가 새 시군구 둘로 → 크로스워크 한 칸이 될 수 없다.
        split = [{"old_code": "9800000000", "new_code": "9900000000", "level": "sido", "effective_date": DAY, "source": "s"},
                 {"old_code": "9811000000", "new_code": "9911000000", "level": "sigungu", "effective_date": DAY, "source": "s"},
                 {"old_code": "9811000000", "new_code": "9912000000", "level": "sigungu", "effective_date": DAY, "source": "s"}]
        crosswalk, review = cg.sigungu_crosswalk(split, ["98"])
        self.assertEqual(crosswalk["sido"][0]["old_codes"], ["98"])
        self.assertEqual(crosswalk["sigungu"], [])
        self.assertEqual({item["reason"] for item in review}, {"not_one_to_one"})

    def test_without_the_data_a_code_awaits_it_and_no_steward_may_decide_it(self):
        # ADR-0144 §4: 연속지적 두 판이 없으면 2단계는 돌지 않고, 이름 규칙으로 추정하지도 않는다.
        parsed = renamed_table()
        [item] = cg.pair_changes(parsed).review
        self.assertEqual((item["old_code"], item["status"], item["jibun"]), ("9811010100", "awaiting_data", "jibun evidence off"))
        # 지번이 모두 떠났는데 변동연혁이 적재되지 않았다: 역시 데이터를 기다린다.
        [item] = cg.pair_changes(parsed, jibun=RENUMBERED).review
        self.assertEqual(item["status"], "awaiting_data")
        [item] = cg.pair_changes(parsed, jibun=RENUMBERED, official_links=[]).review
        self.assertEqual(item["status"], "steward")
        plan = pairs_job.plan_derivation(parsed, [], CONTRACT, CADASTRAL, "run", NOW)
        self.assertEqual(plan["counts"]["review_by_status"], {"awaiting_data": 1})
        # The job has no parcel-number history to give (not collected, and the parcel lineage is not
        # evidence: ADR-0145 §2), so a renumbered 동 waits for that data even with both snapshots.
        renumbered = pairs_job.plan_derivation(parsed, [], CONTRACT, CADASTRAL, "run", NOW, RENUMBERED)
        self.assertEqual(renumbered["counts"]["review_by_status"], {"awaiting_data": 1})
        with self.assertRaisesRegex(ValueError, "awaiting_data"):
            pairs_job.steward_rows(plan["review"], ["9811010100=9911010100"], "steward-a", "추정",
                                   {r["region_cd"] for r in parsed}, "s", NOW)

    def test_steward_approvals_are_accepted_only_for_listed_items(self):
        parsed = renamed_table()
        plan = pairs_job.plan_derivation(parsed, [], CONTRACT, CADASTRAL, "run", NOW, NO_PARCELS_BEFORE)
        codes = {r["region_cd"] for r in parsed}
        approved = pairs_job.steward_rows(plan["review"], ["9811010100=9911010100"], "steward-a", "현장 확인", codes, "s", NOW)
        self.assertEqual((approved[0]["source"], approved[0]["kind"]), ("steward:steward-a", "pair"))
        for approvals, why in ((["9811010200=9911010200"], "not on the steward list"),
                               (["9811010100=9999999999"], "not a candidate")):
            with self.subTest(approvals), self.assertRaisesRegex(ValueError, why):
                pairs_job.steward_rows(plan["review"], approvals, "steward-a", "이유", codes, "s", NOW)
        silent = pairs_job.steward_rows(plan["review"], ["9811010100=9911010100"], "steward-a", " ", codes, "s", NOW)
        self.assertIsNone(silent[0]["detail"], "a reason is optional; blank is stored as null")
        # 승인 행을 기록한 다음 날의 도출은 그 짝을 쓰고 목록에서 뺀다.
        next_day = pairs_job.plan_derivation(parsed, approved, CONTRACT, CADASTRAL, "run2", NOW, NO_PARCELS_BEFORE)
        self.assertEqual(next_day["review"], [])
        self.assertIn("steward", next_day["counts"]["pairs_by_evidence"])


class DateNameScopeTest(unittest.TestCase):
    """The date + name rule's scopes (root ADR-0645 §4(b)): the same day, the same own name, unique at
    the narrowest scope that has one — under the parent, then in the 시도."""

    @staticmethod
    def pairs(*extra):
        table = as_rows(table_html([
            row("9700000000", "합성시", parent="0000000000", created="20000101"),
            row("9731000000", "합성시 가군", parent="9700000000", created="20000101"),
            *extra,
        ]))
        return {p["old_code"]: (p["new_code"], p["detail"]) for p in cg.pair_changes(table).pairs}

    def test_a_myeon_promoted_to_an_eup_is_left_to_the_official_record(self):
        # 가면 → 가읍 is another name: the code table alone does not say it is the same place. The 30527
        # 동 rows do (달성 구지면 → 구지읍, 2026-09-30, 15 of 15 codes).
        got = self.pairs(
            row("9731031000", "합성시 가군 가면", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9731025000", "합성시 가군 가읍", parent="9731000000", created=DAY),
            row("9731031021", "합성시 가군 가면 갑리", "폐지", "9731031000", created="20000101", abolished=DAY),
            row("9731025021", "합성시 가군 가읍 갑리", parent="9731025000", created=DAY),
        )
        self.assertEqual(got, {})

    def test_a_code_a_recorded_jibun_pair_holds_is_answered_by_the_rule_too(self):
        # 2026-07-01: 인천 중구·동구·서구 동 codes held only by an earlier run's 지번 pair, which the
        # parcel lineage does not read (root ADR-0645 §3). The rule records its own pair to the same code.
        table = as_rows(table_html([
            row("9700000000", "합성시", parent="0000000000", created="20000101"),
            row("9731000000", "합성시 가군", parent="9700000000", created="20000101"),
            row("9731010100", "합성시 가군 갑동", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9731010200", "합성시 가군 을동", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9732000000", "합성시 나구", parent="9700000000", created=DAY),
            row("9732010100", "합성시 나구 갑동", parent="9732000000", created=DAY),
            row("9732010200", "합성시 나구 을동", parent="9732000000", created=DAY),
        ]))
        recorded = [
            {"old_code": "9731010100", "new_code": "9732010100", "source": "derived:parcel-jibun:a->b"},
            # Another code than the rule's: no second successor.
            {"old_code": "9731010200", "new_code": "9732010100", "source": "derived:parcel-jibun:a->b"},
        ]
        got = sorted((p["old_code"], p["new_code"], p["source"].split(":")[1]) for p in cg.pair_changes(table, recorded).pairs)
        self.assertEqual(got, [
            ("9731010100", "9732010100", "code-go-kr"),
            ("9731010100", "9732010100", "parcel-jibun"),
            ("9731010200", "9732010100", "parcel-jibun"),
        ])

    def test_a_dong_moved_into_a_gu_set_up_the_same_day(self):
        got = self.pairs(
            row("9731010100", "합성시 가군 갑동", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9732000000", "합성시 나구", parent="9700000000", created=DAY),
            row("9732010100", "합성시 나구 갑동", parent="9732000000", created=DAY),
        )
        self.assertEqual(got, {"9731010100": ("9732010100", "sido")})

    def test_a_gu_set_up_the_next_day_is_not_the_same_change(self):
        # 화성 일반구 (2026-02-01, the day after the 폐지일): the 30527 동 rows carry it.
        got = self.pairs(
            row("9731010100", "합성시 가군 갑동", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9732000000", "합성시 나구", parent="9700000000", created=cg._next_day(DAY)),
            row("9732010100", "합성시 나구 갑동", parent="9732000000", created=cg._next_day(DAY)),
        )
        self.assertEqual(got, {})

    def test_step_two_keeps_the_candidate_inside_the_sigungu_mapping(self):
        # Step 1: 정동 alone names 바구's 정동, so the mapping holds 가구 → 바구. Step 2: of 병동's two
        # candidates only the one in 바구 is inside it.
        rows = merged_table() + [
            row("9811010300", "합성도 가구 병동", "폐지", "9811000000", abolished=DAY),
            row("9811010400", "합성도 가구 정동", "폐지", "9811000000", abolished=DAY),
            row("9913000000", "합성특별시 바구", parent="9900000000", created=DAY),
            row("9913010300", "합성특별시 바구 병동", parent="9913000000", created=DAY),
            row("9913010400", "합성특별시 바구 정동", parent="9913000000", created=DAY),
            row("9912000000", "합성특별시 나구", parent="9900000000", created=DAY),
            row("9912010300", "합성특별시 나구 병동", parent="9912000000", created=DAY),
        ]
        got = {p["old_code"]: (p["new_code"], p["detail"]) for p in cg.pair_changes(as_rows(table_html(rows))).pairs}
        self.assertEqual(got["9811010400"], ("9913010400", "sido"))
        self.assertEqual(got["9811010300"], ("9913010300", "sigungu_mapping"))

    def test_two_sido_merged_into_one_both_pair_to_it(self):
        # 광주·전남 → 전남광주 (2026-07-01): under the parent one candidate is the pair even when the
        # other old 시도 names it too. Unique both ways would lose the merger and every code below it.
        table = as_rows(table_html([
            row("9700000000", "합성시", "폐지", "0000000000", abolished=DAY),
            row("9800000000", "합성도", "폐지", "0000000000", abolished=DAY),
            row("9900000000", "합성통합시", parent="0000000000", created=DAY),
        ]))
        got = {p["old_code"]: (p["new_code"], p["detail"]) for p in cg.pair_changes(table).pairs}
        self.assertEqual(got, {"9700000000": ("9900000000", ""), "9800000000": ("9900000000", "")})

    def test_the_scope_stops_at_the_sido(self):
        # 1988-04-23: the table abolished 서울 동대문구 용두1동 the day it created 대전 중구 용두1동.
        got = self.pairs(
            row("9731010100", "합성시 가군 갑동", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9800000000", "합성도", parent="0000000000", created="20000101"),
            row("9811000000", "합성도 가구", parent="9800000000", created="20000101"),
            row("9811010100", "합성도 가구 갑동", parent="9811000000", created=DAY),
        )
        self.assertEqual(got, {})

    def test_a_ri_matches_under_its_parent_only(self):
        # 나군 갑리 is another 리 of the same name, not where 가군 가면 갑리 went. Once 가면 is paired into
        # 다구, its 갑리 pairs under it.
        got = self.pairs(
            row("9731031000", "합성시 가군 가면", "폐지", "9731000000", created="20000101", abolished=DAY),
            row("9731031021", "합성시 가군 가면 갑리", "폐지", "9731031000", created="20000101", abolished=DAY),
            row("9731031022", "합성시 가군 가면 을리", "폐지", "9731031000", created="20000101", abolished=DAY),
            row("9732000000", "합성시 나군", parent="9700000000", created="20000101"),
            row("9732031000", "합성시 나군 나면", parent="9732000000", created="20000101"),
            row("9732031022", "합성시 나군 나면 을리", parent="9732031000", created=DAY),
            row("9733000000", "합성시 다구", parent="9700000000", created=DAY),
            row("9733031000", "합성시 다구 가면", parent="9733000000", created=DAY),
            row("9733031021", "합성시 다구 가면 갑리", parent="9733031000", created=DAY),
        )
        self.assertEqual(got, {"9731031000": ("9733031000", "sido"), "9731031021": ("9733031021", "")})

    def test_a_renamed_sigungu_whose_dongs_keep_their_names_rolls_up_from_them(self):
        rows = merged_table()
        rows[3] = row("9911000000", "합성특별시 마구", parent="9900000000", created=DAY)
        result = cg.pair_changes(as_rows(table_html(rows)))
        got = {p["old_code"]: (p["new_code"], p["rule_verdict"]) for p in result.pairs}
        self.assertEqual(got["9811010100"], ("9911010100", "rule"))
        self.assertEqual(got["9811000000"], ("9911000000", "rollup"))
        self.assertEqual(result.review, [])


class JibunEvidenceTest(unittest.TestCase):
    """ADR-0113 §5's 지번 overlap, the second step (ADR-0144). Polygons are never read."""

    def evidence(self, before, after):
        return cg.JibunEvidence(before, after, "before->after")

    def test_a_renamed_dong_pairs_by_the_dong_that_holds_its_jibun(self):
        table = renamed_table()
        # 새갑동이 옛 갑동의 지번 20개를 모두 갖는다. 날짜·이름 규칙은 이름이 달라 못 정한다.
        jibun = self.evidence({"9811010100": lots(*range(1, 21))}, {"9911010100": lots(*range(1, 21)), "9911010200": lots(500)})
        result = cg.pair_changes(table, jibun=jibun, min_share=MIN_SHARE)
        pair = {p["old_code"]: p for p in result.pairs}["9811010100"]
        self.assertEqual((pair["new_code"], pair["source"], pair["rule_verdict"]),
                         ("9911010100", "derived:parcel-jibun:before->after", "jibun"))
        self.assertEqual(pair["detail"], "jibun_share:1.0000")
        self.assertEqual(result.review, [])

    def test_a_share_below_the_contract_line_is_not_a_pair(self):
        # 심은 분리: 옛 갑동 지번 20개 중 18개(90%)만 새갑동에 있다. 계약의 하한(95%) 아래는 짝이 아니다.
        jibun = self.evidence({"9811010100": lots(*range(1, 21))}, {"9911010100": lots(*range(1, 19))})
        result = cg.pair_changes(renamed_table(), jibun=jibun, min_share=MIN_SHARE)
        self.assertNotIn("9811010100", {p["old_code"] for p in result.pairs})
        [item] = result.review
        self.assertEqual((item["old_code"], item["jibun"], item["candidates"]),
                         ("9811010100", "best 9911010100 share 0.9000", ["9911010100"]))
        self.assertGreater(MIN_SHARE, 0.9, "the planted share must sit below the contract's line")

    def test_a_dong_split_into_two_is_recorded_as_a_split(self):
        # ADR-0144 §3.2: 여러 동으로 나뉘면 분할이다. 어디로 몇 개 갔는지 남기고, 짝으로 쓰지 않는다.
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        jibun = self.evidence({"9811010100": lots(*range(1, 11))},
                              {"9911010100": lots(*range(1, 7)), "9911010300": lots(*range(7, 11))})
        result = cg.pair_changes(as_rows(table_html(rows)), jibun=jibun, min_share=MIN_SHARE)
        [item] = result.review
        self.assertEqual((item["status"], item["split_into"]), ("split", {"9911010100": 6, "9911010300": 4}))
        plan = pairs_job.plan_derivation(as_rows(table_html(rows)), [], CONTRACT, CADASTRAL, "run", NOW, jibun)
        with self.assertRaisesRegex(ValueError, "split"):
            pairs_job.steward_rows(plan["review"], ["9811010100=9911010100"], "steward-a", "추정", None, "s", NOW)

    def test_two_dongs_holding_as_many_jibun_are_not_guessed_between(self):
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        jibun = self.evidence({"9811010100": lots(1, 2)}, {"9911010100": lots(1, 2), "9911010300": lots(1, 2)})
        result = cg.pair_changes(as_rows(table_html(rows)), jibun=jibun, min_share=MIN_SHARE)
        self.assertNotIn("9811010100", {p["old_code"] for p in result.pairs})
        self.assertIn("(tied)", result.review[0]["jibun"])

    def test_a_renamed_sigungu_rolls_up_from_its_dongs(self):
        # 심은 개편: 시군구 가구가 마구로, 그 동들도 새 이름으로 바뀌었다(시도 통합과 같은 날). 상위가
        # 이어지지 않고 이름도 달라 날짜·이름 규칙이 어느 범위에서도 못 정한다. 지번이 동을, 동이 시군구를 잇는다.
        rows = merged_table()
        rows[3] = row("9911000000", "합성특별시 마구", parent="9900000000", created=DAY)
        rows[5] = row("9911010100", "합성특별시 마구 새갑동", parent="9911000000", created=DAY)
        rows[7] = row("9911010200", "합성특별시 마구 새을동", parent="9911000000", created=DAY)
        table = as_rows(table_html(rows))
        self.assertEqual({i["old_code"] for i in cg.pair_changes(table).review},
                         {"9811000000", "9811010100", "9811010200"})
        jibun = self.evidence({"9811010100": lots(1, 2, 3), "9811010200": lots(7)},
                              {"9911010100": lots(1, 2, 3), "9911010200": lots(7)})
        result = cg.pair_changes(table, jibun=jibun, min_share=MIN_SHARE)
        got = {p["old_code"]: (p["new_code"], p["rule_verdict"]) for p in result.pairs}
        self.assertEqual(got["9811000000"], ("9911000000", "rollup"))
        self.assertEqual(got["9811010100"], ("9911010100", "jibun"))
        self.assertEqual(result.review, [])

    def far_away_table(self, *extra):
        """시도 97 (not merged): 갑리 abolished on DAY, 새갑리 and 다른리 created that day in the same
        시도. 시도 98 stands apart and is not paired onto anything."""

        return as_rows(table_html([
            row("9700000000", "합성시", parent="0000000000", created="20000101"),
            row("9731000000", "합성시 가군", parent="9700000000", created="20000101"),
            row("9731025000", "합성시 가군 가면", parent="9731000000", created="20000101"),
            row("9731025021", "합성시 가군 가면 갑리", "폐지", "9731025000", abolished=DAY),
            row("9731025023", "합성시 가군 가면 새갑리", parent="9731025000", created=DAY),
            row("9731025024", "합성시 가군 가면 다른리", parent="9731025000", created=DAY),
            row("9800000000", "합성도", parent="0000000000", created="20000101"),
            row("9831000000", "합성도 나군", parent="9800000000", created="20000101"),
            row("9831025000", "합성도 나군 나면", parent="9831000000", created="20000101"),
            *extra,
        ]))

    # 심은 함정: 다른 시도에서 같은 날 생긴 큰 리. 본번 1–2000 을 모두 가져 옛 갑리의 지번을 전부 덮는다.
    FAR_RI = row("9831025021", "합성도 나군 나면 큰리", parent="9831025000", created=DAY)

    def test_a_far_away_code_whose_lots_cover_the_old_one_does_not_win(self):
        jibun = self.evidence({"9731025021": lots(*range(1, 11))},
                              {"9731025023": lots(*range(1, 7)), "9731025024": lots(*range(7, 11)),
                               "9831025021": lots(*range(1, 2001))})
        result = cg.pair_changes(self.far_away_table(self.FAR_RI), jibun=jibun, min_share=MIN_SHARE)
        self.assertNotIn("9831025021", {p["new_code"] for p in result.pairs})
        # 분할은 분할로 남는다: 먼 리는 후보도, 나뉜 곳도 아니다.
        [item] = result.review
        self.assertEqual((item["status"], item["split_into"]), ("split", {"9731025023": 6, "9731025024": 4}))
        self.assertNotIn("9831025021", item["candidates"])

    def test_the_same_sido_successor_wins_over_a_far_away_superset(self):
        jibun = self.evidence({"9731025021": lots(*range(1, 11))},
                              {"9731025023": lots(*range(1, 11)), "9831025021": lots(*range(1, 2001))})
        result = cg.pair_changes(self.far_away_table(self.FAR_RI), jibun=jibun, min_share=MIN_SHARE)
        self.assertEqual([(p["old_code"], p["new_code"], p["rule_verdict"]) for p in result.pairs],
                         [("9731025021", "9731025023", "jibun")])
        self.assertEqual(result.review, [])

    def test_a_code_created_outside_the_change_window_does_not_win(self):
        # 심은 함정: 같은 시도지만 폐지일과 다른 날(바닥 날짜 뒤) 생긴 리가 지번을 모두 덮는다.
        later = row("9731025029", "합성시 가군 가면 늦은리", parent="9731025000", created="20991001")
        jibun = self.evidence({"9731025021": lots(*range(1, 11))},
                              {"9731025023": lots(*range(1, 11)), "9731025029": lots(*range(1, 2001))})
        result = cg.pair_changes(self.far_away_table(later), jibun=jibun, min_share=MIN_SHARE)
        self.assertEqual([(p["old_code"], p["new_code"]) for p in result.pairs], [("9731025021", "9731025023")])

    def test_the_land_sets_come_from_parcels_and_skip_malformed_ones(self):
        parcels = [(pnu("9811010100", 1), "대", 100), (pnu("9811010100", 2), "대", 100), (pnu("9811010200", 7), "대", 100),
                   ("98110101001", "대", 1), ("x" * 19, "대", 1)]
        self.assertEqual(cg.land_sets(parcels), {"9811010100": lots(1, 2), "9811010200": lots(7)})
        self.assertEqual(cg.land_sets(parcels, {"9811010200"}), {"9811010200": lots(7)})

    # --- the same land, not the same number (owner decision 2026-10-05) ---------------------------

    def test_a_lot_number_reused_for_other_land_does_not_count(self):
        # 심은 함정: 새갑동은 옛 갑동의 지번 1–20 을 모두 갖지만, 같은 번호의 다른 땅이다(지목이 다르거나
        # 면적이 계약의 허용치 밖). 번호만 보면 1.0 으로 짝이 되던 것이 이제는 짝이 아니다.
        tolerance = cg.land_match_tolerance(CONTRACT)
        for what, after in (("another 지목", lots(*range(1, 21), jimok="전")),
                            ("another area", lots(*range(1, 21), area=100.0 * (1 + 3 * tolerance[0]) + tolerance[1]))):
            with self.subTest(what):
                jibun = self.evidence({"9811010100": lots(*range(1, 21))}, {"9911010100": after})
                result = cg.pair_changes(renamed_table(), jibun=jibun, min_share=MIN_SHARE)
                self.assertNotIn("9811010100", {p["old_code"] for p in result.pairs})
                self.assertEqual(result.review[0]["jibun"], "no 지번 in any new code")

    def test_the_same_land_within_the_tolerance_counts(self):
        # 실제 이동: 같은 지목, 면적은 재측량으로 허용치 안에서 달라졌다.
        relative, absolute = cg.land_match_tolerance(CONTRACT)
        moved = {lot: ("대", 100.0 + max(relative * 100.0, absolute) * 0.9) for lot in lots(*range(1, 21))}
        jibun = self.evidence({"9811010100": lots(*range(1, 21))}, {"9911010100": moved})
        result = cg.pair_changes(renamed_table(), jibun=jibun, min_share=MIN_SHARE)
        self.assertEqual({p["old_code"]: p["new_code"] for p in result.pairs}["9811010100"], "9911010100")
        # 작은 필지는 절대 허용치(m²)가, 큰 필지는 비율이 넓다.
        self.assertTrue(cg.same_land(("대", 10.0), ("대", 10.0 + absolute), (relative, absolute)))
        self.assertTrue(cg.same_land(("대", 10_000.0), ("대", 10_000.0 * (1 + relative)), (relative, absolute)))
        self.assertFalse(cg.same_land(("", 10.0), ("", 10.0), (relative, absolute)), "no 지목 is no match")

    def test_the_land_is_read_from_the_boundary_row(self):
        import math
        import struct

        self.assertEqual(cg.jimok_of("123-4대"), "대")
        self.assertEqual(cg.jimok_of("산 12 임"), "임")
        self.assertEqual(cg.jimok_of("123-4"), "")
        # A 0.0001° square in the reserved synthetic coordinates: about 11.1 m × 9.0 m.
        ring = [(127.1231, 36.1231), (127.1232, 36.1231), (127.1232, 36.1232), (127.1231, 36.1232), (127.1231, 36.1231)]
        polygon = struct.pack("<BII", 1, 3, 1) + struct.pack("<I", len(ring)) + b"".join(struct.pack("<dd", *p) for p in ring)
        area = cg.wkb_area_m2(polygon)
        side = math.radians(1e-4) * 6_371_008.8  # 0.0001° of latitude, in metres
        self.assertAlmostEqual(area, side * side * math.cos(math.radians(36.12315)), delta=area * 0.001)
        multi = struct.pack("<BI", 1, 6) + struct.pack("<I", 2) + polygon + polygon
        self.assertAlmostEqual(cg.wkb_area_m2(multi), 2 * area)
        ewkb = struct.pack("<BII", 1, 3 | 0x20000000, 4326) + polygon[5:]
        self.assertAlmostEqual(cg.wkb_area_m2(ewkb), area)
        with self.assertRaisesRegex(ValueError, "not a polygon"):
            cg.wkb_area_m2(struct.pack("<BIdd", 1, 1, 127.1231, 36.1231))

    def test_parcel_lineage_reads_the_same_line_from_the_contract(self):
        self.assertEqual(cg.pl.SPLIT_SIGNAL_OVERLAP, MIN_SHARE)

    def test_a_recorded_pair_stands_when_a_later_run_lacks_its_evidence(self):
        table = renamed_table()
        jibun = self.evidence({"9811010100": lots(1, 2)}, {"9911010100": lots(1, 2)})
        first = pairs_job.plan_derivation(table, [], CONTRACT, CADASTRAL, "run", NOW, jibun)
        later = pairs_job.plan_derivation(table, first["fresh_changes"], CONTRACT, CADASTRAL, "run2", NOW)
        self.assertEqual(later["review"], [])
        self.assertEqual(later["fresh_changes"], [], "a re-run records nothing twice")
        self.assertEqual(later["counts"]["pairs"], first["counts"]["pairs"])


class OfficialParcelHistoryTest(unittest.TestCase):
    """The third step: 지번 renumbered with the code, settled only by the official parcel-number history."""

    def test_official_links_into_one_new_dong_settle_it(self):
        # 심은 재지번: 새갑동의 지번은 옛 갑동과 하나도 겹치지 않는다. 공식 이력만이 잇는다.
        jibun = cg.JibunEvidence({"9811010100": lots(1, 2)}, {"9911010100": lots(901, 902)}, "b->a")
        links = dated([(pnu("9811010100", 1), pnu("9911010100", 901)), (pnu("9811010100", 2), pnu("9911010100", 902))])
        without = cg.pair_changes(renamed_table(), jibun=jibun, min_share=MIN_SHARE)
        self.assertEqual([i["old_code"] for i in without.review], ["9811010100"])
        result = cg.pair_changes(renamed_table(), jibun=jibun, official_links=links, min_share=MIN_SHARE)
        pair = {p["old_code"]: p for p in result.pairs}["9811010100"]
        self.assertEqual((pair["new_code"], pair["source"]), ("9911010100", "official:parcel-history"))

    def test_official_history_decides_before_the_jibun_step_and_wins_a_disagreement(self):
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        table = as_rows(table_html(rows))
        jibun = cg.JibunEvidence({"9811010100": lots(1, 2)}, {"9911010100": lots(1, 2)}, "b->a")
        # The official parcel rows decide only when they link (the contract's share of) the old 동's parcels.
        agree = dated([(pnu("9811010100", 1), pnu("9911010100", 1)), (pnu("9811010100", 2), pnu("9911010100", 2))])
        pair = {p["old_code"]: p for p in cg.pair_changes(table, jibun=jibun, official_links=agree,
                                                         min_share=MIN_SHARE).pairs}["9811010100"]
        self.assertEqual((pair["new_code"], pair["source"]), ("9911010100", "official:parcel-history"))
        # 심은 불일치: 공식 이력은 다른동, 지번은 새갑동. 공식 이력이 이긴다(root ADR-0329); 지번 추정은
        # 기록되지 않고 감사 기록(`official_overruled_inferences`)에 남는다.
        disagree = dated([(pnu("9811010100", 1), pnu("9911010300", 9)), (pnu("9811010100", 2), pnu("9911010300", 10))])
        result = cg.pair_changes(table, jibun=jibun, official_links=disagree, min_share=MIN_SHARE)
        self.assertEqual({p["old_code"]: (p["new_code"], p["source"]) for p in result.pairs}["9811010100"],
                         ("9911010300", "official:parcel-history"))
        plan = pairs_job.plan_derivation(table, [], CONTRACT, CADASTRAL, "run", NOW, jibun, disagree)
        self.assertEqual([(i["old_code"], i["new_code"], i["source"], i["official_targets"])
                          for i in plan["counts"]["official_overruled_inferences"]],
                         [("9811010100", "9911010100", "derived:parcel-jibun:b->a", ["9911010300"])])
        self.assertNotIn(("9811010100", "9911010100"), {(r["old_code"], r["new_code"]) for r in plan["fresh_changes"]})

    def test_links_into_two_dongs_go_to_the_steward(self):
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        links = dated([(pnu("9811010100", 1), pnu("9911010100", 901)), (pnu("9811010100", 2), pnu("9911010300", 902))])
        result = cg.pair_changes(as_rows(table_html(rows)), official_links=links, min_share=MIN_SHARE)
        self.assertNotIn("9811010100", {p["old_code"] for p in result.pairs})
        # Not one pair: the official rows split it, and the review says where they went.
        [item] = [i for i in result.review if i["old_code"] == "9811010100"]
        self.assertEqual((item["status"], item["split_into"]), ("split", {"9911010100": 1, "9911010300": 1}))
        # The same when the provider's 동-level rows name two new 동 (measured: one 화성 동 in 2026-02).
        dong_links = dated([(dong_row("9811010100"), dong_row("9911010100")), (dong_row("9811010100"), dong_row("9911010300"))])
        result = cg.pair_changes(as_rows(table_html(rows)), official_links=dong_links, min_share=MIN_SHARE)
        [item] = [i for i in result.review if i["old_code"] == "9811010100"]
        self.assertEqual((item["status"], sorted(item["split_into"])), ("split", ["9911010100", "9911010300"]))

    def test_a_recorded_derived_pair_the_official_history_contradicts_is_superseded(self):
        # Review of #339: a pair already in the change table skipped the official check. 심은 사고: a
        # 지번 pair recorded before the official history arrived says 새갑동; the history says 다른동. The
        # official evidence supersedes it (root ADR-0329): nothing stops, nothing is deleted.
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        table = as_rows(table_html(rows))
        recorded = [pairs_job.change_row("pair", "derived:parcel-jibun:b->a", "9811010100", "9911010100", "run0", NOW,
                                         level="eupmyeondong", rule_verdict="jibun")]
        disagree = dated([(dong_row("9811010100"), dong_row("9911010300"))])
        plan = pairs_job.plan_derivation(table, recorded, CONTRACT, CADASTRAL, "run1", NOW, None, disagree)
        self.assertEqual({(r["kind"], r["old_code"], r["new_code"]) for r in plan["fresh_changes"] if r["old_code"] == "9811010100"},
                         {("pair", "9811010100", "9911010300"), ("supersession", "9811010100", "9911010100")})
        # Agreeing official evidence, or none, leaves the recorded pair standing.
        agree = dated([(dong_row("9811010100"), dong_row("9911010100"))])
        for links in (agree, None):
            plan = pairs_job.plan_derivation(table, recorded, CONTRACT, CADASTRAL, "run1", NOW, None, links)
            self.assertEqual(plan["counts"]["superseded_pairs"], [])

    def test_a_derived_pair_outside_an_official_split_or_chain_is_superseded_and_the_code_goes_back_to_the_data(self):
        # Review of #341: official rows that settle nothing (a split, or a target abolished again) still
        # say where the 동 went; a recorded derived pair naming none of those codes is withdrawn, and the
        # code is judged as if it had never been paired: a split, or what the data still lacks.
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 다른동", parent="9911000000", created=DAY))
        rows.append(row("9911010400", "합성특별시 가구 셋째동", parent="9911000000", created=DAY))
        table = as_rows(table_html(rows))
        recorded = [pairs_job.change_row("pair", "derived:parcel-jibun:b->a", "9811010100", "9911010400", "run0", NOW,
                                         level="eupmyeondong", rule_verdict="jibun")]
        split = dated([(dong_row("9811010100"), dong_row("9911010100")), (dong_row("9811010100"), dong_row("9911010300"))])
        plan = pairs_job.plan_derivation(table, recorded, CONTRACT, CADASTRAL, "run1", NOW, None, split)
        [withdrawn] = [r for r in plan["fresh_changes"] if r["kind"] == "supersession"]
        self.assertEqual((withdrawn["old_code"], withdrawn["new_code"]), ("9811010100", "9911010400"))
        detail = json.loads(withdrawn["detail"])
        self.assertEqual((detail["superseded_by"], detail["evidence"]["official_targets"]), ([], ["9911010100", "9911010300"]))
        [item] = [i for i in plan["review"] if i["old_code"] == "9811010100"]
        self.assertEqual(item["status"], "split")
        # A chain: the official target was abolished again, so it settles nothing, yet the derived pair
        # names another code.
        rows.append(row("9911010500", "합성특별시 가구 옛동", "폐지", "9911000000", created=DAY, abolished="20990801"))
        chain = dated([(dong_row("9811010100"), dong_row("9911010500"))])
        plan = pairs_job.plan_derivation(as_rows(table_html(rows)), recorded, CONTRACT, CADASTRAL, "run1", NOW, None, chain)
        self.assertEqual([(i["new_code"], i["official_targets"]) for i in plan["counts"]["superseded_pairs"]],
                         [("9911010400", ["9911010500"])])
        # Naming one of the split's codes is not a contradiction.
        inside = [dict(recorded[0], new_code="9911010300", change_key="pair|derived:parcel-jibun:b->a|9811010100|9911010300")]
        plan = pairs_job.plan_derivation(table, inside, CONTRACT, CADASTRAL, "run1", NOW, None, split)
        self.assertEqual(plan["counts"]["superseded_pairs"], [])

    def test_a_few_parcel_rows_are_evidence_not_a_decision_for_the_dong(self):
        # Review of #341: one boundary-adjustment row (1 of the 동's 40 parcels) must not decide where the
        # 동 went. It waits, and says why.
        jibun = cg.JibunEvidence({"9811010100": lots(*range(1, 41))}, {"9911010100": lots(901)}, "b->a")
        stray = dated([(pnu("9811010100", 7), pnu("9911010100", 901))])
        result = cg.pair_changes(renamed_table(), jibun=jibun, official_links=stray, min_share=MIN_SHARE)
        self.assertNotIn("9811010100", {p["old_code"] for p in result.pairs})
        [item] = [i for i in result.review if i["old_code"] == "9811010100"]
        self.assertEqual((item["status"], item["waiting_for"]), ("awaiting_data", "official partial: 1 of 40 parcels linked"))
        # Linking the contract's share of them decides it.
        enough = dated([(pnu("9811010100", n), pnu("9911010100", 900 + n)) for n in range(1, 41)])
        result = cg.pair_changes(renamed_table(), jibun=jibun, official_links=enough, min_share=MIN_SHARE)
        pair = {p["old_code"]: p for p in result.pairs}["9811010100"]
        self.assertEqual((pair["new_code"], pair["detail"]), ("9911010100", "parcel_level"))
        # Without an edition saying what the 동 held, parcel rows cannot be weighed: it waits too.
        result = cg.pair_changes(renamed_table(), official_links=enough, min_share=MIN_SHARE)
        [item] = [i for i in result.review if i["old_code"] == "9811010100"]
        self.assertIn("official partial", item["waiting_for"])

    def test_a_date_and_name_pair_the_official_history_contradicts_in_the_same_run_gives_way(self):
        # 갑동 → 합성특별시 가구 갑동 by the name rule; 심은 공식 이력은 을동으로 옮겼다고 한다. The rule's
        # pair is never recorded; the official one is.
        disagree = dated([(dong_row("9811010100"), dong_row("9911010200"))])
        result = cg.pair_changes(as_rows(table_html(merged_table())), official_links=disagree, min_share=MIN_SHARE)
        self.assertEqual({p["old_code"]: (p["new_code"], p["source"]) for p in result.pairs}["9811010100"],
                         ("9911010200", "official:parcel-history"))
        self.assertEqual([(i["new_code"], i["source"]) for i in result.overruled],
                         [("9911010100", f"derived:code-go-kr:date+name:{DAY}")])
        agree = dated([(dong_row("9811010100"), dong_row("9911010100"))])
        result = cg.pair_changes(as_rows(table_html(merged_table())), official_links=agree, min_share=MIN_SHARE)
        self.assertEqual(result.overruled, [])

    # --- only decisive evidence of the same change contradicts a pair (root ADR-0156) -------------

    EARLIER = "20990415"
    HELD = cg.JibunEvidence({"9811010100": lots(*range(1, 201))}, {"9911010100": lots(*range(14, 201))}, "b->a")

    def merger_with(self, links):
        return pairs_job.plan_derivation(as_rows(table_html(merged_table())), [], CONTRACT, CADASTRAL, "run", NOW,
                                         self.HELD, links)

    def test_a_boundary_adjustment_months_before_a_merger_does_not_contradict_it(self):
        # The production shape of 2026-10-06: 13 of 갑동's 200 parcels moved into 을동 months before the
        # merger renamed the whole 동. The adjustment is the parcels' lineage, not the 동's pair.
        adjustment = dated([(pnu("9811010100", n), pnu("9811010200", 900 + n)) for n in range(1, 14)], self.EARLIER)
        plan = self.merger_with(adjustment)
        pairs = {row["old_code"]: (row["new_code"], row["source"]) for row in plan["fresh_changes"]}
        self.assertEqual(pairs["9811010100"], ("9911010100", f"derived:code-go-kr:date+name:{DAY}"))
        self.assertEqual(plan["counts"]["official_partial_moves"], {"9811010100": 13})
        self.assertEqual(plan["counts"]["official_off_window_decisive"], {})

    def test_decisive_evidence_on_another_day_is_put_before_a_person_not_ignored(self):
        # Review of #348: a whole-동 row on another day is another change, so it does not stop the run;
        # but if the provider dated the same reorganization more than a day off, the pair written may be
        # wrong. It is reported and listed, and no rule or approval clears it.
        plan = self.merger_with(dated([(dong_row("9811010100"), dong_row("9911010200"))], self.EARLIER))
        self.assertIn(("9811010100", "9911010100"), {(r["old_code"], r["new_code"]) for r in plan["fresh_changes"]})
        self.assertEqual(plan["counts"]["official_off_window_decisive"],
                         {"9811010100": [{"new": "9911010200", "changed_on": self.EARLIER, "kind": "dong_level", "share": None}]})
        [item] = [i for i in plan["review"] if i["old_code"] == "9811010100"]
        self.assertEqual((item["kind"], item["status"], item["paired_with"]),
                         ("official_off_window", "official_disagrees_off_window", ["9911010100"]))
        self.assertEqual(plan["counts"]["review_by_status"].get("official_disagrees_off_window"), 1)
        with self.assertRaisesRegex(ValueError, "not on the steward list"):
            pairs_job.steward_rows(plan["review"], ["9811010100=9911010200"], "steward-a", "checked", None, "run", NOW)
        # Parcel rows moving the contract's share elsewhere on another day, with their share.
        parcels = dated([(pnu("9811010100", n), pnu("9911010200", n)) for n in range(1, 201)], "20991001")
        found = self.merger_with(parcels)["counts"]["official_off_window_decisive"]["9811010100"]
        self.assertEqual(found, [{"new": "9911010200", "changed_on": "20991001", "kind": "parcel_level", "share": 1.0}])
        # Off-window evidence naming the pair's own code says nothing new.
        agree = dated([(dong_row("9811010100"), dong_row("9911010100"))], self.EARLIER)
        self.assertEqual(self.merger_with(agree)["counts"]["official_off_window_decisive"], {})

    def test_a_partial_move_on_the_day_of_the_change_does_not_contradict_it(self):
        partial = dated([(pnu("9811010100", n), pnu("9911010200", 900 + n)) for n in range(1, 14)])
        plan = self.merger_with(partial)
        self.assertIn(("9811010100", "9911010100"), {(r["old_code"], r["new_code"]) for r in plan["fresh_changes"]})
        self.assertEqual(plan["counts"]["official_partial_moves"], {"9811010100": 13})

    def test_a_decisive_move_on_the_day_of_the_change_elsewhere_decides_the_pair(self):
        def decided(links):
            plan = self.merger_with(links)
            pair = {r["old_code"]: (r["new_code"], r["source"]) for r in plan["fresh_changes"] if r["kind"] == "pair"}
            return pair["9811010100"], [(i["kind"], i["official_targets"]) for i in plan["counts"]["official_overruled_inferences"]]

        adjustment = dated([(pnu("9811010100", n), pnu("9811010200", 900 + n)) for n in range(1, 14)], self.EARLIER)
        official = ("9911010200", "official:parcel-history")
        whole = dated([(dong_row("9811010100"), dong_row("9911010200"))])
        self.assertEqual(decided(adjustment + whole), (official, [("dong_level", ["9911010200"])]))
        # The day after the 폐지일 is the same change (폐지일 = 생성일 − 1).
        self.assertEqual(decided(dated([(dong_row("9811010100"), dong_row("9911010200"))], cg._next_day(DAY)))[0], official)
        parcels = dated([(pnu("9811010100", n), pnu("9911010200", n)) for n in range(1, 201)])
        self.assertEqual(decided(adjustment + parcels), (official, [("parcel_level", ["9911010200"])]))

    def test_a_boundary_that_is_not_a_polygon_is_skipped_and_counted_up_to_the_contract_bound(self):
        # Review of #339: one point geometry failed the whole run.
        import struct

        import parcel_land

        point = struct.pack("<BIdd", 1, 1, 127.1231, 36.1231)
        self.assertIsNone(parcel_land.polygon_area_m2(point))
        bound = acceptance_gates.threshold(pairs_job.POLYGON_GATE, "non_polygon_share")
        read = [(pnu("9999910100", n), "대", 100.0) for n in range(1, 2001)] + [(pnu("9999910100", 3000), "대", None)]
        counts: dict[str, dict[str, int]] = {}
        kept = pairs_job.drop_non_polygons(read, "209906", bound, counts)
        self.assertEqual((len(kept), counts), (2000, {"209906": {"rows": 2001, "skipped": 1}}))
        self.assertEqual(pairs_job.skipped_of(counts), {"209906": 1})
        planted = [(pnu("9999910100", 1), "대", 100.0), (pnu("9999910100", 2), "대", None)]
        with self.assertRaisesRegex(pairs_job.PolygonsRefused, "not polygons"):
            pairs_job.drop_non_polygons(planted, "209906", bound, {})

    def test_one_dong_level_row_settles_a_renumbered_dong(self):
        # The provider writes a renumbered 동 as one row (대장구분 0, 본번·부번 0000), not one per parcel.
        links = dated([(dong_row("9811010100"), dong_row("9911010100"))])
        self.assertTrue(cg.is_dong_level_link(links[0][0]))
        self.assertFalse(cg.is_dong_level_link(pnu("9811010100", 1)))
        result = cg.pair_changes(renamed_table(), official_links=links, min_share=MIN_SHARE)
        pair = {p["old_code"]: p for p in result.pairs}["9811010100"]
        self.assertEqual((pair["new_code"], pair["source"], pair["detail"]),
                         ("9911010100", "official:parcel-history", "dong_level"))
        self.assertEqual(result.review, [])

    def test_the_official_history_settles_what_the_jibun_sets_leave_below_the_line(self):
        # The 지번 sets split 갑동 below the contract's line (not a pair on their own); the official row
        # decides it first, and the 지번 step never sees it.
        jibun = cg.JibunEvidence({"9811010100": lots(*range(1, 21))}, {"9911010100": lots(*range(1, 19))}, "b->a")
        links = dated([(dong_row("9811010100"), dong_row("9911010100"))])
        result = cg.pair_changes(renamed_table(), jibun=jibun, official_links=links, min_share=MIN_SHARE)
        pair = {p["old_code"]: p for p in result.pairs}["9811010100"]
        self.assertEqual(pair["rule_verdict"], "official_parcel_history")

    def test_official_and_jibun_agreeing_is_one_official_pair(self):
        jibun = cg.JibunEvidence({"9811010100": lots(1, 2)}, {"9911010100": lots(1, 2)}, "b->a")
        links = dated([(dong_row("9811010100"), dong_row("9911010100"))])
        result = cg.pair_changes(renamed_table(), jibun=jibun, official_links=links, min_share=MIN_SHARE)
        self.assertEqual([p["rule_verdict"] for p in result.pairs if p["old_code"] == "9811010100"],
                         ["official_parcel_history"])

    def test_the_job_reads_the_official_links_file_and_settles_the_renumbered_dong(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "table.html").write_text(table_html([*merged_table()[:5], row(
                "9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY), *merged_table()[6:]]), encoding="utf-8")
            (root / "links.txt").write_text(f"{dong_row('9811010100')} {dong_row('9911010100')} {DAY}\n", encoding="utf-8")
            base = ["--snapshot-date", "2099-07-02", "--table-source-record-id", "k", "--validate-only",
                    "--table-html", str(root / "table.html"), "--summary-output", str(root / "summary.json")]
            pairs_job.main(base)
            off = json.loads((root / "summary.json").read_text(encoding="utf-8"))
            pairs_job.main(base + ["--official-links", str(root / "links.txt")])
            on = json.loads((root / "summary.json").read_text(encoding="utf-8"))
            self.assertEqual(on["pairs_by_evidence"].get("official_parcel_history"), 1)
            self.assertEqual(on["review_items"], off["review_items"] - 1)
            (root / "links.txt").write_text(f"{dong_row('9811010100')[:14]} {dong_row('9911010100')} {DAY}\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "19-digit"):
                pairs_job.main(base + ["--official-links", str(root / "links.txt")])
            # An undated link cannot say which change it belongs to.
            (root / "links.txt").write_text(f"{dong_row('9811010100')} {dong_row('9911010100')}\n", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "YYYYMMDD"):
                pairs_job.main(base + ["--official-links", str(root / "links.txt")])


# --- official evidence supersedes a recorded inference (root ADR-0329) ---------------------------

# 시군구 99999: 갑동 (OLD) is abolished on DAY. The code list creates a 갑동 of the same name that day
# (INFERRED, which the date + name rule pairs it with) and a 새갑동 (OFFICIAL, where the official
# parcel-number history, arriving months later, says it went). 을동 (UNTOUCHED) does not change.
OLD, UNTOUCHED, INFERRED, OFFICIAL = "9999910100", "9999910200", "9999910300", "9999910500"
LATER = datetime(2099, 11, 2, tzinfo=timezone.utc)


def supersession_table():
    return as_rows(table_html([
        row("9900000000", "합성도", parent="0000000000", created="20000101"),
        row("9999900000", "합성도 합성시", parent="9900000000", created="20000101"),
        row(OLD, "합성도 합성시 갑동", "폐지", "9999900000", abolished=DAY),
        row(UNTOUCHED, "합성도 합성시 을동", parent="9999900000", created="20000101"),
        row(INFERRED, "합성도 합성시 갑동", parent="9999900000", created=DAY),
        row(OFFICIAL, "합성도 합성시 새갑동", parent="9999900000", created=DAY),
    ]))


class OfficialSupersedesInferenceTest(unittest.TestCase):
    OFFICIAL_LINKS = dated([(dong_row(OLD), dong_row(OFFICIAL))])

    def plan(self, recorded, links=None, run="run", now=NOW):
        return pairs_job.plan_derivation(supersession_table(), recorded, CONTRACT, CADASTRAL, run, now, None, links)

    def first_run(self):
        """The date + name pair, recorded before the official history arrived."""

        first = self.plan([], run="run1")
        [inferred] = first["fresh_changes"]
        self.assertEqual((inferred["kind"], inferred["old_code"], inferred["new_code"], inferred["source"]),
                         ("pair", OLD, INFERRED, f"derived:code-go-kr:date+name:{DAY}"))
        return first["fresh_changes"]

    def test_an_official_pair_arriving_later_supersedes_a_date_and_name_pair_and_reaches_only_its_pnus(self):
        recorded = self.first_run()
        later = self.plan(recorded, self.OFFICIAL_LINKS, run="run2", now=LATER)
        fresh = {row["kind"]: row for row in later["fresh_changes"]}
        self.assertEqual(sorted(fresh), ["pair", "supersession"], "the official pair and the record it supersedes, in one load")
        self.assertEqual((fresh["pair"]["old_code"], fresh["pair"]["new_code"], fresh["pair"]["source"]),
                         (OLD, OFFICIAL, "official:parcel-history"))
        withdrawn = fresh["supersession"]
        self.assertEqual((withdrawn["old_code"], withdrawn["new_code"], withdrawn["source"], withdrawn["rule_verdict"]),
                         (OLD, INFERRED, "official:parcel-history", "superseded"))
        self.assertEqual((withdrawn["effective_date"], withdrawn["recorded_at_utc"]), (DAY, LATER), "valid from the change, recorded now")
        detail = json.loads(withdrawn["detail"])
        self.assertEqual(detail, {
            "reason": "official_evidence_of_the_same_change",
            "supersedes": recorded[0]["change_key"],
            "superseded_source": f"derived:code-go-kr:date+name:{DAY}",
            "superseded_by": [fresh["pair"]["change_key"]],
            "evidence": {"official_targets": [OFFICIAL], "kind": "dong_level", "changed_on": [DAY, cg._next_day(DAY)]},
        })
        self.assertEqual(later["counts"]["superseded_pairs"],
                         [{"old_code": OLD, "new_code": INFERRED, "source": f"derived:code-go-kr:date+name:{DAY}",
                           "official_targets": [OFFICIAL], "kind": "dong_level"}])
        ledger = recorded + later["fresh_changes"]
        self.assertIn(recorded[0], ledger, "append-only: the withdrawn pair is still recorded")

        # Every reader resolves to the official pair, with or without the source column (the Gold
        # build reads `kind, old_code, new_code, level` only).
        self.assertEqual(views.leaf_pairs(ledger), {OLD: {OFFICIAL: "official:parcel-history"}})
        projected = [{k: row[k] for k in ("kind", "old_code", "new_code", "level")} for row in ledger]
        self.assertEqual(set(views.leaf_pairs(projected)[OLD]), {OFFICIAL})

        # Downstream gets exactly the parcels under the old code, the withdrawn code and the official one.
        changed = views.changed_codes(recorded, ledger)
        self.assertEqual(changed, {OLD, INFERRED, OFFICIAL})
        parcels = [pnu(code, n) for code in (OLD, UNTOUCHED, INFERRED, OFFICIAL) for n in (1, 2)]
        reached = {p for p in parcels if any(p.startswith(views.code_prefix(code)) for code in changed)}
        self.assertEqual(reached, {pnu(code, n) for code in (OLD, INFERRED, OFFICIAL) for n in (1, 2)})

        # The lineage keeps the link the official pair carries; the one the withdrawn pair carried,
        # still in the append-only lineage, is not read (`steward_resolved` is every reader's door).
        import lineage_review_queue as queue

        def link(successor, ref):
            return {"predecessor_pnu": pnu(OLD, 1), "successor_pnu": successor, "relation": "code_change",
                    "grade": "code_derived", "evidence_kind": "same_lot_paired_dong", "evidence_ref": ref}

        other = {**link(pnu(UNTOUCHED, 2), "synthetic"), "predecessor_pnu": pnu(UNTOUCHED, 1)}
        stale, current = link(pnu(INFERRED, 1), f"derived:code-go-kr:date+name:{DAY}"), link(pnu(OFFICIAL, 1), "official:parcel-history")
        self.assertCountEqual(queue.steward_resolved([stale, current, other]), [current, other])
        self.assertCountEqual(queue.steward_resolved([stale, other]), [stale, other], "until it is derived again")

    def test_official_evidence_against_a_steward_pair_goes_to_review_not_an_override(self):
        steward = [pairs_job.change_row("pair", "steward:steward-a", OLD, INFERRED, "steward:steward-a:d1", NOW,
                                        level="eupmyeondong", effective_date=DAY, rule_verdict="steward", detail="현장 확인")]
        plan = self.plan(steward, self.OFFICIAL_LINKS, run="run2", now=LATER)
        self.assertEqual(plan["fresh_changes"], [], "a person's pair is neither withdrawn nor replaced by a rule")
        self.assertEqual(views.leaf_pairs(steward + plan["fresh_changes"]), {OLD: {INFERRED: "steward:steward-a"}})
        [item] = [i for i in plan["review"] if i["old_code"] == OLD]
        self.assertEqual((item["kind"], item["status"], item["steward_pair"], item["official"]["official_targets"]),
                         ("official_contradicts_steward", "official_contradicts_steward", INFERRED, [OFFICIAL]))
        self.assertEqual(plan["counts"]["steward_contradicted_by_official"][OLD]["official_targets"], [OFFICIAL])
        self.assertEqual(plan["counts"]["review_by_status"], {"official_contradicts_steward": 1})
        # Not an approvable item: no approval or rule clears it, a person reads both answers.
        with self.assertRaisesRegex(ValueError, "not on the steward list"):
            pairs_job.steward_rows(plan["review"], [f"{OLD}={OFFICIAL}"], "steward-b", "", None, "run", NOW)
        handoff = pairs_job.review_handoff(plan["review"], supersession_table(), True, {}, NOW)
        self.assertEqual(handoff["items"], [], "the steward database takes pair items only")

    def test_official_evidence_dated_outside_the_change_window_still_goes_to_a_person(self):
        recorded = self.first_run()
        off_window = dated([(dong_row(OLD), dong_row(OFFICIAL))], "20990415")
        plan = self.plan(recorded, off_window, run="run2", now=LATER)
        self.assertEqual(plan["fresh_changes"], [], "no supersession: another day is another change (ADR-0156 §2)")
        self.assertEqual(plan["counts"]["superseded_pairs"], [])
        self.assertEqual(views.leaf_pairs(recorded)[OLD], {INFERRED: f"derived:code-go-kr:date+name:{DAY}"})
        [item] = [i for i in plan["review"] if i["old_code"] == OLD]
        self.assertEqual((item["kind"], item["status"], item["paired_with"]),
                         ("official_off_window", "official_disagrees_off_window", [INFERRED]))

    def test_rerunning_after_a_supersession_appends_nothing_and_decides_the_same(self):
        recorded = self.first_run()
        second = self.plan(recorded, self.OFFICIAL_LINKS, run="run2", now=LATER)
        ledger = recorded + second["fresh_changes"]
        for run in ("run3", "run4"):
            again = self.plan(ledger, self.OFFICIAL_LINKS, run=run, now=LATER)
            self.assertEqual(again["fresh_changes"], [], run)
            self.assertEqual(again["counts"]["superseded_pairs"], [], "a withdrawn pair is not judged again")
            self.assertEqual((again["review"], again["crosswalk"]), (second["review"], second["crosswalk"]))
        # Without the official rows (a run that does not read them) the official pair still stands.
        self.assertEqual(self.plan(ledger, run="run5")["fresh_changes"], [])
        self.assertEqual(views.leaf_pairs(ledger), {OLD: {OFFICIAL: "official:parcel-history"}})

# --- the handoff ------------------------------------------------------------------------------


def collect_dir(root, table_rows, name="regcode-20990702T051500Z"):
    """A collector output directory: the manifest and the table, as the Rust collector writes it."""

    root.mkdir(parents=True, exist_ok=True)
    (root / "objects").mkdir(exist_ok=True)
    raw = table_html(table_rows).encode("utf-8")
    (root / "objects" / f"{name}.html").write_bytes(raw)
    manifest = {"collection_date": "2099-07-02", "objects": [{
        "role": "full_table", "object_key": f"bronze/source=codegokr__legal_dong_code/{name}.html",
        "local_path": f"objects/{name}.html", "checksum_sha256": hashlib.sha256(raw).hexdigest(), "size_bytes": len(raw)}]}
    (root / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return root


class HandoffTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.state = self.root / "state"
        # The floor is the acceptance gate's business (FullTableTest); here a small one keeps the tables small.
        self.contract = json.loads(json.dumps(CONTRACT))
        _, shrink = cg.table_size_bounds()
        small = acceptance_gates.Bound(cg.SIZE_GATE, "rows", "mustBeGreaterOrEqualTo", 10)
        floor = mock.patch.object(cg, "table_size_bounds", return_value=(small, shrink))
        floor.start()
        self.addCleanup(floor.stop)
        self.rows = merged_table(n_extra=40)

    def tearDown(self):
        self.tmp.cleanup()

    def test_a_changed_table_hands_off_once_and_an_unchanged_day_hands_off_nothing(self):
        first = cg.stage_handoff(collect_dir(self.root / "a", self.rows), self.state, self.contract, NOW)
        self.assertEqual(first["status"], "staged")
        pending = self.state / "pending" / first["handoff"]
        handoff = json.loads((pending / "handoff.json").read_text(encoding="utf-8"))
        self.assertEqual((handoff["row_count"], handoff["snapshot_date"]), (len(self.rows), "2099-07-02"))
        self.assertTrue((pending / "objects" / f"{first['handoff']}.html").exists())
        same = cg.stage_handoff(collect_dir(self.root / "b", self.rows, name="regcode-20990703T051500Z"), self.state, self.contract, NOW)
        self.assertEqual(same["status"], "unchanged")
        self.assertEqual(sorted(p.name for p in (self.state / "pending").iterdir()), [first["handoff"]])
        with self.assertRaises(FileExistsError):
            cg.stage_handoff(collect_dir(self.root / "d", self.rows + [row("9799999999", "합성 새동")], name=first["handoff"]),
                             self.state, self.contract, NOW)

    def test_a_shrunken_or_reshaped_table_is_refused_and_hands_off_nothing(self):
        cg.stage_handoff(collect_dir(self.root / "a", self.rows), self.state, self.contract, NOW)
        before = sorted(p.name for p in (self.state / "pending").iterdir())
        shrunk = self.rows[: int(len(self.rows) * 0.7)]
        with self.assertRaises(cg.TableShrunk):
            cg.stage_handoff(collect_dir(self.root / "b", shrunk, name="regcode-20990703T051500Z"), self.state, self.contract, NOW)
        broken = collect_dir(self.root / "c", self.rows, name="regcode-20990704T051500Z")
        table = broken / "objects" / "regcode-20990704T051500Z.html"
        table.write_text(table.read_text(encoding="utf-8").replace("폐지구분", "상태"), encoding="utf-8")
        with self.assertRaises(cg.SourceFormatError):
            cg.stage_handoff(broken, self.state, self.contract, NOW)  # 내용이 Bronze 의 sha256 과도 다르다
        self.assertEqual(sorted(p.name for p in (self.state / "pending").iterdir()), before)

    def test_every_passing_run_records_when_it_checked(self):
        first = NOW.replace(day=3)
        cg.stage_handoff(collect_dir(self.root / "a", self.rows), self.state, self.contract, first)
        accepted = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        self.assertEqual(accepted["checked_at_utc"], first.isoformat())
        later = NOW.replace(day=9)
        same = cg.stage_handoff(collect_dir(self.root / "b", self.rows, name="regcode-20990709T051500Z"), self.state, self.contract, later)
        self.assertEqual(same["status"], "unchanged")
        after = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        self.assertEqual(after["checked_at_utc"], later.isoformat())
        self.assertEqual(after["table_object_key"], accepted["table_object_key"], "an unchanged run keeps the handed-off table")


def probe_dir(root, table_rows, since, name="regcode-probe-20990702T051500Z"):
    """A changed-since probe's output directory, as the Rust collector writes it (root ADR-0322 §2)."""

    collect_dir(root, table_rows, name=name)
    manifest = json.loads((root / "manifest.json").read_text(encoding="utf-8"))
    manifest["changed_since"] = since
    manifest["objects"][0]["role"] = "changed_since_probe"
    (root / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return root


class ChangedSinceProbeTest(unittest.TestCase):
    """The probe confirms the accepted table only for the window a full run anchored (root ADR-0322 §2).

    The incident: the collector downloaded the 58 MB table about ten times a day (2026-10 audit) while
    it stood still; the site's 변경기간 filter answers the same question in about 70 KB.
    """

    def setUp(self):
        HandoffTest.setUp(self)
        self.dated = [r for r in self.rows if r[5] == DAY or r[6] == DAY]
        self.probe = self.contract["full_table"]["changed_since_probe"]

    def tearDown(self):
        self.tmp.cleanup()

    def anchor(self, at):
        since = cg.probe_window(self.state, self.contract, at)
        return cg.stage_handoff(collect_dir(self.root / f"full-{at:%d%H}", self.rows), self.state, self.contract, at,
                                probe_dir=probe_dir(self.root / f"anchor-{at:%d%H}", self.dated, since)), since

    def test_the_first_window_is_today_on_the_site_calendar_minus_the_lookback(self):
        late_utc = datetime(2099, 1, 2, 20, tzinfo=timezone.utc)  # 2099-01-03 05:00 KST
        self.assertEqual(cg.probe_window(self.state, self.contract, late_utc),
                         (late_utc.astimezone(cg.KST).date() - cg.timedelta(days=self.probe["lookback_days"])).isoformat())

    def test_the_same_rows_for_the_anchored_window_confirm_the_table_without_it(self):
        _, since = self.anchor(NOW)
        later = NOW + cg.timedelta(days=1)
        self.assertEqual(cg.probe_window(self.state, self.contract, later), since, "the anchored window is reused")
        result = cg.check_probe(probe_dir(self.root / "p1", self.dated, since), self.state, self.contract, later)
        self.assertEqual((result["status"], result["confirmed_by"]), ("unchanged", "probe"))
        accepted = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        self.assertEqual(accepted["checked_at_utc"], later.isoformat(), "the hub's freshness check sees the probe")
        self.assertEqual(accepted["full_checked_at_utc"], NOW.isoformat(), "a probe is not a full confirmation")

    def test_a_new_dated_code_or_a_moved_window_reads_the_full_table(self):
        _, since = self.anchor(NOW)
        later = NOW + cg.timedelta(days=1)
        added = self.dated + [row("9911010300", "합성특별시 가구 병동", parent="9911000000", created=DAY)]
        result = cg.check_probe(probe_dir(self.root / "p1", added, since), self.state, self.contract, later)
        self.assertEqual((result["status"], result["reason"]), ("check", "the site lists other changes"))
        moved = cg.check_probe(probe_dir(self.root / "p2", self.dated, "2098-01-01"), self.state, self.contract, later)
        self.assertEqual((moved["status"], moved["reason"]), ("check", "window moved"))
        accepted = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        self.assertEqual(accepted["checked_at_utc"], NOW.isoformat(), "a probe that cannot confirm records nothing")

    def test_the_full_table_is_owed_every_reconcile_interval_and_re_anchors_the_window(self):
        _, since = self.anchor(NOW)
        due = NOW + cg.timedelta(days=self.probe["full_reconcile_days"])
        fresh = cg.probe_window(self.state, self.contract, due)
        self.assertGreater(fresh, since, "a due reconcile asks from a fresh window")
        result = cg.check_probe(probe_dir(self.root / "p1", self.dated, since), self.state, self.contract, due)
        self.assertEqual((result["status"], result["reason"]), ("check", "full reconcile due"))
        _, anchored = self.anchor(due)
        self.assertEqual(anchored, fresh)
        accepted = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        self.assertEqual((accepted["probe"]["since"], accepted["full_checked_at_utc"]), (fresh, due.isoformat()))

    def test_a_table_accepted_before_the_probe_is_read_whole_once(self):
        cg.stage_handoff(collect_dir(self.root / "legacy", self.rows), self.state, self.contract, NOW)
        legacy = json.loads((self.state / "accepted.json").read_text(encoding="utf-8"))
        for key in ("probe", "full_checked_at_utc", "confirmed_by"):
            legacy.pop(key, None)
        (self.state / "accepted.json").write_text(json.dumps(legacy), encoding="utf-8")
        since = cg.probe_window(self.state, self.contract, NOW)
        result = cg.check_probe(probe_dir(self.root / "p1", self.dated, since), self.state, self.contract, NOW)
        self.assertEqual((result["status"], result["reason"]), ("check", "no anchored window"))
        self.assertEqual(cg.check_probe(probe_dir(self.root / "p2", self.dated, since), self.root / "none",
                                        self.contract, NOW)["reason"], "no accepted table")


# --- steward decisions and reruns -------------------------------------------------------------


class StrayLotTest(unittest.TestCase):
    """A 동 with one real destination below the line is a person's, not a split (ADR-0113 §5, ADR-0144 §4).

    Measured shape (2026-07, 서구 가정동): 94.9% of its 지번 under one new 동, and single same-land lots
    scattered over many others. Counting every stray as a destination made it `split`, which no
    steward may approve, and the lineage then refused the 동 every day.
    """

    def plan(self, after):
        # 갑동 is renamed (no name match) and a 병동 is created beside it on the same day.
        rows = merged_table()
        rows[5] = row("9911010100", "합성특별시 가구 새갑동", parent="9911000000", created=DAY)
        rows.append(row("9911010300", "합성특별시 가구 병동", parent="9911000000", created=DAY))
        evidence = cg.JibunEvidence({"9811010100": lots(*range(1, 101))}, after, "b->a")
        return cg.pair_changes(as_rows(table_html(rows)), jibun=evidence, min_share=MIN_SHARE)

    def item(self, result):
        return next(i for i in result.review if i["old_code"] == "9811010100")

    def test_one_real_destination_and_a_stray_lot_is_a_stewards_with_that_candidate(self):
        # 심은 위반 (the old rule): 94 lots under one 동 and 1 stray under another read as a split.
        item = self.item(self.plan({"9911010100": lots(*range(1, 95)), "9911010300": lots(95)}))
        self.assertEqual(item["status"], "steward")
        self.assertIn("9911010100", item["candidates"])
        self.assertEqual(item["split_into"], {"9911010100": 94, "9911010300": 1}, "the strays stay visible")

    def test_two_real_destinations_are_a_split(self):
        item = self.item(self.plan({"9911010100": lots(*range(1, 61)), "9911010300": lots(*range(61, 101))}))
        self.assertEqual(item["status"], "split")


class SigunguSplitTest(unittest.TestCase):
    def test_a_sigungu_whose_dongs_went_to_two_sigungu_is_a_split_not_a_stewards(self):
        # The shape of a real 2026-07 reorganization, on synthetic codes: one 시군구 is abolished and its
        # two 동 are recorded into two different new 시군구. No name matches, and the 지번 step holds no
        # parcels under a 시군구 code itself. 심은 위반 (the old classifier): `steward` with no candidate, a
        # pair a person was asked to choose, which would map the whole 시군구 onto one new code.
        rows = [
            row("9800000000", "합성도", "폐지", "0000000000", abolished=DAY),
            row("9900000000", "합성특별시", parent="0000000000", created=DAY),
            row("9811000000", "합성도 가구", "폐지", "9800000000", abolished=DAY),
            row("9912000000", "합성특별시 나구", parent="9900000000", created=DAY),
            row("9913000000", "합성특별시 다구", parent="9900000000", created=DAY),
            row("9811010100", "합성도 가구 갑동", "폐지", "9811000000", abolished=DAY),
            row("9811010200", "합성도 가구 을동", "폐지", "9811000000", abolished=DAY),
            row("9912010100", "합성특별시 나구 갑동", parent="9912000000", created=DAY),
            row("9913010100", "합성특별시 다구 을동", parent="9913000000", created=DAY),
        ]
        table = as_rows(table_html(rows))
        recorded = [
            pairs_job.change_row("pair", "official:parcel-history", old, new, "seed", NOW, level="eupmyeondong",
                                 rule_verdict="official_parcel_history")
            for old, new in (("9811010100", "9912010100"), ("9811010200", "9913010100"))
        ]
        plan = pairs_job.plan_derivation(table, recorded, CONTRACT, CADASTRAL, "run", NOW,
                                         cg.JibunEvidence({}, {"9912010100": lots(1)}, "b->a"))
        item = next(i for i in plan["review"] if i["old_code"] == "9811000000")
        self.assertEqual((item["status"], item["split_into"]), ("split", {"9912000000": 1, "9913000000": 1}))
        with self.assertRaisesRegex(ValueError, "the data decides it"):
            pairs_job.steward_rows(plan["review"], ["9811000000=9912000000"], "steward-a", "추정", None, "s", NOW)

    def test_a_sigungu_whose_dongs_all_went_to_one_sigungu_is_still_paired_by_the_rollup(self):
        rows = merged_table()
        rows[3] = row("9911000000", "합성특별시 새가구", parent="9900000000", created=DAY)  # no name match
        recorded = [
            pairs_job.change_row("pair", "official:parcel-history", old, new, "seed", NOW, level="eupmyeondong",
                                 rule_verdict="official_parcel_history")
            for old, new in (("9811010100", "9911010100"), ("9811010200", "9911010200"))
        ]
        plan = pairs_job.plan_derivation(as_rows(table_html(rows)), recorded, CONTRACT, CADASTRAL, "run", NOW,
                                         cg.JibunEvidence({}, {}, "b->a"))
        self.assertIn(("9811000000", "9911000000"), {(p["old_code"], p["new_code"]) for p in plan["fresh_changes"]})
        self.assertNotIn("9811000000", {i["old_code"] for i in plan["review"]})


class StewardOnlyRerunTest(unittest.TestCase):
    KEY = "bronze/source=codegokr__legal_dong_code/operation=regCodeL/regcode-x.html"

    def test_rows_a_steward_decision_unlocks_are_appended_by_a_rerun_on_the_same_table(self):
        # 시군구에 후보가 없으니 그 아래 동들도 짝을 못 찾는다. 스튜어드가 시군구를 승인하면, 같은 표로
        # 다시 도는 다음 실행이 동의 짝을 새로 얻는다. 그 행들이 적재 단위가 겹쳐 조용히 버려지면 안 된다.
        rows = merged_table()
        rows[3] = row("9911000000", "합성특별시 새가구", parent="9900000000", created=DAY)
        # The same 동 names under another new 시군구 the same day: the rule cannot choose in the 시도.
        rows += [row("9912000000", "합성특별시 나구", parent="9900000000", created=DAY),
                 row("9912010100", "합성특별시 나구 갑동", parent="9912000000", created=DAY),
                 row("9912010200", "합성특별시 나구 을동", parent="9912000000", created=DAY)]
        table = as_rows(table_html(rows))
        codes = {r["region_cd"] for r in table}
        registry, held = set(), []
        # The 지번 step ran and found nothing (no parcels under these codes), so what is left is a
        # steward's (ADR-0144 §3.4).
        data = (cg.JibunEvidence({}, {}, "b->a"),)

        def append(batch):
            # As `append-legal-dong-code-changes` appends: a load unit the registry holds is refused, never skipped.
            units = sorted({r["derivation_run_id"] for r in batch})
            if batch:
                self.assertTrue(lakehouse_ingest.decide_whether_to_append({unit: 1 for unit in registry}, units),
                                f"the load unit {units} collided with an earlier run's: its rows would be dropped")
            registry.update(units)
            held.extend(batch)

        day1 = NOW
        plan = pairs_job.plan_derivation(table, [], CONTRACT, CADASTRAL, pairs_job.pairing_run_id(self.KEY, day1), day1, *data)
        append(plan["fresh_changes"])
        self.assertEqual({i["old_code"] for i in plan["review"]}, {"9811000000", "9811010100", "9811010200"})

        day2 = NOW.replace(day=3)
        decision = [("20990103T000000Z-steward-a.json", {"steward": "steward-a", "reason": "현장 확인",
                                                         "approve": ["9811000000=9911000000"]})]
        before = pairs_job.plan_derivation(table, list(held), CONTRACT, CADASTRAL, pairs_job.pairing_run_id(self.KEY, day2), day2, *data)
        steward, verdicts = pairs_job.fold_steward_decisions(decision, before["review"], codes, day2)
        self.assertEqual(list(verdicts.values()), ["recorded"])
        append(steward)
        after = pairs_job.plan_derivation(table, list(held), CONTRACT, CADASTRAL, pairs_job.pairing_run_id(self.KEY, day2), day2, *data)
        unlocked = {(r["old_code"], r["new_code"]) for r in after["fresh_changes"]}
        self.assertEqual(unlocked, {("9811010100", "9911010100"), ("9811010200", "9911010200")})
        append(after["fresh_changes"])
        self.assertTrue(unlocked <= {(r["old_code"], r["new_code"]) for r in held})
        self.assertEqual(pairs_job.plan_derivation(table, list(held), CONTRACT, CADASTRAL, "run3", day2, *data)["review"], [])

    def test_each_run_loads_under_its_own_unit(self):
        # 예전의 표 키 하나짜리 실행 id 는 같은 표로 다시 돈 실행의 행을 이미 적재된 단위로 만들었다.
        self.assertNotEqual(pairs_job.pairing_run_id(self.KEY, NOW), pairs_job.pairing_run_id(self.KEY, NOW.replace(day=3)))


class StewardDecisionTest(unittest.TestCase):
    def test_a_staged_decision_is_checked_now_and_again_when_folded(self):
        parsed = renamed_table()
        plan = pairs_job.plan_derivation(parsed, [], CONTRACT, CADASTRAL, "run", NOW, NO_PARCELS_BEFORE)
        with tempfile.TemporaryDirectory() as tmp:
            review = Path(tmp) / "steward-review.json"
            review.write_text(json.dumps({"review": plan["review"]}), encoding="utf-8")
            out = Path(tmp) / "pending"
            base = ["stage-steward-decision", "--review", str(review), "--output-dir", str(out), "--steward", "steward-a", "--reason", "현장 확인"]
            with self.assertRaisesRegex(ValueError, "not on the steward list"):
                pairs_job.main(base + ["--approve", "9811010200=9911010200"])
            self.assertFalse(out.exists() and any(out.iterdir()), "a refused decision leaves no file")
            self.assertEqual(pairs_job.main(base + ["--approve", "9811010100=9911010100"]), 0)
            decisions = [(p.name, json.loads(p.read_text(encoding="utf-8"))) for p in out.glob("*.json")]
        steward, verdicts = pairs_job.fold_steward_decisions(decisions, plan["review"], {r["region_cd"] for r in parsed}, NOW)
        self.assertEqual(list(verdicts.values()), ["recorded"])
        self.assertEqual(steward[0]["source"], "steward:steward-a")
        # 그 사이 목록이 바뀌었으면(이미 짝이 생김) 기록하지 않고 그렇다고 말한다.
        _, stale = pairs_job.fold_steward_decisions(decisions, [], set(), NOW)
        self.assertTrue(list(stale.values())[0].startswith("rejected"))


class SeedReproductionTest(unittest.TestCase):
    def test_the_derived_crosswalk_reproduces_the_seed_pairs(self):
        # 씨앗의 시도·시군구 코드로 7월 1일 통합의 전체 표를 만든다(이름은 지어낸 것). 날짜·이름 규칙만으로
        # 씨앗 27쌍과 같은 크로스워크가 나와야 한다.
        merged = SEED["sido"][0]
        rows = [row(merged["new_code"] + "00000000", "합성통합시", parent="0000000000", created=DAY)]
        rows += [row(old + "00000000", f"합성옛시도{old}", "폐지", "0000000000", abolished=DAY) for old in merged["old_codes"]]
        for index, pair in enumerate(SEED["sigungu"]):
            name = f"합성구{index:02d}"
            rows.append(row(pair["new_code"] + "00000", f"합성통합시 {name}", parent=merged["new_code"] + "00000000", created=DAY))
            rows.append(row(pair["old_code"] + "00000", f"합성옛시도 {name}", "폐지", pair["old_code"][:2] + "00000000", abolished=DAY))
        parsed = as_rows(table_html(rows))
        expected = {(p["old_code"], p["new_code"]) for p in SEED["sigungu"]}
        result = cg.pair_changes(parsed)
        crosswalk, review = cg.sigungu_crosswalk(result.pairs, CADASTRAL)
        self.assertEqual({(e["old_code"], e["new_code"]) for e in crosswalk["sigungu"]}, expected)
        self.assertEqual(crosswalk["sido"], [{"new_code": merged["new_code"], "old_codes": sorted(merged["old_codes"]),
                                              "effective_date": DAY}])
        self.assertEqual(review, [])
        # The projection is the crosswalk view of the change table once this run's rows are in it,
        # old → new (ADR-0145): the 27 pairs come back from the table's rows alone.
        plan = pairs_job.plan_derivation(parsed, [], CONTRACT, CADASTRAL, "run", NOW)
        projection = pairs_job.projection_document(plan, "2099-07-02", "bronze/k", "1", NOW)
        self.assertEqual(projection["schema_version"], "foundation-platform.sigungu_crosswalk_projection.v2")
        self.assertEqual((projection["change_table"], projection["change_table_snapshot_id"]), ("silver.legal_dong_code_change", "1"))
        self.assertEqual({(e["old_code"], e["new_code"]) for e in projection["sigungu"]}, expected)
        self.assertEqual(projection["sido"], [{"new_code": merged["new_code"], "old_codes": sorted(merged["old_codes"]),
                                               "effective_date": DAY}])
        self.assertEqual(views.sigungu_crosswalk_view(plan["fresh_changes"], CADASTRAL)[0], plan["crosswalk"])


class TheNoticeBoardIsNotASourceTest(unittest.TestCase):
    def test_no_board_endpoint_or_parser_remains(self):
        # ADR-0144: 원천은 내려받은 데이터뿐이다. 게시판 주소가 계약으로 돌아오면 거부한다.
        self.assertFalse({"notice_list", "notice_detail", "attachment"} & set(CONTRACT))
        self.assertNotIn("bbsmng", json.dumps(CONTRACT))
        for name in ("parse_notice_list_html", "notices_to_fetch", "parse_notice_spreadsheet", "notice_official_pairs"):
            self.assertFalse(hasattr(cg, name), name)


if __name__ == "__main__":
    unittest.main()


class TheChangeTableDoesNotReadTheLineageTest(unittest.TestCase):
    def test_the_pairing_job_reads_no_parcel_lineage(self):
        # ADR-0145 §2: the lineage reads its 동 pairs from the change table, so the change table may not
        # take the lineage as evidence, or each would read the other. 심은 위반: the option or a read of
        # the lineage table coming back into the job.
        import ast

        source = (SPARK_DIR / "jobs" / "legal_dong_code_change_pairs.py").read_text(encoding="utf-8")
        tree = ast.parse(source)
        strings = [node.value for node in ast.walk(tree) if isinstance(node, ast.Constant) and isinstance(node.value, str)]
        self.assertFalse([value for value in strings if "parcel_lineage" in value or "parcel-lineage" in value])
        with self.assertRaises(SystemExit):
            pairs_job.parse_args(["--snapshot-date", "2099-07-02", "--table-source-record-id", "k", "--validate-only",
                                  "--table-html", "t.html", "--parcel-lineage-table", "silver.parcel_lineage"])
        planted = source.replace('parser.add_argument("--steward-decisions"',
                                 'parser.add_argument("--parcel-lineage-table")\n    parser.add_argument("--steward-decisions"')
        self.assertNotEqual(planted, source, "the planted option must land in the source")
        planted_strings = [node.value for node in ast.walk(ast.parse(planted))
                           if isinstance(node, ast.Constant) and isinstance(node.value, str)]
        self.assertTrue([value for value in planted_strings if "parcel-lineage" in value], "the check must see a planted read")
