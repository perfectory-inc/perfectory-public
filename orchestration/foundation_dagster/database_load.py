"""prod-check database-load (coordinator 2026-12-23: the platform database's CPU stands at 15 % with every lane paused):
for each database of the account, from Performance Insights over the last `hours`, its load by login and by what a
session waits on (CPU among them), then its ten heaviest statements with their logins and calls a second. A statement
comes as its digest, whose literals are question marks: the check never asks for the text a session ran (db.sql)."""

import datetime

CALLS = "db.sql_tokenized.stats.calls_per_sec.avg"
MILLISECONDS = "db.sql_tokenized.stats.avg_latency_per_call.avg"


def rows(hours, context):
    end = datetime.datetime.fromtimestamp(context.now(), tz=datetime.timezone.utc)
    insights = context.client("pi")

    def heaviest(resource, group, partition, limit, metrics=()):
        answer = insights.describe_dimension_keys(
            ServiceType="RDS", Identifier=resource, StartTime=end - datetime.timedelta(hours=hours), EndTime=end,
            Metric="db.load.avg", PeriodInSeconds=3600, GroupBy={"Group": group, "Limit": limit},
            PartitionBy={"Group": partition, "Limit": 10}, **({"AdditionalMetrics": list(metrics)} if metrics else {}))
        parts = [part["Dimensions"][f"{partition}.name"] for part in answer.get("PartitionKeys", [])]
        for key in answer["Keys"]:
            # A part a key never had is no number at all.
            split = {name: round(load, 4) for name, load in zip(parts, key.get("Partitions", []), strict=False) if load and load == load}
            yield key, {"load": round(key["Total"], 4), partition.removeprefix("db."): split}

    for page in context.client("rds").get_paginator("describe_db_instances").paginate():
        for instance in page["DBInstances"]:
            named = {"database": instance["DBInstanceIdentifier"]}
            if not instance.get("PerformanceInsightsEnabled"):
                yield {**named, "performance_insights": False}
                continue
            for key, row in heaviest(instance["DbiResourceId"], "db.user", "db.wait_event_type", 25):
                yield {**named, "login": key["Dimensions"]["db.user.name"], **row}
            for key, row in heaviest(instance["DbiResourceId"], "db.sql_tokenized", "db.user", 10, (CALLS, MILLISECONDS)):
                counted = key.get("AdditionalMetrics", {})
                yield {**named, "statement": key["Dimensions"].get("db.sql_tokenized.statement"), **row,
                       "calls_a_second": counted.get(CALLS), "milliseconds_a_call": counted.get(MILLISECONDS)}
