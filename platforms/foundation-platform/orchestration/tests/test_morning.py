"""One message each weekday morning says what nobody is woken for (morning.py)."""

import datetime
import json
import pathlib
import unittest
from unittest import mock

try:
    from dagster import build_sensor_context
    from dagster._core.test_utils import freeze_time
except ImportError:  # The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
    freeze_time = None

if freeze_time is not None:
    from foundation_dagster import morning

PLATFORM = json.loads((pathlib.Path(__file__).resolve().parents[2] / "config" / "aws-platform.contract.json").read_text("utf-8"))
SEOUL = datetime.timezone(datetime.timedelta(hours=9))
FRIDAY = datetime.datetime(2099, 1, 2, 9, 0, tzinfo=SEOUL)


def before(**ago):
    return FRIDAY - datetime.timedelta(**ago)


@unittest.skipIf(freeze_time is None, "dagster is not installed")
class TheMorningMessage(unittest.TestCase):
    def setUp(self):
        self.sent, self.asked = [], []
        self.parts = [("기다리는 일", ["회원·인증 3건"]), ("늦은 자료", []), ("서비스의 오류", ["공짱 웹: 오류 2줄"])]
        patcher = mock.patch.object(morning.alerts, "publish", self.sent.append)
        patcher.start()
        self.addCleanup(patcher.stop)

    def tick(self, at, cursor=None):
        def ask(since, now):
            self.asked.append(since)
            return self.parts

        [sensor] = morning.definitions(PLATFORM, ask).sensors
        context = build_sensor_context(cursor=cursor)
        with freeze_time(at.astimezone(datetime.UTC)):
            sensor(context)
        return context.cursor

    def test_the_parts_that_have_lines_are_one_message(self):
        self.tick(FRIDAY)
        [message] = self.sent
        self.assertEqual((message["content"]["title"], message["content"]["description"]),
                         (":sunrise: 아침 글 1월 2일", "*기다리는 일*\n회원·인증 3건\n\n*서비스의 오류*\n공짱 웹: 오류 2줄"))

    def test_it_is_asked_once_a_weekday_and_not_before_the_hour_and_covers_all_since_the_last(self):
        self.assertIsNone(self.tick(FRIDAY - datetime.timedelta(minutes=5)))
        cursor = self.tick(FRIDAY + datetime.timedelta(minutes=3))
        self.assertEqual((cursor, self.asked), ("2099-01-02", [before(days=1)]))
        self.tick(FRIDAY + datetime.timedelta(hours=3), cursor)
        self.tick(FRIDAY + datetime.timedelta(days=1), cursor)
        self.assertEqual(len(self.asked), 1, "neither again that day nor on a Saturday")
        self.tick(FRIDAY + datetime.timedelta(days=3), cursor)
        self.assertEqual(self.asked[1:], [FRIDAY], "on Monday the weekend's too")

    def test_nothing_to_tell_sends_nothing_but_on_a_monday(self):
        self.parts = [("기다리는 일", [])]
        self.assertEqual(self.tick(FRIDAY), "2099-01-02")
        self.assertEqual(self.sent, [])
        self.tick(FRIDAY + datetime.timedelta(days=3), "2099-01-02")
        self.assertEqual([message["content"]["description"] for message in self.sent], ["알릴 것이 없습니다."])

    def test_a_question_that_failed_is_asked_again(self):
        self.parts = None
        with self.assertRaises(TypeError):
            self.tick(FRIDAY)
        self.assertEqual(self.sent, [])

    def test_a_long_part_says_how_many_more(self):
        self.assertEqual(morning.written([("자료", [str(at) for at in range(12)])]).splitlines()[-2:], ["9", "그 밖 2건"])


