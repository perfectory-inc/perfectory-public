"""토지이용계획 tables read by their cells: synthetic grids shaped like the ones notices print."""

from __future__ import annotations

import unittest
from types import SimpleNamespace

from document_text.area_table import (
    UNREADABLE,
    ZONES,
    captioned,
    compact,
    cut_short,
    in_reading_order,
    named,
    overprinted,
    read,
    says_the_whole,
    standing_tables,
    tables,
    upright,
    whole_complex,
)

HEAD = [["구 분", None, "면 적(㎡)", "구성비(%)", "비 고"]]
FLAT = HEAD + [
    ["합 계", None, "1,000.0", "100.0", ""],
    ["산업시설용지", None, "600.0", "60.0", ""],
    ["공공\n시설\n용지", "소계", "400.0", "40.0", "-"],
    [None, "도 로", "300.0", "30.0", "8% 이상"],
    [None, "주차장", "100.0", "10.0", "0.6% 이상"],
]


def shown(grid):
    table = read(grid)
    return table and [(row.parent, row.label, row.area_m2, row.ratio_pct) for row in table.rows]


class AreaTableTest(unittest.TestCase):
    def test_a_merged_cell_names_the_rows_under_it(self) -> None:
        self.assertEqual(
            shown(FLAT),
            [(None, "산업시설용지", 600.0, 60.0), (None, "공공시설용지", 400.0, 40.0), ("공공시설용지", "도로", 300.0, 30.0), ("공공시설용지", "주차장", 100.0, 10.0)],
        )

    def test_a_cell_drawn_around_its_group_gives_only_its_own_name(self) -> None:
        grid = FLAT[:3] + [["공공시설용지\n도 로\n주차장", None, "400.0", "40.0", ""], *FLAT[4:]]
        self.assertEqual(shown(grid), shown(FLAT))
        grid[3] = ["공공 소 계\n시설 도 로\n용지\n주차장", None, "400.0", "40.0", ""]
        self.assertEqual(shown(grid), shown(FLAT))
        grid[3] = ["중 계\n공공\n도 로\n시설용지\n주차장", None, "400.0", "40.0", ""]
        self.assertEqual(shown(grid), shown(FLAT))
        grid[3:] = [["도 로\n공공시설용지 주차장\n녹 지", None, "400.0", "40.0", ""], *FLAT[4:5], [None, "주차장", "60.0", "6.0", ""], [None, "녹 지", "40.0", "4.0", ""]]
        self.assertEqual([row[1] for row in shown(grid)], ["산업시설용지", "공공시설용지", "도로", "주차장", "녹지"])

    def test_a_cell_around_its_first_row_and_a_name_with_the_word_of_a_sum(self) -> None:
        grid = FLAT[:3] + [["공공시설\n도 로", None, "400.0", "40.0", ""], FLAT[4], [None, "오수중계\n펌프장", "100.0", "10.0", ""]]
        self.assertEqual([row[1] for row in shown(grid)], ["산업시설용지", "공공시설", "도로", "오수중계펌프장"])
        grid = FLAT[:3] + [["공원\n녹지", None, "400.0", "40.0", ""], [None, "녹 지", "300.0", "30.0", ""], [None, "소계\n공원", "100.0", "10.0", ""]]
        self.assertEqual([row[1] for row in shown(grid)], ["산업시설용지", "공원녹지", "녹지", "공원"])

    def test_a_cell_around_groups_that_are_around_their_rows(self) -> None:
        grid = [
            ["구 분", None, None, "면 적(㎡)", "구성비(%)"],
            ["합 계", None, None, "1,000.0", "100.0"],
            ["소 계\n소 계\n산업\n시설 공장용지\n용지\n창고\n단지\n내\n녹지용지", None, None, "900.0", "90.0"],
            [None, "소 계\n산업\n시설 공장용지\n용지\n창고", None, "600.0", "60.0"],
            [None, None, "공장용지", "500.0", "50.0"],
            [None, None, "창고", "100.0", "10.0"],
            [None, "녹지용지", None, "300.0", "30.0"],
            ["진입도로", None, None, "100.0", "10.0"],
        ]
        self.assertEqual([row[1] for row in shown(grid)], ["단지내", "산업시설용지", "공장용지", "창고", "녹지용지", "진입도로"])

    def test_a_row_out_of_place_or_misread_leaves_the_table_unread(self) -> None:
        self.assertIsNone(read(FLAT[:-1]))
        self.assertIsNone(read(FLAT[:-1] + [[None, "주차장", "101.0", "10.0", ""]]))
        self.assertIsNone(read(FLAT[:-1] + [[None, None, "100.0", "10.0", ""]]))

    def test_the_changed_column_is_read_and_not_the_prior_one(self) -> None:
        grid = [
            ["구 분", "면적(㎡)", None, None, "구성비(%)"],
            [None, "기 정", "증 감", "변 경", None],
            ["합 계", "1,100", "감) 100", "1,000", "100.0"],
            ["산업시설용지", "700", "감) 100", "600", "60.0"],
            ["공공시설용지", "400", "-", "400", "40.0"],
        ]
        self.assertEqual(shown(grid), [(None, "산업시설용지", 600.0, 60.0), (None, "공공시설용지", 400.0, 40.0)])

        self.assertEqual(read(grid).replaced, (1100.0,))

    def test_the_share_is_the_new_plans_even_when_the_old_ones_lies_nearer(self) -> None:
        grid = [
            ["구 분", "면적(㎡)", None, "비율(%)", None],
            [None, "기정", "변경 후", "기정", "변경"],
            ["합 계", "1,000.0", "1,000.0", "100.0", "100.0"],
            ["산업시설용지", "998.9", "998.9", "99.9", "99.8"],
            ["주민센터", "1.1", "1.1", "0.1", "0.2"],
        ]
        self.assertEqual([row[3] for row in shown(grid)], [99.8, 0.2])

    def test_the_new_plan_is_read_when_it_is_the_smaller_one(self) -> None:
        for before, after in (("기\0\0정", "변\0\0경"), ("최종\n승인시", "금회")):
            grid = [["구분", before, after], ["합\0계", "1,100", "1,000"], ["산업시설용지", "700", "600"], ["공공시설용지", "400", "400"]]
            self.assertEqual((read(grid).total, read(grid).replaced), (1000.0, (1100.0,)))

    def test_a_group_the_sums_make_against_its_printed_share_is_not_read(self) -> None:
        grid = [*FLAT[:3], ["공공시설용지", None, "250.0", "40.0", ""], [None, "도로", "150.0", "15.0", ""], [None, "주차장", "100.0", "10.0", ""]]
        grid.append([None, "녹지", "150.0", "15.0", ""])
        self.assertIsNone(read(grid))
        grid[3][3] = "25.0"
        self.assertEqual(shown(grid)[-1][:2], (None, "녹지"))

    def test_a_misprinted_new_plan_does_not_leave_the_old_one_to_be_read(self) -> None:
        grid = [
            ["구 분", "면적(㎡)", None, "구성비(%)", None],
            [None, "최종 승인시", "금회", "최종 승인시", "금회"],
            ["합 계", "1,000", "1,000", "100.0", "100.0"],
            ["산업시설용지", "700", "600", "70.0", "60.0"],
            ["공공시설용지", "300", "40", "30.0", "40.0"],
        ]
        self.assertIsNone(read(grid))
        self.assertTrue(says_the_whole([(1, [grid])], 1000.0))
        self.assertFalse(says_the_whole([(1, [grid])], 1200.0))
        grid[4][2] = "400"
        self.assertEqual(shown(grid), [(None, "산업시설용지", 600.0, 60.0), (None, "공공시설용지", 400.0, 40.0)])

    def test_the_whole_and_not_one_of_its_parts(self) -> None:
        grid = [
            ["구 분", "계", "1공구", "2공구"],
            ["합 계", "1,000", "600", "400"],
            ["산업시설용지", "700", "500", "200"],
            ["공공시설용지", "300", "100", "200"],
        ]
        self.assertEqual(shown(grid), [(None, "산업시설용지", 700.0, None), (None, "공공시설용지", 300.0, None)])

    def test_the_whole_may_be_called_otherwise_and_a_road_outside_it_is_not_counted(self) -> None:
        grid = HEAD + [["조성면적", *FLAT[1][1:]], *FLAT[2:], ["진 입 도 로", None, "70.0", "-", "B=15m"]]
        self.assertEqual(shown(grid), shown(FLAT))

    def test_zones_side_by_side_or_with_their_total_last_are_read_as_zones_only(self) -> None:
        want = [(None, "산업시설구역", 600.0), (None, "공공시설구역", 400.0)]
        beside = [["구분", None, "총면적", "산업시설구역", "공공시설구역"], ["면적", "기정", "900\n(100.0)", "500\n(55.6)", "400\n(44.4)"]]
        beside += [[None, "변경", "1,000\n(100.0)", "600\n(60.0)", "400\n(40.0)"]]
        last = [["구분", "면적", "구성비"], ["산업시설구역", "600", "60.0"], ["공공시설구역", "400", "40.0"], ["합계", "1,000", "100.0"]]
        for grid in (beside, last):
            table = read(upright(grid), ZONES)
            self.assertEqual([(row.parent, row.label, row.area_m2) for row in table.rows], want)
            self.assertIsNone(read(upright(grid)))

    def test_what_is_a_whole_of_its_own_under_the_table_is_not_counted(self) -> None:
        for outside in (["진입도로", None, "50.0", "100.0", ""], ["구역밖\n준용사업", "도로", "50.0", "-", ""]):
            self.assertEqual(shown(FLAT + [outside]), shown(FLAT))

    def test_a_second_plan_under_the_first_in_one_grid_does_not_leave_the_old_one_to_be_read(self) -> None:
        new = [["합 계", None, "1,010.0", "100.0", ""], ["산업시설용지", None, "610.0", "60.4", ""], *FLAT[3:]]
        self.assertNotEqual(getattr(read(FLAT + new), "total", None), 1000.0)

    def test_the_rows_of_a_nameless_group_inside_another_stand_in_that_one(self) -> None:
        grid = FLAT[:3] + [
            ["공공시설용지\n도로\n소계\n공원\n녹지", None, None, "400.0", "40.0"],
            [None, "도로", None, "300.0", "30.0"],
            [None, "소계\n공원\n녹지", None, "100.0", "10.0"],
            [None, None, "공원", "60.0", "6.0"],
            [None, None, "녹지", "40.0", "4.0"],
        ]
        grid[:3] = [[row[0], None, *row[1:4]] for row in grid[:3]]
        self.assertEqual(shown(grid)[2:], [("공공시설용지", "도로", 300.0, 30.0), ("공공시설용지", "공원", 60.0, 6.0), ("공공시설용지", "녹지", 40.0, 4.0)])

    def test_a_printed_share_that_disagrees_is_left_out_and_the_areas_stay(self) -> None:
        grid = FLAT[:-1] + [[None, "주차장", "100.0", "19.0", ""]]
        self.assertEqual({row[3] for row in shown(grid)}, {None})

    def test_a_row_beside_a_finished_group_is_not_put_under_it(self) -> None:
        grid = [
            ["구분", None, "면적"],
            ["합계", None, "1,000"],
            ["지원시설용지", None, "600"],
            [None, "주유소", "600"],
            ["", "공공시설용지", "400"],
        ]
        self.assertEqual([row[:2] for row in shown(grid)], [(None, "지원시설용지"), ("지원시설용지", "주유소"), (None, "공공시설용지")])

    def test_a_list_without_steps_is_put_under_the_rows_it_adds_up_to(self) -> None:
        grid = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "600"], ["공공시설용지", "400"], ["도로", "300"], ["주차장", "100"]]
        self.assertEqual([row[:2] for row in shown(grid)], [(None, "산업시설용지"), (None, "공공시설용지"), ("공공시설용지", "도로"), ("공공시설용지", "주차장")])

    def test_a_cell_of_several_rows_is_taken_apart(self) -> None:
        grid = FLAT[:3] + [["공공시설용지", None, "400.0", "40.0", ""], [None, "도 로\n주차장\n(지하주차장)", "300.0\n100.0\n(20.0)", "30.0\n10.0\n(2.0)", ""]]
        self.assertEqual(shown(grid), shown(FLAT))

    def test_the_rows_of_a_group_whose_name_is_not_printed_stand_by_themselves(self) -> None:
        grid = [*FLAT[:3], [None, "소계", "400.0", "40.0", ""], *FLAT[4:]]
        self.assertEqual([row[:2] for row in shown(grid)], [(None, "산업시설용지"), (None, "도로"), (None, "주차장")])

    def test_the_second_table_of_one_grid_is_read_by_its_own_total(self) -> None:
        zones = [["구 분", None, "면 적(㎡)", "구성비(%)", ""], ["합 계", None, "1,000.0", "100.0", ""], ["공업지역", None, "1,000.0", "100.0", ""]]
        self.assertEqual(shown(zones + FLAT), shown(FLAT))

    def test_bullets_and_marks_of_notes_are_not_the_name_or_the_figure(self) -> None:
        grid = [*FLAT[:2], ["①산업시설용지", None, "600.01)", "60.0", ""], ["▹공공시설용지주차장도로", None, "400.0", "40.0", ""]]
        grid += [[None, "- 도 로1)", "300.0", "30.0", ""], [None, "• 주차장∎", "100.0", "10.0", ""]]
        grid += [[None, "저류지", "50.0", "-", "주차장과 중복 결정"]]
        self.assertEqual(shown([*grid[:3], ["▹공공시설용지\n주차장도로", *grid[3][1:]], *grid[4:]]), shown(FLAT))
        self.assertIsNone(read(grid))  # nothing tells the group's name from its rows'

    def test_a_label_whose_letters_cannot_be_told_apart_leaves_the_table_unread(self) -> None:
        self.assertIsNone(read(FLAT[:-1] + [[None, UNREADABLE, "100.0", "10.0", ""]]))

        def letter(text, x, top=10.0):
            return {"text": text, "x0": x, "x1": x + 10, "width": 10, "top": top, "bottom": top + 10, "height": 10}

        plain = [letter("도", 0), letter("로", 10), letter("도", 0, 22), letter("로", 10, 22)]
        self.assertEqual(overprinted(SimpleNamespace(chars=plain)), [])
        self.assertEqual(overprinted(SimpleNamespace(chars=[*plain, letter("공", 13)])), [(13, 10.0)])
        self.assertFalse(cut_short(SimpleNamespace(chars=plain), SimpleNamespace(bbox=(-1, 0, 99, 99))))
        self.assertTrue(cut_short(SimpleNamespace(chars=plain), SimpleNamespace(bbox=(9, 0, 99, 99))))

    def test_an_industry_or_zoning_table_is_not_read(self) -> None:
        self.assertIsNone(read([["업 종", "면적", "비율"], ["합계", "1,000", "100.0"], ["산업용지", "600", "60.0"], ["복합용지", "400", "40.0"]]))
        self.assertIsNone(read([["구분", "면적", "비율"], ["합계", "1,000", "100.0"], ["공업지역", "600", "60.0"], ["녹지지역", "400", "40.0"]]))

    def test_a_table_goes_on_over_the_page(self) -> None:
        self.assertEqual([(page, table.total) for page, _, table in tables([(3, [FLAT[:4]]), (4, [HEAD + FLAT[4:]])])], [(3, 1000.0)])

    def test_a_group_whose_name_is_on_the_next_page_keeps_its_own_subtotal(self) -> None:
        for before in (["소계", None, "400.0", "40.0", "-"], [None, "소계", "400.0", "40.0", "-"]):
            first = [*FLAT[:3], before, FLAT[4]]
            after = [["구 분", None, "면 적(㎡)", "구성비(%)", "비 고"], ["공공\n시설\n용지", "주차장", "60.0", "6.0", ""], [None, "녹 지", "40.0", "4.0", ""]]
            ((_, _, table),) = tables([(1, [first]), (2, [after])])
            self.assertEqual(
                [(row.parent, row.label, row.area_m2) for row in table.rows],
                [(None, "산업시설용지", 600.0), (None, "공공시설용지", 400.0), ("공공시설용지", "도로", 300.0), ("공공시설용지", "주차장", 60.0), ("공공시설용지", "녹지", 40.0)],
            )

    def test_a_label_cut_by_the_page_is_joined_or_the_table_is_unread(self) -> None:
        cut = [*FLAT[:4], [None, "도로 및", "300.0", "30.0", ""]]
        self.assertIsNone(read([*cut, FLAT[5]]))
        self.assertEqual(shown([*cut, HEAD[0], [None, "광장", None, "", ""], FLAT[5]])[2][1], "도로및광장")

    def test_only_the_table_of_the_official_area_is_the_complexes(self) -> None:
        part = [["구분", "면적"], ["계", "500"], ["산업시설용지", "300"], ["공공시설용지", "200"]]
        found = tables([(1, [part]), (2, [FLAT]), (9, [FLAT[:3] + [["공공시설용지", None, "400.0", "40.0", ""]]])])
        self.assertEqual(len(found), 3)
        found = [(page, table) for page, _, table in found]
        page, table = whole_complex(found, 1000.0)
        self.assertEqual((page, len(table.rows)), (2, 4))
        self.assertIsNone(whole_complex(found, 1200.0))

    def test_of_two_plans_of_one_size_the_later_table_stands_even_when_it_is_shorter(self) -> None:
        later = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "700"], ["공공시설용지", "300"]]
        for pages in ([(1, [FLAT, later])], [(1, [FLAT]), (2, [later])]):
            stand, fallen = standing_tables([pages])
            self.assertEqual([table.rows[0].area_m2 for _, table in stand], [700.0])
            self.assertEqual(len(fallen), 1)
        later[-1][1] = "30"  # it does not add up: neither stands
        self.assertEqual([len(tables) for tables in standing_tables([[(1, [FLAT, later])]])], [0, 1])

    def test_the_same_plan_said_again_or_the_old_one_beside_the_new_contradicts_nothing(self) -> None:
        shorter = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "600"], ["공공시설용지", "400"]]
        both = [["구분", "기정", "변경"], ["합계", "1,000", "1,000"], ["산업시설용지", "700", "600"], ["공공시설용지", "300", "400"]]
        first_row = [*FLAT[:3], ["공공시설용지", "도로", "300.0", "30.0", ""], *FLAT[5:]]  # the group's name beside its first row
        part = [["구분", "면적"], ["합계", "500"], ["산업시설용지", "300"], ["공공시설용지", "200"]]
        self.assertEqual(standing_tables([[(1, [FLAT, shorter, both, first_row, part, captioned(both, ["기정"])])]])[1], [])

    def test_the_caption_says_which_plan_a_table_is(self) -> None:
        for lines in (["○기정"], ["토지이용계획(변경)", "가.변경전"], ["나.지목별현황"], ["7.사업시행지역의토지이용현황(변경없음)"]):
            self.assertIsNone(read(captioned(FLAT, lines)), lines)
        for lines in (["8.관리처분에관한계획서(변경)", "가.토지"], ["가.용도별공급계획"], ["가.용도별분양계획"]):
            self.assertIsNone(read(captioned(FLAT, lines)), lines)
        self.assertTrue(says_the_whole([(1, [captioned(FLAT, ["○기정"])])], 1000.0))
        self.assertFalse(says_the_whole([(1, [captioned(FLAT, ["나.지목별현황"])])], 1000.0))
        for lines in ([], ["○기정", "○변경"], ["변경전·후비교"], ["기정및변경"], ["나.업종배치계획", "토지이용계획"], ["주변토지이용현황,도로망을고려"]):
            self.assertIs(captioned(FLAT, lines), FLAT)

    def test_two_pages_side_by_side_are_read_one_after_the_other(self) -> None:
        def table(*bbox):
            return SimpleNamespace(bbox=bbox)

        left_top, left_end, right_top = table(0, 0, 40, 10), table(5, 80, 45, 90), table(60, 0, 99, 10)
        self.assertEqual(in_reading_order([left_top, right_top, left_end]), [left_top, left_end, right_top])
        whole = table(0, 20, 99, 30)
        self.assertEqual(in_reading_order([left_top, right_top, whole, left_end]), [left_top, right_top, whole, left_end])

    def test_a_group_with_an_open_side_is_named_by_what_is_printed_beside_all_its_rows(self) -> None:
        def row(top, *cells):
            return SimpleNamespace(bbox=(0, top, 90, top + 10), cells=[cell and (cell[0], top, cell[1], top + 10) for cell in cells])

        wide, open_side = ((0, 60), None, (60, 90)), (None, (30, 60), (60, 90))
        rows = [row(0, *wide), row(10, *wide), row(20, *open_side), row(30, *open_side), row(40, *open_side), row(50, *wide), row(60, None, None, (60, 90))]
        cells = [["합계", None, "1,000"], ["산업시설용지", None, "500"], [None, "소 계", "400"], [None, "도로", "300"], [None, "공원", "100"], ["녹지용지", None, "100"], [None, None, "-"]]
        letters = [{"object_type": "char", "text": word, "x0": 5, "x1": 25, "top": top, "bottom": top + 8} for word, top in (("복합용지", 61), ("산업", 11), ("공공", 21), ("시설", 36), ("용지", 41), ("녹지", 51))]
        page = SimpleNamespace(filter=lambda keep: SimpleNamespace(extract_text=lambda: "\n".join(char["text"] for char in letters if keep(char))))

        def grid(ruled):
            table = SimpleNamespace(bbox=(0, 0, 90, 70), rows=rows, cells=[c for r in rows for c in r.cells if c] + ruled, extract=lambda: [list(r) for r in cells])
            return named(page, table, [])

        self.assertEqual(
            shown(grid([])),
            [(None, "산업시설용지", 500.0, None), (None, "공공시설용지", 400.0, None), ("공공시설용지", "도로", 300.0, None), ("공공시설용지", "공원", 100.0, None), (None, "녹지용지", 100.0, None)],
        )
        self.assertEqual(grid([(0, 0, 30, 70)]), grid([]))
        self.assertEqual(grid([]).pop()[0], "복합용지")
        self.assertEqual(grid([(0, 20, 30, 50)])[:-1], cells[:-1])  # a ruled label is the group's, wherever its words stand

    def test_a_table_of_land_categories_or_of_lots_to_sell_is_not_read(self) -> None:
        self.assertIsNone(read([["구분", "면적"], ["합계", "1,000"], ["답", "600"], ["공장용지", "400"]]))
        self.assertIsNone(read([["구분", "면적", "공급방법"], ["합계", "1,000", ""], ["산업시설용지", "600", "추첨"], ["지원시설용지", "400", "입찰"]]))
        self.assertIsNone(read([["구분", "면적"], ["합계", "1,000"], ["유상공급용지", "600"], ["무상공급용지", "400"]]))

    def test_a_name_with_a_code_read_into_it_is_not_read(self) -> None:
        self.assertIsNone(read([["구분", "면적"], ["합계", "1,000"], ["전자부품,음향및(26)통신장비제조업", "600"], ["공공시설용지", "400"]]))

    def test_the_dots_of_a_label_are_one_dot(self) -> None:
        self.assertEqual({compact(f"지원{dot}부대") for dot in "·․･ㆍ‧"}, {"지원·부대"})


if __name__ == "__main__":
    unittest.main()
