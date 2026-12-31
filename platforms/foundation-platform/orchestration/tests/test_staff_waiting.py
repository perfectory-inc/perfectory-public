"""What has waited for staff a day is told once each weekday morning (staff_waiting.py)."""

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
    from foundation_dagster import staff_waiting

PLATFORM = json.loads((pathlib.Path(__file__).resolve().parents[2] / "config" / "aws-platform.contract.json").read_text("utf-8"))
SEOUL = datetime.timezone(datetime.timedelta(hours=9))
FRIDAY = datetime.datetime(2099, 1, 2, 9, 0, tzinfo=SEOUL)


def before(**ago):
    return FRIDAY - datetime.timedelta(**ago)


@unittest.skipIf(freeze_time is None, "dagster is not installed")
class StaffWaiting(unittest.TestCase):
    def setUp(self):
        self.sent, self.asked = [], 0
        self.rows = [("claim", 3, before(hours=50)), ("inquiry", 1, before(hours=25)), ("document", 4, before(hours=23)),
                     ("deal_request", 9, before(days=30)), ("lineage", 0, None)]
        patcher = mock.patch.object(staff_waiting.alerts, "publish", self.sent.append)
        patcher.start()
        self.addCleanup(patcher.stop)

    def tick(self, at, cursor=None):
        def ask():
            self.asked += 1
            return self.rows

        [sensor] = staff_waiting.definitions(PLATFORM, ask).sensors
        context = build_sensor_context(cursor=cursor)
        with freeze_time(at.astimezone(datetime.UTC)):
            sensor(context)
        return context.cursor

    def test_the_lists_a_day_late_are_one_message_the_longest_first_and_a_deal_request_is_none(self):
        self.tick(FRIDAY)
        [message] = self.sent
        self.assertEqual(message["content"]["description"],
                         "회원·인증 3건, 가장 오래된 것 3일째\n문의함 1건, 가장 오래된 것 2일째")

    def test_it_is_asked_once_a_weekday_and_not_before_the_hour(self):
        self.assertIsNone(self.tick(FRIDAY - datetime.timedelta(minutes=5)))
        cursor = self.tick(FRIDAY)
        self.assertEqual((cursor, self.asked), ("2099-01-02", 1))
        self.tick(FRIDAY + datetime.timedelta(hours=3), cursor)
        self.tick(FRIDAY + datetime.timedelta(days=1), cursor)
        self.assertEqual((self.asked, len(self.sent)), (1, 1), "neither again that day nor on a Saturday")
        self.tick(FRIDAY + datetime.timedelta(days=3), cursor)
        self.assertEqual((self.asked, len(self.sent)), (2, 2), "on Monday again, while it waits")

    def test_nothing_late_sends_nothing(self):
        self.rows = [("claim", 1, before(hours=24)), ("lineage", 0, None)]
        self.assertEqual(self.tick(FRIDAY), "2099-01-02")
        self.assertEqual(self.sent, [])

    def test_a_question_that_failed_is_asked_again(self):
        self.rows = [("claim", "not a count")]
        with self.assertRaises(ValueError):
            self.tick(FRIDAY)
        self.assertEqual(self.sent, [])

    def test_the_mails_are_told_by_id_and_time_and_the_object_ses_wrote_is_none(self):
        at = before(hours=1)
        s3 = mock.Mock()
        s3.get_paginator.return_value.paginate.return_value = [
            {"Contents": [{"Key": "inbound/abc-1", "LastModified": at},
                          {"Key": "inbound/AMAZON_SES_SETUP_NOTIFICATION", "LastModified": at}]}, {}]
        self.assertEqual(staff_waiting.mails({"bucket": "b", "prefix": "inbound/"}, s3), [{"id": "abc-1", "at": at.isoformat()}])


if __name__ == "__main__":
    unittest.main()