@unittest.skipIf(freeze_time is None, "dagster is not installed")
class WhatItSays(unittest.TestCase):
    def test_data_that_failed_comes_before_data_that_is_late_and_what_is_paused_is_neither(self):
        connect = mock.MagicMock()
        connect.return_value.cursor.return_value.__enter__.return_value.fetchone.return_value = ({
            "sources": {"a": {"name": "가", "state": "late", "why": "늦은 까닭."}, "b": {"name": "나", "state": "paused", "why": ""}},
            "steps": [{"name": "다", "state": "failed", "why": "실패한 까닭."}]},)
        self.assertEqual(morning.late_data(connect), ["다: 실패. 실패한 까닭.", "가: 늦음. 늦은 까닭."])

    def test_an_alarm_of_the_morning_says_what_broke_how_often_it_rang_and_what_it_is_now(self):
        def rang(state):
            return {"HistoryItemType": "StateUpdate", "HistoryData": json.dumps({"newState": {"stateValue": state}})}

        words = "[morning] {}. 볼 곳: 그래프. 할 일: 봄."
        alarms = [{"AlarmName": "a", "StateValue": "OK", "AlarmDescription": words.format("메모리가 모자람")},
                  {"AlarmName": "b", "StateValue": "OK", "AlarmDescription": words.format("접속이 많음")},
                  {"AlarmName": "c", "StateValue": "ALARM", "AlarmDescription": words.format("서비스가 제 CPU 를 다 씀")},
                  {"AlarmName": "told at once", "StateValue": "ALARM", "AlarmDescription": "손님이 못 봄. 볼 곳: 기록. 할 일: 봄."},
                  {"AlarmName": "with no words", "StateValue": "ALARM"}]
        history = {"a": [rang("ALARM"), rang("OK"), rang("ALARM"), {"HistoryItemType": "ConfigurationUpdate"}], "b": [rang("OK")],
                   "c": [{"HistoryItemType": "AlarmContributorStateUpdate", "AlarmContributorAttributes": {"ServiceName": "synthetic"}}]}
        cloudwatch = mock.Mock()
        cloudwatch.get_paginator.side_effect = lambda asked: mock.Mock(paginate=lambda **of: [
            {"MetricAlarms": alarms} if asked == "describe_alarms" else {"AlarmHistoryItems": history[of["AlarmName"]]}])
        self.assertEqual(morning.rang("[morning] ", cloudwatch, before(days=1), FRIDAY),
                         ["메모리가 모자람: 2번 울림, 지금 정상", "서비스가 제 CPU 를 다 씀 (synthetic): 0번 울림, 지금 울리는 중"])

    def test_a_service_s_errors_are_counted_the_most_first(self):
        cloudwatch = mock.Mock()
        cloudwatch.get_metric_data.return_value = {"MetricDataResults": [
            {"Label": "staff", "Values": [1.0, 2.0]}, {"Label": "identity", "Values": []}, {"Label": "gongzzang", "Values": [9.0]}]}
        self.assertEqual(morning.errors("n", cloudwatch, before(days=1), FRIDAY), ["공짱 웹: 오류 9줄", "직원 서비스: 오류 3줄"])

    def test_what_ends_is_told_on_the_first_morning_at_or_after_each_of_its_days(self):
        friday, monday = FRIDAY.date(), FRIDAY.date() + datetime.timedelta(days=3)
        found = {"열쇠 a": monday + datetime.timedelta(days=29), "열쇠 b": monday + datetime.timedelta(days=31), "도메인 c": None}
        self.assertEqual(morning.ending(found, [60, 30, 7], friday, monday),
                         [f"열쇠 a: 29일 뒤({found['열쇠 a'].isoformat()}) 끝남", "도메인 c: 끝나는 날을 못 읽음"])

    def test_a_domain_s_day_is_its_registry_s_and_a_registry_that_does_not_answer_is_said(self):
        answers = {morning.REGISTRIES: {"services": [[["example"], ["https://registry.example/rdap/"]]]},
                   "https://registry.example/rdap/domain/synthetic.example": {"events": [{"eventAction": "expiration", "eventDate": "2099-05-01T00:00:00Z"}]},
                   "https://other.example/domain/synthetic.test": {"events": []}}
        unlisted = {"test": "https://other.example"}
        self.assertEqual(morning.expiry("synthetic.example", unlisted, answers.__getitem__), datetime.date(2099, 5, 1))
        for domain in ("synthetic.test", "synthetic.nowhere"):
            self.assertIsNone(morning.expiry(domain, unlisted, answers.__getitem__))

    def test_where_what_broke_ends_is_where_an_alarm_s_words_end_it(self):
        self.assertIn(f"${{var.broken}}{morning.LOOK}${{var.look}}", (pathlib.Path(__file__).resolve().parents[2] / "infra" / "alarm" / "main.tf").read_text("utf-8"))


if __name__ == "__main__":
    unittest.main()
