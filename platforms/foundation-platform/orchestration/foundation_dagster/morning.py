"""One message each weekday morning: what nobody is woken for and somebody has to see. In it, in this order: the data that
failed or is late, the alarms whose words say that the morning tells them (infra/alarm), the errors the services logged
since the last message, and the keys and domains that end soon. A day with none of them sends nothing but on Mondays, so a
Monday with no message means the way to the channel is broken.

A sensor and not a schedule: a schedule starts a run, which is an ECS task, and one that failed is asked again the next
day. This starts none, asks once a day, and a tick that failed is asked again at the next.

Names of lists, lanes, services and keys, counts and days alone (alerts.py, the topic's rule).
"""

import datetime
import json
import urllib.request
import zoneinfo

from dagster import DefaultSensorStatus, Definitions, SkipReason, sensor
# Dagster's own clock: what its tests freeze.
from dagster._time import get_current_datetime

from foundation_dagster import alerts, collect_lane, data_status, operator_requests

PROMISES = collect_lane.PLATFORM_ROOT / "config" / "promises.contract.json"
# Which registry answers for a name's last label (RFC 9224), asked without a login.
REGISTRIES = "https://data.iana.org/rdap/dns.json"
# How soon a tick that failed is asked again.
INTERVAL_SECONDS = 300
# Where what broke ends in an alarm's words (infra/alarm).
LOOK = ". 볼 곳: "
# The lines one part may take; what is over is counted.
MOST = 10
# The services whose ERROR lines are counted (infra/aws dagster.tf logged_errors), in the owner's words.
SERVICES = {"staff": "직원 서비스", "listing-api": "매물 서비스", "member-api": "회원 서비스", "data-api": "자료 서비스",
            "identity": "로그인 서버", "gongzzang": "공짱 웹"}


def late_data(connect=operator_requests.connect):
    """The sources and steps that failed or are late, as the console's data status says them."""
    document = data_status.read(connect)
    if document is None:
        return []
    found = [*document["sources"].values(), *document["steps"]]
    return [f"{each['name']}: {data_status.WORDS[each['state']]}. {each['why']}"
            for state in (data_status.FAILED, data_status.LATE) for each in found if each["state"] == state]


def rang(mark, cloudwatch, since, now):
    """A line for each alarm of the morning's that went into ALARM since, or still is in it: what broke, in its own words,
    and the services that crossed the limit of one that watches many."""
    alarms = [alarm for page in cloudwatch.get_paginator("describe_alarms").paginate(AlarmTypes=["MetricAlarm"])
              for alarm in page["MetricAlarms"] if alarm.get("AlarmDescription", "").startswith(mark)]
    lines = []
    for alarm in alarms:
        items = [item for page in cloudwatch.get_paginator("describe_alarm_history").paginate(
            AlarmName=alarm["AlarmName"], StartDate=since, EndDate=now) for item in page["AlarmHistoryItems"]]
        times = sum(item["HistoryItemType"] == "StateUpdate" and json.loads(item["HistoryData"])["newState"]["stateValue"] == "ALARM" for item in items)
        who = sorted({item["AlarmContributorAttributes"]["ServiceName"] for item in items if item["HistoryItemType"] == "AlarmContributorStateUpdate"})
        rings = alarm["StateValue"] == "ALARM"
        if times or rings:
            broken = alarm["AlarmDescription"].removeprefix(mark).split(LOOK)[0]
            lines.append(f"{broken}{f' ({', '.join(who)})' if who else ''}: {times}번 울림, 지금 {'울리는 중' if rings else '정상'}")
    return lines


def errors(namespace, cloudwatch, since, now):
    """A line for each service that logged an error since, the most first."""
    queries = [{"Id": f"s{at}", "Label": name, "MetricStat": {"Metric": {"Namespace": namespace, "MetricName": name},
                                                              "Period": 3600, "Stat": "Sum"}} for at, name in enumerate(SERVICES)]
    answer = cloudwatch.get_metric_data(MetricDataQueries=queries, StartTime=since, EndTime=now)["MetricDataResults"]
    counts = {result["Label"]: int(sum(result["Values"])) for result in answer}
    return [f"{SERVICES[name]}: 오류 {count}줄" for name, count in sorted(counts.items(), key=lambda each: -each[1]) if count]


