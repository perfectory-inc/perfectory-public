"""What a page is known for by its title, over titles made up for this."""

import unittest

from document_text.page_kind import APPRAISER, NOTICE, kinds

GOES_ON = "제5조 매수인은 잔금을 기한 안에 내야 한다."
REGISTER = "등기사항전부증명서(현재 유효사항)\n[토지] 가상시 가상동 1"


class KindsTest(unittest.TestCase):
    def test_a_title_says_what_a_page_is(self):
        for text, kind in (
            ("감 정 평 가 서", APPRAISER),
            ("감정평가액의 산출근거 및 결정의견\n1. 임대관계", APPRAISER),
            ("토지 감정평가요항표", APPRAISER),
            ("위 치 도", APPRAISER),
            ("사 진 용 지", APPRAISER),
            ("신탁부동산 공매공고", NOTICE),
            ("입찰참가자 준수규칙", NOTICE),
            ("부동산 매매계약서\n매수인 (인)", NOTICE),
            (REGISTER, None),
            ("【 갑 구 】 순위번호 등기목적 공매공고", None),
            ("임 대 차 계 약 서", None),
            ("전입세대확인서(동거인포함)", None),
            ("위탁운영 등 동의서\n공매로 받은 부동산에 대하여 동의합니다.", None),
            ("본건은 도로에 접함.", None),
            ("", None),
        ):
            self.assertEqual(kinds([text]), [kind], text)

    def test_a_notice_goes_on_up_to_another_paper_or_a_scan(self):
        self.assertEqual(kinds(["매각공고", GOES_ON, REGISTER, GOES_ON]), [NOTICE, NOTICE, None, None])
        self.assertEqual(kinds(["매매계약서", "이 행 각 서\n매수인은", GOES_ON]), [NOTICE, None, None])
        self.assertEqual(kinds(["매각공고", "", GOES_ON]), [NOTICE, None, None])
        # A title further down is only spoken of.
        self.assertEqual(kinds(["공매공고", "매수인은 등기사항전부증명서를 떼어 권리관계를 스스로 확인하여야 합니다."]), [NOTICE, NOTICE])

    def test_an_opinion_does_not_vouch_for_the_page_after_it(self):
        self.assertEqual(kinds(["감정평가액의 산출근거 및 결정의견", GOES_ON]), [APPRAISER, None])

    def test_a_contract_someone_signed_is_no_form(self):
        title = "부동산 매매계약서\n"
        for signed in ("매수인 홍길동 (인)", "성 명 : 홍 길 동 (서명)", "대리인: 임꺽정 인"):
            self.assertEqual(kinds([title + signed]), [None], signed)
        for blank in ("매수인          (인)", "신청인 : 법인명 (서명)", "위임인 또는 대리인 (서명)"):
            self.assertEqual(kinds([title + blank]), [NOTICE], blank)


if __name__ == "__main__":
    unittest.main()
