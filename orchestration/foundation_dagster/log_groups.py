"""prod-check log-groups (coordinator 2026-12-21: CloudWatch Logs ingestion is 0.72 USD a day): every log group of the
Region with its retention and stored size, and the bytes it took in a day over the last `days` (AWS/Logs IncomingBytes),
most first. Its own module because prod_check.py is at the file line limit."""

import datetime

MB = 1024 * 1024


def rows(days, context):
    groups = [group for page in context.client("logs").get_paginator("describe_log_groups").paginate()
              for group in page["logGroups"]]
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    incoming = {}
    # GetMetricData takes at most 500 queries a call.
    for at in range(0, len(groups), 500):
        batch = {f"g{at + index}": group["logGroupName"] for index, group in enumerate(groups[at:at + 500])}
        queries = [{"Id": query, "MetricStat": {"Metric": {"Namespace": "AWS/Logs", "MetricName": "IncomingBytes",
                                                           "Dimensions": [{"Name": "LogGroupName", "Value": name}]},
                                                "Period": days * 86400, "Stat": "Sum"}} for query, name in batch.items()]
        for page in context.client("cloudwatch").get_paginator("get_metric_data").paginate(
                MetricDataQueries=queries, StartTime=end - datetime.timedelta(days=days), EndTime=end):
            for result in page["MetricDataResults"]:
                incoming[batch[result["Id"]]] = incoming.get(batch[result["Id"]], 0) + sum(result["Values"])
    listed = sorted(groups, key=lambda group: -incoming.get(group["logGroupName"], 0))
    for group in listed:
        yield {"log_group": group["logGroupName"], "mb_a_day": round(incoming.get(group["logGroupName"], 0) / days / MB, 1),
               "retention_days": group.get("retentionInDays"), "stored_mb": round(group.get("storedBytes", 0) / MB, 1)}
    yield {"groups": len(groups), "mb_a_day": round(sum(incoming.values()) / days / MB, 1), "days": days}
