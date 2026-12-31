"""What has waited for staff too long, told to the channel once each weekday morning.

Each database schema says what waits in its own lists by a function (`QUESTIONS`): the console's lists and the counts on
its menu read the same, so no two say different numbers. The mails of the inbox are in S3 alone, so the member schema's
function takes each mail's id and time and leaves out those staff finished.

A sensor and not a schedule: a schedule starts a run, which is an ECS task, and one that failed is asked again the next
day. This starts none, asks once a day, and a tick that failed is asked again at the next, which the alarm of failing
sensors counts (contract alarms.sensor_ticks_failing).

A message carries each list's name, how many and how long (alerts.py, the topic's rule), never who or what waits.
"""

import datetime
import json
import re
import zoneinfo

from dagster import DefaultSensorStatus, Definitions, SkipReason, sensor
# Dagster's own clock: what its tests freeze.
from dagster._time import get_current_datetime

from foundation_dagster import alerts, collect_lane, operator_requests

PROMISES = collect_lane.PLATFORM_ROOT / "config" / "promises.contract.json"
# How soon a tick that failed is asked again.
INTERVAL_SECONDS = 300

# Each list by the console's own word for it (consoles/dawneer/web/src/lib/routes.ts).
NAMES = {
    "listing_review": "매물 검토",
    "listing_report": "매물 신고",
    "claim": "회원·인증",
    "conversation_report": "대화 신고",
    "document": "서류",
    "inquiry": "문의함",
    "lineage": "필지 계보 검토",
}
QUESTIONS = (("SELECT queue, waiting, since FROM listing.staff_waiting_counts()", False),
             ("SELECT queue, waiting, since FROM member.staff_waiting_counts(%s::jsonb)", True),
             ("SELECT queue, waiting, since FROM staff.lineage_waiting_counts()", False))
# An id Amazon SES gives a mail; the object it writes to a new rule's prefix has none (the member API's is_mail).
MAIL = re.compile(r"[A-Za-z0-9-]{1,128}")


def mails(inbox, s3):
    """Each mail kept: its id and when it came."""
    pages = s3.get_paginator("list_objects_v2").paginate(Bucket=inbox["bucket"], Prefix=inbox["prefix"])
    found = ((entry["Key"].removeprefix(inbox["prefix"]), entry["LastModified"])
             for page in pages for entry in page.get("Contents", []))
    return [{"id": mail, "at": at.isoformat()} for mail, at in found if MAIL.fullmatch(mail)]


def asked(inbox, s3, connect=operator_requests.connect):
    """(list, how many wait, since when the oldest does) of every list."""
    received = json.dumps(mails(inbox, s3))
    connection = connect()
    try:
        with connection.cursor() as cursor:
            rows = []
            for question, takes_mails in QUESTIONS:
                cursor.execute(question, (received,) if takes_mails else None)
                rows.extend(cursor.fetchall())
            return rows
    finally:
        connection.close()


def late(rows, promised, now):
    """A line for each list whose oldest has waited longer than promised, the longest first."""
    limit = datetime.timedelta(hours=promised["within_hours"])
    over = sorted((since, queue, waiting) for queue, waiting, since in rows
                  if queue not in promised["only_counted"] and since is not None and now - since > limit)
    return [f"{NAMES[queue]} {waiting}건, 가장 오래된 것 {(now - since).days + 1}일째" for since, queue, waiting in over]


def definitions(platform, ask=None):
    """The sensor; `ask` is the tests'."""
    promises = json.loads(PROMISES.read_text("utf-8"))
    promised, told = promises["staff"], promises["told"]
    zone = zoneinfo.ZoneInfo(told["timezone"])

    def every_list():
        import boto3

        return asked(platform["member_api"]["inquiry"], boto3.client("s3", region_name=platform["region"]))

    @sensor(name="staff_waiting", default_status=DefaultSensorStatus.RUNNING,
            minimum_interval_seconds=INTERVAL_SECONDS,
            description="One message each weekday morning names the lists of what members sent whose oldest entry staff left "
                        "longer than promised (config/promises.contract.json); none when no list is late.")
    def staff_waiting(context):
        now = get_current_datetime()
        here = now.astimezone(zone)
        today = here.date().isoformat()
        if here.weekday() > 4 or here.hour < told["weekdays_from_hour"] or context.cursor == today:
            return SkipReason(f"asked on weekdays from {told['weekdays_from_hour']}, last on {context.cursor}")
        lines = late((ask or every_list)(), promised, now)
        if lines:
            alerts.publish(alerts.notification(f":hourglass: 직원을 {promised['within_hours']}시간 넘게 기다리는 일이 있습니다", "\n".join(lines),
                                               ["직원"]))
        context.update_cursor(today)
        return SkipReason(f"{len(lines)} list(s) late")

    return Definitions(sensors=[staff_waiting])

