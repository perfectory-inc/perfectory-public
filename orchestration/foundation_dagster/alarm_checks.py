"""prod-check alarm-history and alarm-drill (coordinator 2026-12-22: a tile outage's alarm fired, reached the topic and
never the Slack channel). Their own module because prod_check.py is at the file line limit."""

import collections
import datetime
import json

DAY = 86400
# The Slack service puts its own metrics in this Region alone (Amazon Q Developer in chat applications admin guide,
# Monitoring with CloudWatch), one number a configuration.
CHAT_REGION = "us-east-1"
CHAT_METRICS = ("EventsProcessed", "EventsThrottled", "UnsupportedEvents", "MessageDeliverySuccess", "MessageDeliveryFailure")
# The one alarm the drill may set (its role's SetAlarmState names it too, infra/aws check.tf): it watches the edge probe
# itself, no service, and CloudWatch sets it back at its next evaluation.
DRILL_ALARM = "perfectory-platform-edge-probe-not-running"


def history(days, context):
    """Every alarm that entered ALARM in the last `days`, most often first, with each time and its state now, but for
    Application Auto Scaling's own; the alarm actions that failed; then a day's counts of the Slack service."""
    cloudwatch = context.client("cloudwatch")
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    since = end - datetime.timedelta(days=days)
    entered, failed = collections.defaultdict(list), []
    pages = cloudwatch.get_paginator("describe_alarm_history").paginate(
        AlarmTypes=["MetricAlarm", "CompositeAlarm"], StartDate=since, EndDate=end, ScanBy="TimestampAscending")
    for page in pages:
        for item in page["AlarmHistoryItems"]:
            name, at = item["AlarmName"], item["Timestamp"].strftime("%Y-%m-%dT%H:%MZ")
            if name.startswith("TargetTracking-"):
                continue
            if item["HistoryItemType"] == "StateUpdate":
                if json.loads(item["HistoryData"])["newState"]["stateValue"] == "ALARM":
                    entered[name].append(at)
            elif item["HistoryItemType"] == "Action" and not item["HistorySummary"].startswith("Successfully"):
                failed.append({"alarm": name, "action_failed": item["HistorySummary"], "at": at})
    now = {alarm["AlarmName"]: alarm["StateValue"] for page in cloudwatch.get_paginator("describe_alarms").paginate(
        AlarmTypes=["MetricAlarm", "CompositeAlarm"]) for alarm in page.get("MetricAlarms", []) + page.get("CompositeAlarms", [])}
    for name, times in sorted(entered.items(), key=lambda each: (-len(each[1]), each[0])):
        yield {"alarm": name, "entered_alarm": len(times), "now": now.get(name), "at": times}
    yield from failed
    configuration = context.contract["alarms"]["chatbot"]["configuration_name"]
    queries = [{"Id": f"m{at}", "Label": metric, "MetricStat": {
        "Metric": {"Namespace": "AWS/Chatbot", "MetricName": metric,
                   "Dimensions": [{"Name": "ConfigurationName", "Value": configuration}]},
        "Period": DAY, "Stat": "Sum"}} for at, metric in enumerate(CHAT_METRICS)]
    counts = collections.defaultdict(dict)
    for page in context.client("cloudwatch", CHAT_REGION).get_paginator("get_metric_data").paginate(
            MetricDataQueries=queries, StartTime=since, EndTime=end, ScanBy="TimestampAscending"):
        for result in page["MetricDataResults"]:
            for at, value in zip(result["Timestamps"], result["Values"], strict=True):
                counts[at.strftime("%Y-%m-%dT%H:%MZ")][result["Label"]] = value
    for at, values in sorted(counts.items()):
        yield {"slack_service_day_from": at, **values}
    yield {"alarms": len(entered), "days": days}


def drill(context):
    """Sets the drill's alarm to ALARM, so its ALARM and, once CloudWatch evaluates it again, its OK take the real way to
    the channel; then waits up to 30 minutes for that and says how long it took."""
    cloudwatch, started = context.client("cloudwatch"), context.now()

    def state():
        [alarm] = cloudwatch.describe_alarms(AlarmNames=[DRILL_ALARM])["MetricAlarms"]
        return alarm["StateValue"]

    before = state()
    if before != "OK":
        yield {"alarm": DRILL_ALARM, "state": before, "drill": "not run: it is not OK, so it says something itself"}
        return
    cloudwatch.set_alarm_state(AlarmName=DRILL_ALARM, StateValue="ALARM",
                               StateReason="A drill of the way to Slack (prod-check alarm-drill): nothing is wrong.")
    yield {"alarm": DRILL_ALARM, "set_to_alarm_at": datetime.datetime.fromtimestamp(started, tz=datetime.timezone.utc).isoformat()}
    while state() != "OK" and context.now() - started < 1800:
        context.sleep(15)
    yield {"alarm": DRILL_ALARM, "state": state(), "seconds": round(context.now() - started)}
