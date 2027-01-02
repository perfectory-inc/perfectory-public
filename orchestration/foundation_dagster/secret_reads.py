"""prod-check secret-reads (coordinator 2026-12-21: Secrets Manager costs 0.7 USD a day, a secret's month and its
calls): every secret of the Region by name with when it was last read (ListSecrets: names and dates, never a value),
then the GetSecretValue calls CloudTrail recorded over the last `hours`, counted by the role that called and the secret
it read, most first. Its own module because prod_check.py is at the file line limit."""

import collections
import datetime
import json


def rows(hours, context):
    secrets = [secret for page in context.client("secretsmanager").get_paginator("list_secrets").paginate()
               for secret in page["SecretList"]]
    for secret in sorted(secrets, key=lambda secret: secret["Name"]):
        yield {"name": secret["Name"], "last_read": str(secret.get("LastAccessedDate", "")) or None}
    yield {"listed": len(secrets)}
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    pages = context.client("cloudtrail").get_paginator("lookup_events").paginate(
        LookupAttributes=[{"AttributeKey": "EventName", "AttributeValue": "GetSecretValue"}],
        StartTime=end - datetime.timedelta(hours=hours), EndTime=end)
    calls = collections.Counter()
    for page in pages:
        for event in page["Events"]:
            record = json.loads(event["CloudTrailEvent"])
            identity = record.get("userIdentity") or {}
            role = ((identity.get("sessionContext") or {}).get("sessionIssuer") or {}).get("userName") or identity.get("invokedBy")
            secret = str((record.get("requestParameters") or {}).get("secretId", ""))
            # An ARN's name ends in a dash and six random characters.
            name = secret.split(":secret:", 1)[1][:-7] if ":secret:" in secret else secret
            calls[(role, name, record.get("userAgent", "")[:40])] += 1
    for (role, name, agent), count in calls.most_common():
        yield {"calls": count, "role": role, "name": name, "user_agent": agent}
    yield {"calls_total": sum(calls.values()), "hours": hours}
