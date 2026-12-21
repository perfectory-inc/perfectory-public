"""prod-check service-usage (coordinator 2026-12-21: which always-on Fargate service can be smaller or stopped before
launch): every ECS service of every cluster in the Region, its task size, counts and capacity, and over the last `days`
CloudWatch's AWS/ECS CPUUtilization and MemoryUtilization (percent of the task's size): the mean of the hourly means
and the highest hourly maximum. Its own module because prod_check.py is at the file line limit."""

import datetime


def rows(days, context):
    ecs, cloudwatch = context.client("ecs"), context.client("cloudwatch")
    end = datetime.datetime.fromtimestamp(int(context.now()), datetime.timezone.utc)
    clusters = [arn for page in ecs.get_paginator("list_clusters").paginate() for arn in page["clusterArns"]]
    for cluster in clusters:
        name = cluster.rsplit("/", 1)[-1]
        arns = [arn for page in ecs.get_paginator("list_services").paginate(cluster=cluster) for arn in page["serviceArns"]]
        for start in range(0, len(arns), 10):
            for service in ecs.describe_services(cluster=cluster, services=arns[start:start + 10])["services"]:
                task = ecs.describe_task_definition(taskDefinition=service["taskDefinition"])["taskDefinition"]
                row = {"cluster": name, "service": service["serviceName"], "cpu": task.get("cpu"),
                       "memory": task.get("memory"), "architecture": (task.get("runtimePlatform") or {}).get("cpuArchitecture"),
                       "desired": service["desiredCount"], "running": service["runningCount"],
                       "capacity": [each["capacityProvider"] for each in service.get("capacityProviderStrategy") or []]
                       or service.get("launchType")}
                for metric in ("CPUUtilization", "MemoryUtilization"):
                    row[metric] = usage(cloudwatch, name, service["serviceName"], metric, end, days)
                yield row


def usage(cloudwatch, cluster, service, metric, end, days):
    """{mean, max} of the metric over the days (hourly mean of means, highest hourly maximum), None with no data."""
    stat = {"Namespace": "AWS/ECS", "MetricName": metric,
            "Dimensions": [{"Name": "ClusterName", "Value": cluster}, {"Name": "ServiceName", "Value": service}]}
    answer = cloudwatch.get_metric_data(
        MetricDataQueries=[{"Id": "mean", "MetricStat": {"Metric": stat, "Period": 3600, "Stat": "Average"}},
                           {"Id": "peak", "MetricStat": {"Metric": stat, "Period": 3600, "Stat": "Maximum"}}],
        StartTime=end - datetime.timedelta(days=days), EndTime=end)
    values = {result["Id"]: result["Values"] for result in answer["MetricDataResults"]}
    if not values.get("mean"):
        return None
    return {"mean": round(sum(values["mean"]) / len(values["mean"]), 1), "max": round(max(values["peak"]), 1),
            "hours": len(values["mean"])}
