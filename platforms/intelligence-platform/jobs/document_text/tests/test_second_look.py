"""What is made of the second reader's answer. Every name is made up; the model itself is asked in the image's own check."""

import unittest
from unittest import mock

from document_text import second_look


def found(text, *words, of=second_look.names_someone):
    """What `of` says of a text whose model finds `words`."""
    with mock.patch.object(second_look, "_reader", return_value=lambda _: list(words)):
        return of(text)


def listed(text, *words):
    return found(text, *((word, 0.99) for word in words), of=second_look.lists_people)


class SecondLookTest(unittest.TestCase):
    def test_a_page_with_a_name_it_is_sure_of_is_closed(self):
        self.assertTrue(found("101호 홍길동 45.20 12,000,000", ("홍길동", 0.98)))
        self.assertTrue(found("101호 NGUYEN VAN AN 45.20", ("NGUYEN VAN AN", 0.8)))
        self.assertFalse(found("본건은 석우리 인근에 위치함.", ("석우", 0.4)))
        self.assertFalse(found("본건은 석우리 인근에 위치함."))
        # One letter, a number or a mark is no name.
        self.assertFalse(found("가 1 -", ("가", 0.99), ("1 -", 0.99)))

    def test_who_signs_by_their_office_is_not_a_tenant(self):
        for text in ("감정평가사 홍 길 동 (인)", "감정평가사: 홍길동", "홍길동 감정평가사"):
            self.assertFalse(found(text, ("홍길동", 0.99)), text)
        self.assertTrue(found("감정평가사 임꺽정, 101호 홍길동", ("홍길동", 0.99)))
        self.assertFalse(found("감정평가사\n홍 길 동", ("홍 길 동", 0.99)))
        self.assertTrue(found("101호 임꺽정\n감정평가사 홍길동", ("임꺽정", 0.99), ("홍길동", 0.99)))
        self.assertFalse(found("감정평가사\n\n홍 길 동 (인)", ("홍 길 동", 0.99)))
        # An office at the end of one line is not of the name that starts the next, nor of the same name elsewhere.
        self.assertTrue(found("홍길동 감정평가사\n임꺽정 101호", ("홍길동", 0.99), ("임꺽정", 0.99)))
        self.assertTrue(found("감정평가사 홍길동\n101호 홍길동", ("홍길동", 0.99)))
        self.assertTrue(found("감정평가사 홍길\n동", ("홍길\n동", 0.99)))
        # The head of a shop is a person of it, and what the shop does is no office.
        self.assertTrue(found("101호 홍길동 법무사", ("홍길동", 0.99)))
        self.assertTrue(found("대표자 홍길동", ("홍길동", 0.99)))

    def test_a_notice_that_lists_people_is_closed(self):
        self.assertTrue(listed("연번 성명 금액\n1 홍길동 1,000\n2 임꺽정 2,000", "홍길동", "임꺽정"))
        self.assertTrue(listed("연번 성명 금액\n1 홍 길 동 1,000\n2 임꺽정 2,000", "홍 길 동", "임꺽정"))
        with mock.patch.object(second_look, "_reader", return_value=lambda _: [("홍길동", 0.99), ("임꺽정", 0.99)]):
            self.assertFalse(second_look.lists_people("1 홍길동\n2 임꺽정", 3))
        # The mayor's name, and places, companies and one word read twice are no list.
        self.assertFalse(listed("합성시장 홍길동", "홍길동"))
        self.assertFalse(listed("합성시 모의군 고시 (주)가상건설 홍길동", "합성시", "모의군", "가상건설", "홍길동"))
        self.assertFalse(listed("신가상 신가상장동력", "신가상", "신가상장동력"))
        # Nor are the heads of the companies that develop it.
        heads = "회사명 대 표 자\n가상 홍길동\n모의 임꺽정"
        self.assertFalse(listed(heads, "홍길동", "임꺽정"))
        self.assertTrue(listed("대표전화 02-0000-0000\n가상 홍길동\n모의 임꺽정", "홍길동", "임꺽정"))
        for head in ("대표소유자", "공유자 대표 성명", "공유자 대표자", "대표 연락처", "회사 대표전화 02-0000-0000", "상호 대표번호"):
            self.assertTrue(listed(head + "\n가상 홍길동\n모의 임꺽정", "홍길동", "임꺽정"), head)
        # Others may be listed under them, or before.
        others = "연번 성 명 금액\n1 성춘향 1,000\n2 이몽룡 2,000"
        for text in (heads + "\n" + others, others + "\n" + heads):
            self.assertTrue(listed(text, "홍길동", "임꺽정", "성춘향", "이몽룡"), text)

    def test_a_page_without_a_word_is_not_asked_of(self):
        with mock.patch.object(second_look, "_reader", side_effect=AssertionError):
            self.assertFalse(second_look.names_someone(" \n"))

    def test_the_pieces_of_a_name_are_one_word(self):
        text = "101호 홍길동 45.20 임꺽정"
        pieces = [((0, 0), 0.9), ((0, 4), 0.0), ((5, 6), 0.9), ((6, 8), 0.5), ((9, 14), 0.01), ((15, 18), 0.3), ((0, 0), 0.9)]
        self.assertEqual(second_look.words(text, pieces), [("홍길동", 0.9), ("임꺽정", 0.3)])
        self.assertEqual(second_look.words("홍길동\n임꺽정", [((0, 3), 0.9), ((4, 7), 0.8)]), [("홍길동", 0.9), ("임꺽정", 0.8)])
        # The end of one stretch and the start of the next are not one.
        self.assertEqual(second_look.words(text, [((5, 6), 0.9), ((0, 0), 0.0), ((15, 18), 0.9)]), [("홍", 0.9), ("임꺽정", 0.9)])


if __name__ == "__main__":
    unittest.main()