def fetched(url):
    with urllib.request.urlopen(url, timeout=20) as answer:  # noqa: S310 (the registries' own https addresses)
        return json.load(answer)


def expiry(domain, unlisted, fetch=fetched):
    """The day a domain's registration ends, as its registry says; None when it could not be read. `unlisted`: {last
    label: address} of the registries the list leaves out."""
    try:
        last = domain.rsplit(".", 1)[-1]
        address = unlisted.get(last) or next(urls[0] for labels, urls in fetch(REGISTRIES)["services"] if last in labels)
        events = fetch(f"{address.rstrip('/')}/domain/{domain}")["events"]
        return datetime.date.fromisoformat(next(event["eventDate"] for event in events if event["eventAction"] == "expiration")[:10])
    except (OSError, ValueError, KeyError, StopIteration):
        return None


def ends(platform, unlisted, expiry=expiry):
    """{what ends: its day, None when nobody could say}."""
    found = {f"열쇠 {name}": datetime.date.fromisoformat(secret["ends"])
             for name, secret in platform["secrets"]["declared"].items() if "ends" in secret}
    found |= {f"도메인 {domain}": expiry(domain, unlisted) for domain in platform["ci"]["cloudflare"]["zones"]}
    return found


def ending(found, days_before, last, today):
    """A line for what ends in one of `days_before` days, on the first morning at or after that day; and for what nobody
    could say."""
    lines = []
    for what, day in sorted(found.items(), key=lambda each: (each[1] or datetime.date.max, each[0])):
        if day is None:
            lines.append(f"{what}: 끝나는 날을 못 읽음")
        elif any(last < day - datetime.timedelta(days=days) <= today for days in days_before):
            lines.append(f"{what}: {(day - today).days}일 뒤({day.isoformat()}) 끝남")
    return lines


def written(parts):
    """The message's text: each part that has lines, under its name."""
    text = []
    for title, lines in parts:
        if lines:
            more = [f"그 밖 {len(lines) - MOST}건"] if len(lines) > MOST else []
            text.append("\n".join([f"*{title}*", *lines[:MOST], *more]))
    return "\n\n".join(text)


def definitions(platform, ask=None):
    """The sensor; `ask` is the tests'."""
    promises = json.loads(PROMISES.read_text("utf-8"))
    told, ending_soon = promises["told"], promises["ends"]
    zone = zoneinfo.ZoneInfo(told["timezone"])

    def every_part(since, now):
        import boto3

        cloudwatch = boto3.client("cloudwatch", region_name=platform["region"])
        ends_soon = ending(ends(platform, ending_soon["registries"]), ending_soon["days_before"],
                           since.astimezone(zone).date(), now.astimezone(zone).date())
        return [("실패했거나 늦은 자료", late_data()),
                ("울린 경보", rang(told["mark"], cloudwatch, since, now)),
                ("서비스의 오류", errors(f"{platform['tags']['project']}/logged-errors", cloudwatch, since, now)),
                ("곧 끝나는 것", ends_soon)]

    @sensor(name="morning", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=INTERVAL_SECONDS,
            description="One message each weekday morning (config/promises.contract.json told): late data, the "
                        "alarms only the morning tells, the services' errors and what ends soon. Nothing to say sends "
                        "nothing, but on Mondays.")
    def morning(context):
        now = get_current_datetime()
        here = now.astimezone(zone)
        today = here.date().isoformat()
        if here.weekday() > 4 or here.hour < told["weekdays_from_hour"] or context.cursor == today:
            return SkipReason(f"asked on weekdays from {told['weekdays_from_hour']}, last on {context.cursor}")
        nine = here.replace(hour=told["weekdays_from_hour"], minute=0, second=0, microsecond=0)
        last = datetime.date.fromisoformat(context.cursor) if context.cursor else here.date() - datetime.timedelta(days=1)
        text = written((ask or every_part)(datetime.datetime.combine(last, nine.timetz()), now))
        if text or here.weekday() == 0:
            alerts.publish(alerts.notification(f":sunrise: 아침 글 {here.month}월 {here.day}일", text or "알릴 것이 없습니다.", ["아침"]))
        context.update_cursor(today)
        return SkipReason("told" if text else "nothing to tell")

    return Definitions(sensors=[morning])
