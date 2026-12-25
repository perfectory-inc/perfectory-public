"""prod-check token-requests (coordinator 2026-12-21: Cognito's M2M tokens billed each day while automation is paused):
the catalog's token endpoint calls CloudTrail recorded (Token_POST), counted by caller and by hour. Its own module
because prod_check.py is at the file line limit."""

import collections
import datetime
import json


def rows(hours, context, client=None):
    """Each caller (the client id when it sent one, its user agent, its source address, the answer's status) with its
    count, most first; then each hour's count. With `client`, the time of each of that client's calls, oldest first
    (to set beside what the client did then)."""
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    pages = context.client("cloudtrail").get_paginator("lookup_events").paginate(
        LookupAttributes=[{"AttributeKey": "EventName", "AttributeValue": "Token_POST"}],
        StartTime=end - datetime.timedelta(hours=hours), EndTime=end)
    callers, times = collections.Counter(), collections.Counter()
    for page in pages:
        for event in page["Events"]:
            record = json.loads(event["CloudTrailEvent"])
            extra = record.get("additionalEventData") or {}
            sent = ((extra.get("requestParameters") or {}).get("client_id") or [None])[0]
            if client is not None:
                if sent == client:
                    times[str(record.get("eventTime", ""))] += 1
                continue
            callers[(sent, record.get("userAgent"), record.get("sourceIPAddress"),
                     (extra.get("responseParameters") or {}).get("status"))] += 1
            times[str(record.get("eventTime", ""))[:13]] += 1
    for (sent, agent, source, status), requests in callers.most_common():
        yield {"requests": requests, "client": sent, "user_agent": agent, "source": source, "status": status}
    for at, requests in sorted(times.items()):
        yield {"at" if client else "hour": at, "requests": requests}
