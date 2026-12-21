"""prod-check token-requests (coordinator 2026-12-21: Cognito's M2M tokens billed each day while automation is paused):
the catalog's token endpoint calls CloudTrail recorded (Token_POST), counted by caller and by hour. Its own module
because prod_check.py is at the file line limit."""

import collections
import datetime
import json


def rows(hours, context):
    """Each caller (the client id when it sent one, its user agent, its source address, the answer's status) with its
    count, most first; then each hour's count."""
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    pages = context.client("cloudtrail").get_paginator("lookup_events").paginate(
        LookupAttributes=[{"AttributeKey": "EventName", "AttributeValue": "Token_POST"}],
        StartTime=end - datetime.timedelta(hours=hours), EndTime=end)
    callers, by_hour = collections.Counter(), collections.Counter()
    for page in pages:
        for event in page["Events"]:
            record = json.loads(event["CloudTrailEvent"])
            extra = record.get("additionalEventData") or {}
            client = ((extra.get("requestParameters") or {}).get("client_id") or [None])[0]
            callers[(client, record.get("userAgent"), record.get("sourceIPAddress"),
                     (extra.get("responseParameters") or {}).get("status"))] += 1
            by_hour[str(record.get("eventTime", ""))[:13]] += 1
    for (client, agent, source, status), requests in callers.most_common():
        yield {"requests": requests, "client": client, "user_agent": agent, "source": source, "status": status}
    for hour, requests in sorted(by_hour.items()):
        yield {"hour": hour, "requests": requests}
