"""The production checks (aws/prod_check.py, infra/aws check.tf, infra/aws-ci check.tf): a worker's
read-only check of production runs as the check task, which only the launcher starts (test_aws_prod_check_stack.py).

- the runner refuses a name or an argument it does not take, prints one redacted JSON line per row and a verdict, and
  sends the webserver queries, and the mutations of two checks alone: launch-run's launch of a listed lane's run or of a
  failed run of the approved plan again, and instigators' start or stop of a schedule or a sensor that can start a run;
- load-test runs one execution segment of a declared scenario with k6 and prints its summary, and the
  launcher runs a scenario's instances in their own task (no task role, a public address, out to HTTPS alone);
- r2-list counts the objects and bytes under a serving prefix with the vendor's read-only alias for the checks, which
  only the check task's role invokes and which is minted on the serving area alone, and prints no credential;
- lake-snapshot reads a declared table's metadata as the reader principal, which the catalog's stack makes where the
  catalog declares tables, gives `select` on every declared table and nothing else, lets the check task's role alone
  decrypt, and admits from the checks' security group.
"""

import datetime
import gzip
import importlib.util
import io
import json
import os
import pathlib
import re
import signal
import sys
import threading
import time
import types
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import aws_stack  # noqa: E402

PLATFORM = aws_stack.PLATFORM
from foundation_dagster import alarm_checks, privacy, prod_check  # noqa: E402

CONTRACT = prod_check.contract()
CHECKS = CONTRACT["checks"]
ENV = {"AWS_REGION": "ap-northeast-2", "CHECK_CLUSTER": "cluster", "CHECK_WEBSERVER_SERVICE": "dagster-webserver", "CHECK_WEBSERVER_PORT": "3000"}


class Paginator:
    def __init__(self, pages):
        self.pages = pages

    def paginate(self, **_):
        return iter(self.pages)


class Ecs:
    def __init__(self, services=(), webserver=True, stopped=()):
        self.services, self.webserver, self.stopped = list(services), webserver, list(stopped)

    def get_paginator(self, name):
        assert name == "list_services"
        return Paginator([{"serviceArns": [f"arn:service/{service['serviceName']}" for service in self.services]}])

    def describe_services(self, cluster, services):
        return {"services": [service for service in self.services if f"arn:service/{service['serviceName']}" in services]}

    def list_tasks(self, cluster, serviceName, desiredStatus):
        if desiredStatus == "STOPPED":
            return {"taskArns": [f"arn:stopped/{n}" for n, _ in enumerate(self.stopped)]}
        return {"taskArns": ["arn:task/1"] if self.webserver else []}

    def describe_task_definition(self, taskDefinition):
        family, revision = taskDefinition.rsplit("/", 1)[-1].split(":")
        return {"taskDefinition": {"family": family, "revision": int(revision), "cpu": "1024", "memory": "2048"}}

    def describe_tasks(self, cluster, tasks):
        if tasks and tasks[0].startswith("arn:stopped/"):
            return {"tasks": self.stopped[:len(tasks)]}
        return {"tasks": [{"attachments": [{"details": [{"name": "subnetId", "value": "s"}, {"name": "privateIPv4Address", "value": "192.0.2.9"}]}]}]}


class S3:
    def __init__(self, failing=False):
        self.failing, self.put = failing, []

    def upload_file(self, path, bucket, key):
        if self.failing:
            raise OSError("refused")
        self.put.append((bucket, key))


class Cloudwatch:
    def __init__(self, pages=()):
        self.pages, self.asked = list(pages), []

    def get_metric_data(self, **request):
        self.asked.append(request)
        return self.pages.pop(0)

    def get_paginator(self, name):
        assert name == "describe_alarms"
        return Paginator([{"MetricAlarms": [{"AlarmName": "a", "StateUpdatedTimestamp": "t", "StateReason": "r"}], "CompositeAlarms": []}])


class Ce:
    """Cost Explorer's answers, each listing's in pages (the cost tests add theirs to pages)."""

    def __init__(self, monitors=(), subscriptions=()):
        self.pages = {"get_anomaly_monitors": list(monitors) or [{"AnomalyMonitors": []}],
                      "get_anomaly_subscriptions": list(subscriptions) or [{"AnomalySubscriptions": []}]}
        self.asked = []

    def __getattr__(self, listing):
        def answer(**request):
            self.asked.append((listing, request))
            return self.pages[listing].pop(0)
        return answer


class Optimizer:
    def __init__(self, pages):
        self.pages, self.asked = list(pages), []

    def get_enrollment_status(self):
        return {"status": "Active", "lastUpdatedTimestamp": "t"}

    def get_ecs_service_recommendations(self, **request):
        self.asked.append(request)
        return self.pages.pop(0)


class Logs:
    def __init__(self, statuses, results=()):
        self.statuses, self.results, self.started, self.stopped = list(statuses), list(results), None, False

    def start_query(self, **kwargs):
        self.started = kwargs
        return {"queryId": "q"}

    def get_query_results(self, queryId):
        return {"status": self.statuses.pop(0) if len(self.statuses) > 1 else self.statuses[0], "results": self.results}

    def stop_query(self, queryId):
        self.stopped = True


class Ssm:
    def __init__(self, values):
        self.values, self.asked = values, None

    def get_parameters(self, Names, WithDecryption):
        self.asked = (Names, WithDecryption)
        return {"Parameters": [{"Name": name, "Value": self.values[name.rsplit("/", 1)[1]]} for name in Names if name.rsplit("/", 1)[1] in self.values]}


CLIENT = {"client_id": "id-1", "client_secret": "s3cr3t-value", "token_uri": "https://auth.example/oauth2/token", "scope": "catalog/use",
          "catalog_uri": "http://catalog.example:8181/catalog", "warehouse": "wh"}


class Answer(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False


class Rds:
    """RDS with the given instances."""

    def __init__(self, instances):
        self.instances = instances

    def get_paginator(self, _name):
        return types.SimpleNamespace(paginate=lambda: [{"DBInstances": self.instances}])


class Secrets:
    """Secrets Manager with the given slot values; any other slot is not there."""

    def __init__(self, values=None):
        self.values, self.asked = values or {}, []

    def get_secret_value(self, SecretId):  # noqa: N803 - boto3's parameter name
        self.asked.append(SecretId)
        if SecretId not in self.values:
            raise KeyError(SecretId)
        return {"SecretString": self.values[SecretId]}


def run(argv, clients=None, urlopen=None, now=lambda: 1_000_000.0, k6=None, slept=None, env=None, r2=None, platform=None):
    out = io.StringIO()
    clients = {"secretsmanager": Secrets(), **(clients or {})}
    code = prod_check.main(argv, env=env or ENV, platform=platform, out=out, client=lambda name, at=None: clients[name if at is None else (name, at)], urlopen=urlopen, now=now,
                           sleep=(slept.append if slept is not None else lambda _: None), run=k6, r2=r2)
    return code, [json.loads(line) for line in out.getvalue().splitlines()]


class TheRunnerRunsTheDeclaredChecksAlone(unittest.TestCase):
    def test_every_declared_check_is_the_runner_s_and_the_other_way_round(self):
        self.assertEqual(set(CHECKS["names"]), set(prod_check.CHECKS))

    def test_it_refuses_what_it_does_not_take(self):
        for argv in ([], ["aws-describe"], ["shell", "{}"], ["aws-describe", "not json"], ["aws-describe", "[]"],
                     ["aws-describe", '{"x": 1}'], ["dagster-runs", '{"limit": 0}'], ["dagster-runs", '{"limit": true}'],
                     ["dagster-runs", '{"statuses": ["RUNNING!"]}'], ["dagster-runs", '{"job": "a b"}'],
                     ["logs-query", '{"log_group": "/aws/lambda/other", "contains": "x"}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/not-declared", "contains": "x"}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/dagster/x", "contains": "x"}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": ""}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": "a\\" | replace(@message"}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": "x", "query": "fields @message"}'],
                     ["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": "x", "stream": "a\\nb"}']):
            code, lines = run(argv, clients={"ecs": Ecs(), "logs": Logs(["Complete"])})
            self.assertEqual(code, prod_check.REFUSED, argv)
            self.assertEqual(len(lines), 1, argv)
            self.assertFalse(lines[0]["ok"], argv)
            self.assertIn("refused", lines[0], argv)

    def test_aws_describe_prints_the_services_and_the_alarms_in_alarm(self):
        service = {"serviceName": "dagster-daemon", "desiredCount": 1, "runningCount": 1, "pendingCount": 0,
                   "taskDefinition": "arn:aws:ecs:r:a:task-definition/perfectory-platform-dagster-daemon:7",
                   "deployments": [{"rolloutState": "COMPLETED"}]}
        monitors = [{"AnomalyMonitors": [{"MonitorArn": "arn:m1", "MonitorName": "Default-Services-Monitor", "MonitorType": "DIMENSIONAL",
                                          "MonitorDimension": "SERVICE", "CreationDate": "2026-11-20"}], "NextPageToken": "p"},
                    {"AnomalyMonitors": []}]
        subscriptions = [{"AnomalySubscriptions": [{"SubscriptionArn": "arn:s1", "SubscriptionName": "Default", "Frequency": "DAILY",
                                                    "MonitorArnList": ["arn:m1"], "Threshold": 100.0,
                                                    "Subscribers": [{"Type": "EMAIL", "Address": "someone@example.com"}]}]}]
        ce = Ce(monitors, subscriptions)
        rds = Rds([{"DBInstanceIdentifier": "synthetic", "LatestRestorableTime": datetime.datetime.fromtimestamp(
            1_000_000.0 - 5 * 3600, tz=datetime.timezone.utc)}, {"DBInstanceIdentifier": "unkept"}])
        code, lines = run(["aws-describe", "{}"], clients={"ecs": Ecs([service]), "cloudwatch": Cloudwatch(), "rds": rds, "ce": ce})
        self.assertEqual(code, 0)
        self.assertEqual(lines[0], {"service": "dagster-daemon", "desired": 1, "running": 1, "pending": 0,
                                    "task_definition": "perfectory-platform-dagster-daemon:7", "rollouts": ["COMPLETED"]})
        self.assertEqual(lines[1], {"alarm": "a", "since": "t", "reason": "r"})
        self.assertEqual(lines[2], {"anomaly_monitor": "arn:m1", "name": "Default-Services-Monitor", "type": "DIMENSIONAL",
                                    "dimension": "SERVICE", "created": "2026-11-20"})
        # A subscriber is its kind alone: its address is a person's.
        self.assertEqual(lines[3], {"anomaly_subscription": "arn:s1", "name": "Default", "frequency": "DAILY", "monitors": ["arn:m1"],
                                    "subscribers": ["EMAIL"], "threshold": 100.0})
        self.assertNotIn("someone@example.com", json.dumps(lines))
        self.assertEqual(ce.asked[1], ("get_anomaly_monitors", {"NextPageToken": "p"}))
        # RDS backs the first up, five hours behind here, and the second has no automated backup.
        self.assertEqual([line for line in lines if "database" in line], [
            {"database": "synthetic", "restorable_until": "1970-01-12 08:46:40+00:00", "hours_behind": 5.0},
            {"database": "unkept", "restorable_until": None, "hours_behind": None}])
        self.assertEqual(lines[-1], {"check": "aws-describe", "ok": True, "rows": 6})

    def test_aws_describe_says_why_a_service_is_short(self):
        service = {"serviceName": "perfectory-platform-listing-api", "desiredCount": 1, "runningCount": 0, "pendingCount": 0,
                   "taskDefinition": "arn:aws:ecs:r:a:task-definition/perfectory-platform-listing-api:1",
                   "deployments": [{"rolloutState": "FAILED"}], "events": [{"message": "deployment failed"}]}
        stopped = [{"stoppedReason": "Essential container in task exited", "stopCode": "EssentialContainerExited",
                    "containers": [{"name": "api", "exitCode": 1, "reason": None}, {"name": "cloudflared"}]}]
        ce = Ce([{"AnomalyMonitors": []}], [{"AnomalySubscriptions": []}])
        code, lines = run(["aws-describe", "{}"], clients={"ecs": Ecs([service], stopped=stopped), "cloudwatch": Cloudwatch(), "rds": Rds([]), "ce": ce})
        self.assertEqual(code, 0)
        self.assertEqual(lines[1], {"service": "perfectory-platform-listing-api", "events": ["deployment failed"]})
        self.assertEqual(lines[2], {"service": "perfectory-platform-listing-api", "stopped": "Essential container in task exited",
                                    "stop_code": "EssentialContainerExited",
                                    "containers": [{"name": "api", "exit": 1, "reason": None}, {"name": "cloudflared", "exit": None, "reason": None}]})

    def test_ecs_events_names_each_run_task_call_and_why_ecs_refused_it(self):
        refused = {"requestParameters": {"startedBy": "perfectory-platform-rollout", "launchType": "FARGATE",
                                         "taskDefinition": "synthetic-migrate:3",
                                         "networkConfiguration": {"awsvpcConfiguration": {"subnets": ["subnet-c"]}}},
                   "responseElements": {"tasks": [], "failures": [{"reason": "Capacity is unavailable at this time"}]}}
        placed = {"requestParameters": {"taskDefinition": "arn:aws:ecs:r:a:task-definition/synthetic-check:9",
                                        "capacityProviderStrategy": [{"capacityProvider": "FARGATE_SPOT", "weight": 1}]},
                  "responseElements": {"tasks": [{"availabilityZone": "ap-northeast-2c"}], "failures": []}}

        class Trail:
            asked = []

            def get_paginator(self, name):
                assert name == "lookup_events"
                trail = self

                class Pages:
                    def paginate(self, **request):
                        trail.asked.append(request)
                        return iter([{"Events": [{"EventTime": "t1", "CloudTrailEvent": json.dumps(refused)},
                                                 {"EventTime": "t2", "CloudTrailEvent": json.dumps(placed)}]}])
                return Pages()

        trail = Trail()
        code, lines = run(["ecs-events", '{"hours": 2, "limit": 1}'], clients={"cloudtrail": trail})
        self.assertEqual(code, 0)
        self.assertEqual(lines[0], {"at": "t1", "started_by": "perfectory-platform-rollout", "task_definition": "synthetic-migrate:3",
                                    "capacity": "FARGATE", "subnets": ["subnet-c"], "zones": [], "error": None, "message": None,
                                    "failures": ["Capacity is unavailable at this time"]})
        self.assertEqual(lines[-1], {"check": "ecs-events", "ok": True, "rows": 1}, "the limit stops it")
        self.assertEqual(trail.asked[0]["LookupAttributes"], [{"AttributeKey": "EventName", "AttributeValue": "RunTask"}])
        code, lines = run(["ecs-events", '{"limit": 5}'], clients={"cloudtrail": trail})
        self.assertEqual(lines[1]["capacity"], ["FARGATE_SPOT"])
        self.assertEqual(lines[1]["zones"], ["ap-northeast-2c"])
        self.assertEqual(lines[1]["task_definition"], "synthetic-check:9")

    def test_token_requests_counts_the_token_endpoint_s_calls_by_caller_and_by_hour(self):
        def call(at, agent, client=None):
            extra = {"responseParameters": {"status": 200}}
            if client:
                extra["requestParameters"] = {"client_id": [client], "grant_type": ["client_credentials"]}
            return {"EventTime": at, "CloudTrailEvent": json.dumps({"eventTime": at, "userAgent": agent,
                                                                     "sourceIPAddress": "192.0.2.1",
                                                                     "additionalEventData": extra})}

        class Trail:
            asked = []

            def get_paginator(self, name):
                assert name == "lookup_events"
                trail = self

                class Pages:
                    def paginate(self, **request):
                        trail.asked.append(request)
                        return iter([{"Events": [call("2026-12-21T01:10:00Z", "reqwest"),
                                                 call("2026-12-21T01:40:00Z", "reqwest")]},
                                     {"Events": [call("2026-12-21T02:05:00Z", "Python-urllib/3.13", "synthetic-client")]}])
                return Pages()

        trail = Trail()
        code, lines = run(["token-requests", '{"hours": 2}'], clients={"cloudtrail": trail})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:4], [
            {"requests": 2, "client": None, "user_agent": "reqwest", "source": "192.0.2.1", "status": 200},
            {"requests": 1, "client": "synthetic-client", "user_agent": "Python-urllib/3.13", "source": "192.0.2.1", "status": 200},
            {"hour": "2026-12-21T01", "requests": 2},
            {"hour": "2026-12-21T02", "requests": 1}])
        self.assertEqual(trail.asked[0]["LookupAttributes"], [{"AttributeKey": "EventName", "AttributeValue": "Token_POST"}])
        self.assertNotEqual(run(["token-requests", '{"hours": 200}'], clients={"cloudtrail": trail})[0], 0)
        code, lines = run(["token-requests", '{"client": "synthetic-client"}'], clients={"cloudtrail": trail})
        self.assertEqual(lines[:-1], [{"at": "2026-12-21T02:05:00Z", "requests": 1}], "that client's calls alone")

    def test_secret_reads_lists_the_secrets_then_counts_their_reads_by_role_and_secret(self):
        class Pages:
            def __init__(self, pages):
                self.pages = pages

            def paginate(self, **_):
                return iter(self.pages)

        class Listing:
            def get_paginator(self, name):
                assert name == "list_secrets"
                return Pages([{"SecretList": [{"Name": "synthetic/b"}, {"Name": "synthetic/a", "LastAccessedDate": "2026-12-21"}]}])

        def read(role, secret):
            return {"CloudTrailEvent": json.dumps({
                "userIdentity": {"sessionContext": {"sessionIssuer": {"userName": role}}},
                "requestParameters": {"secretId": secret}, "userAgent": "Boto3/1"})}

        class Trail:
            def get_paginator(self, name):
                assert name == "lookup_events"
                return Pages([{"Events": [read("synthetic-role", "arn:aws:secretsmanager:r:a:secret:synthetic/a-AbCdEf"),
                                          read("synthetic-role", "synthetic/a"),
                                          read("other-role", "synthetic/b")]}])

        code, lines = run(["secret-reads", "{}"], clients={"secretsmanager": Listing(), "cloudtrail": Trail()})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:6], [
            {"name": "synthetic/a", "last_read": "2026-12-21"}, {"name": "synthetic/b", "last_read": None}, {"listed": 2},
            {"calls": 2, "role": "synthetic-role", "name": "synthetic/a", "user_agent": "Boto3/1"},
            {"calls": 1, "role": "other-role", "name": "synthetic/b", "user_agent": "Boto3/1"},
            {"calls_total": 3, "hours": 1}])
        self.assertNotEqual(run(["secret-reads", '{"hours": 7}'], clients={"secretsmanager": Listing(), "cloudtrail": Trail()})[0], 0)

    def test_log_groups_lists_each_groups_retention_and_a_days_intake_most_first(self):
        class Pages:
            def __init__(self, pages, asked=None):
                self.pages, self.asked = pages, asked

            def paginate(self, **kwargs):
                if self.asked is not None:
                    self.asked.append(kwargs)
                return iter(self.pages)

        class Logs:
            def get_paginator(self, name):
                assert name == "describe_log_groups"
                return Pages([{"logGroups": [{"logGroupName": "/synthetic/quiet", "retentionInDays": 7, "storedBytes": 0},
                                             {"logGroupName": "/synthetic/loud", "storedBytes": 3 * 1024 * 1024}]}])

        asked = []

        class Metrics:
            def get_paginator(self, name):
                assert name == "get_metric_data"
                return Pages([{"MetricDataResults": [{"Id": "g0", "Values": []},
                                                     {"Id": "g1", "Values": [14 * 1024 * 1024]}]}], asked)

        code, lines = run(["log-groups", "{}"], clients={"logs": Logs(), "cloudwatch": Metrics()})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:3], [
            {"log_group": "/synthetic/loud", "mb_a_day": 2.0, "retention_days": None, "stored_mb": 3.0},
            {"log_group": "/synthetic/quiet", "mb_a_day": 0.0, "retention_days": 7, "stored_mb": 0.0},
            {"groups": 2, "mb_a_day": 2.0, "days": 7}])
        self.assertEqual(asked[0]["MetricDataQueries"][1]["MetricStat"]["Period"], 7 * 86400)
        self.assertNotEqual(run(["log-groups", '{"days": 15}'], clients={"logs": Logs(), "cloudwatch": Metrics()})[0], 0)

    def test_database_load_names_the_logins_and_the_heaviest_statements_and_never_asks_for_a_statement_s_text(self):
        instances = [{"DBInstanceIdentifier": "synthetic", "DbiResourceId": "db-SYNTHETIC", "PerformanceInsightsEnabled": True},
                     {"DBInstanceIdentifier": "blind", "DbiResourceId": "db-BLIND"}]
        rds = Rds(instances)
        asked = []

        def keys(**request):
            asked.append(request)
            if request["GroupBy"]["Group"] == "db.user":
                return {"PartitionKeys": [{"Dimensions": {"db.wait_event_type.name": "CPU"}}, {"Dimensions": {"db.wait_event_type.name": "IO"}}],
                        "Keys": [{"Dimensions": {"db.user.name": "dagster"}, "Total": 0.12, "Partitions": [0.12, float("nan")]}]}
            return {"PartitionKeys": [{"Dimensions": {"db.user.name": "dagster"}}],
                    "Keys": [{"Dimensions": {"db.sql_tokenized.statement": "SELECT ? FROM runs"}, "Total": 0.1, "Partitions": [0.1],
                              "AdditionalMetrics": {"db.sql_tokenized.stats.calls_per_sec.avg": 3.5}}]}

        code, lines = run(["database-load", '{"hours": 48}'],
                          clients={"rds": rds, "pi": types.SimpleNamespace(describe_dimension_keys=keys)})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:-1], [
            {"database": "synthetic", "login": "dagster", "load": 0.12, "wait_event_type": {"CPU": 0.12}},
            {"database": "synthetic", "statement": "SELECT ? FROM runs", "load": 0.1, "user": {"dagster": 0.1},
             "calls_a_second": 3.5, "milliseconds_a_call": None},
            {"database": "blind", "performance_insights": False}])
        self.assertEqual({request["GroupBy"]["Group"] for request in asked}, {"db.user", "db.sql_tokenized"})
        self.assertEqual(asked[0]["EndTime"] - asked[0]["StartTime"], datetime.timedelta(hours=48))
        self.assertNotEqual(run(["database-load", '{"hours": 169}'], clients={"rds": rds})[0], 0)

    def test_alarm_history_counts_what_fired_and_what_the_slack_service_did(self):
        at = datetime.datetime(2026, 12, 22, 3, 38, tzinfo=datetime.timezone.utc)

        def update(name, value):
            return {"AlarmName": name, "Timestamp": at, "HistoryItemType": "StateUpdate", "HistorySummary": "synthetic",
                    "HistoryData": json.dumps({"oldState": {"stateValue": "OK"}, "newState": {"stateValue": value}})}

        def action(name, summary):
            return {"AlarmName": name, "Timestamp": at, "HistoryItemType": "Action", "HistorySummary": summary, "HistoryData": "{}"}

        class Cloudwatch:
            def __init__(self, pages):
                self.pages, self.asked = pages, []

            def get_paginator(self, name):
                return types.SimpleNamespace(paginate=lambda **asked: (self.asked.append((name, asked)), self.pages[name])[1])

        here = Cloudwatch({
            "describe_alarm_history": [{"AlarmHistoryItems": [
                update("synthetic-a", "ALARM"), update("synthetic-a", "OK"), update("synthetic-a", "ALARM"), update("synthetic-b", "ALARM"),
                update("TargetTracking-synthetic", "ALARM"), action("synthetic-a", "Successfully executed action synthetic"),
                action("synthetic-b", "Failed to execute action synthetic")]}],
            "describe_alarms": [{"MetricAlarms": [{"AlarmName": "synthetic-a", "StateValue": "OK"}], "CompositeAlarms": []}]})
        chat = Cloudwatch({"get_metric_data": [{"MetricDataResults": [
            {"Label": "EventsProcessed", "Timestamps": [at], "Values": [3.0]},
            {"Label": "MessageDeliverySuccess", "Timestamps": [at], "Values": [2.0]}]}]})
        code, lines = run(["alarm-history", '{"days": 2}'], clients={"cloudwatch": here, ("cloudwatch", "us-east-1"): chat})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:-1], [
            {"alarm": "synthetic-a", "entered_alarm": 2, "now": "OK", "at": ["2026-12-22T03:38Z"] * 2},
            {"alarm": "synthetic-b", "entered_alarm": 1, "now": None, "at": ["2026-12-22T03:38Z"]},
            {"alarm": "synthetic-b", "action_failed": "Failed to execute action synthetic", "at": "2026-12-22T03:38Z"},
            {"slack_service_day_from": "2026-12-22T03:38Z", "EventsProcessed": 3.0, "MessageDeliverySuccess": 2.0},
            {"alarms": 2, "days": 2}])
        [(_, asked)] = chat.asked
        self.assertEqual({query["MetricStat"]["Metric"]["Dimensions"][0]["Value"] for query in asked["MetricDataQueries"]},
                         {CONTRACT["alarms"]["chatbot"]["configuration_name"]})
        self.assertNotEqual(run(["alarm-history", '{"days": 15}'], clients={"cloudwatch": here})[0], 0)

    def test_the_alarm_drill_sets_its_one_alarm_only_when_it_is_ok_and_waits_for_its_ok(self):
        class Cloudwatch:
            def __init__(self, *states):
                self.states, self.set = list(states), []

            def describe_alarms(self, AlarmNames):  # noqa: N803
                assert AlarmNames == [alarm_checks.DRILL_ALARM]
                return {"MetricAlarms": [{"StateValue": self.states.pop(0) if len(self.states) > 1 else self.states[0]}]}

            def set_alarm_state(self, **asked):
                self.set.append(asked)

        slept = []
        steady = Cloudwatch("OK", "ALARM", "ALARM", "OK")
        code, lines = run(["alarm-drill", "{}"], clients={"cloudwatch": steady}, slept=slept)
        self.assertEqual((code, lines[1]["state"], len(slept)), (0, "OK", 2))
        [asked] = steady.set
        self.assertEqual((asked["AlarmName"], asked["StateValue"]), (alarm_checks.DRILL_ALARM, "ALARM"))
        self.assertIn("drill", asked["StateReason"])
        firing = Cloudwatch("ALARM")
        code, lines = run(["alarm-drill", "{}"], clients={"cloudwatch": firing})
        self.assertEqual((code, firing.set, lines[0]["state"]), (0, [], "ALARM"))
        self.assertNotEqual(run(["alarm-drill", '{"alarm": "synthetic"}'], clients={"cloudwatch": firing})[0], 0, "it takes no argument")

    def test_ecs_events_with_a_task_says_when_it_started_and_why_it_stopped(self):
        task = {"createdAt": "c", "startedAt": "s", "stoppedAt": "e", "lastStatus": "STOPPED", "availabilityZone": "ap-northeast-2c",
                "launchType": "FARGATE", "stopCode": "TaskFailedToStart", "stoppedReason": "Timeout waiting for network interface"}

        class TaskEcs:
            def describe_tasks(self, cluster, tasks):
                assert tasks == ["0123abcd"]
                return {"tasks": [task]}

        code, lines = run(["ecs-events", '{"task": "0123abcd"}'], clients={"ecs": TaskEcs()})
        self.assertEqual(code, 0)
        self.assertEqual(lines[0], {"task": "0123abcd", "createdAt": "c", "startedAt": "s", "stoppedAt": "e", "status": "STOPPED",
                                    "zone": "ap-northeast-2c", "capacity": "FARGATE", "stop_code": "TaskFailedToStart",
                                    "stopped": "Timeout waiting for network interface"})

    def test_cost_prints_30_days_by_service_then_the_month_to_date_and_its_forecast(self):
        ce = Ce()
        ce.pages["get_cost_and_usage"] = [
            {"ResultsByTime": [{"Groups": [{"Keys": ["Amazon Elastic Compute Cloud - Compute"],
                                            "Metrics": {"UnblendedCost": {"Amount": "10.004", "Unit": "USD"}}},
                                           {"Keys": ["Amazon Elastic Container Service"],
                                            "Metrics": {"UnblendedCost": {"Amount": "5", "Unit": "USD"}}}]}],
             "NextPageToken": "n"},
            {"ResultsByTime": [{"Groups": [{"Keys": ["Amazon Elastic Container Service"],
                                            "Metrics": {"UnblendedCost": {"Amount": "7.5", "Unit": "USD"}}},
                                           {"Keys": ["Amazon Simple Storage Service"],
                                            "Metrics": {"UnblendedCost": {"Amount": "0.1", "Unit": "USD"}}}]}]},
            {"ResultsByTime": [{"Total": {"UnblendedCost": {"Amount": "8.0", "Unit": "USD"}}}]}]
        ce.pages["get_cost_forecast"] = [{"Total": {"Amount": "12.3", "Unit": "USD"}}]
        code, lines = run(["cost", "{}"], clients={"ce": ce}, now=lambda: 1797411600.0)  # 2026-12-16T09:00Z
        self.assertEqual(code, 0)
        self.assertEqual(lines[:3], [{"service": "Amazon Elastic Container Service", "usd_30d": 12.5},
                                     {"service": "Amazon Elastic Compute Cloud - Compute", "usd_30d": 10.0},
                                     {"service": "Amazon Simple Storage Service", "usd_30d": 0.1}])
        self.assertEqual(lines[3], {"total_30d_usd": 22.6, "from": "2026-11-16", "to": "2026-12-16"})
        self.assertEqual(lines[4], {"month_to_date_usd": 8.0, "from": "2026-12-01", "to": "2026-12-16"})
        self.assertEqual(lines[5], {"forecast_rest_of_month_usd": 12.3, "month_end_usd": 20.3, "to": "2027-01-01"})
        self.assertEqual(lines[-1], {"check": "cost", "ok": True, "rows": 6})
        grouped, page, to_date, forecast = ce.asked
        self.assertEqual(grouped, ("get_cost_and_usage", {
            "TimePeriod": {"Start": "2026-11-16", "End": "2026-12-16"}, "Granularity": "MONTHLY", "Metrics": ["UnblendedCost"],
            "GroupBy": [{"Type": "DIMENSION", "Key": "SERVICE"}]}))
        self.assertEqual(page[1]["NextPageToken"], "n")
        self.assertEqual(to_date[1]["TimePeriod"], {"Start": "2026-12-01", "End": "2026-12-16"})
        self.assertNotIn("GroupBy", to_date[1])
        self.assertEqual(forecast, ("get_cost_forecast", {"TimePeriod": {"Start": "2026-12-16", "End": "2027-01-01"},
                                                          "Metric": "UNBLENDED_COST", "Granularity": "DAILY"}))

    def test_cost_on_the_first_has_nothing_to_date(self):
        ce = Ce()
        ce.pages["get_cost_and_usage"] = [{"ResultsByTime": [{"Groups": []}]}]
        ce.pages["get_cost_forecast"] = [{"Total": {"Amount": "30", "Unit": "USD"}}]
        code, lines = run(["cost", "{}"], clients={"ce": ce}, now=lambda: 1796101200.0)  # 2026-12-01T05:00Z
        self.assertEqual(code, 0)
        self.assertEqual(lines[:3], [{"total_30d_usd": 0.0, "from": "2026-11-01", "to": "2026-12-01"},
                                     {"month_to_date_usd": 0.0, "from": "2026-12-01", "to": "2026-12-01"},
                                     {"forecast_rest_of_month_usd": 30.0, "month_end_usd": 30.0, "to": "2027-01-01"}])
        self.assertEqual([listing for listing, _ in ce.asked], ["get_cost_and_usage", "get_cost_forecast"])

    def test_cost_with_days_prints_each_day_by_service_and_usage_type(self):
        ce = Ce()

        def day(start, groups):
            return {"TimePeriod": {"Start": start}, "Groups": [
                {"Keys": keys, "Metrics": {"UnblendedCost": {"Amount": amount, "Unit": "USD"}}} for keys, amount in groups]}

        ce.pages["get_cost_and_usage"] = [
            {"ResultsByTime": [{"Groups": []}]},
            {"ResultsByTime": [{"Total": {"UnblendedCost": {"Amount": "8.0", "Unit": "USD"}}}]},
            {"ResultsByTime": [day("2026-12-14", [(["ECS", "APN2-Fargate-vCPU-Hours:perCPU"], "3.5"), (["EC2", "APN2-BoxUsage:c6g.medium"], "0.04")])],
             "NextPageToken": "n"},
            {"ResultsByTime": [day("2026-12-15", [(["EC2", "APN2-BoxUsage:c6g.medium"], "1.0"), (["ECS", "APN2-Fargate-vCPU-Hours:perCPU"], "2")])]}]
        ce.pages["get_cost_forecast"] = [{"Total": {"Amount": "1", "Unit": "USD"}}]
        code, lines = run(["cost", '{"days": 2}'], clients={"ce": ce}, now=lambda: 1797411600.0)  # 2026-12-16T09:00Z
        self.assertEqual(code, 0)
        self.assertEqual(lines[3:-1], [
            {"day": "2026-12-14", "total_usd": 3.54},
            {"day": "2026-12-14", "service": "ECS", "usage_type": "APN2-Fargate-vCPU-Hours:perCPU", "usd": 3.5},
            {"day": "2026-12-15", "total_usd": 3.0},
            {"day": "2026-12-15", "service": "ECS", "usage_type": "APN2-Fargate-vCPU-Hours:perCPU", "usd": 2.0},
            {"day": "2026-12-15", "service": "EC2", "usage_type": "APN2-BoxUsage:c6g.medium", "usd": 1.0}])
        daily = ce.asked[3][1]
        self.assertEqual((daily["TimePeriod"], daily["Granularity"], daily["GroupBy"]), (
            {"Start": "2026-12-14", "End": "2026-12-16"}, "DAILY",
            [{"Type": "DIMENSION", "Key": "SERVICE"}, {"Type": "DIMENSION", "Key": "USAGE_TYPE"}]))
        self.assertEqual(ce.asked[4][1]["NextPageToken"], "n")
        self.assertNotEqual(run(["cost", '{"days": 40}'], clients={"ce": Ce()})[0], 0)

    def test_rightsizing_prints_the_enrollment_and_each_service_s_recommendation_across_pages(self):
        arn = "arn:aws:ecs:ap-northeast-2:111122223333:service/perfectory-platform/perfectory-platform-identity"
        recommendation = {"serviceArn": arn, "finding": "Underprovisioned", "findingReasonCodes": ["CPUUnderprovisioned"],
                          "currentPerformanceRisk": "High", "lookbackPeriodInDays": 14.0, "lastRefreshTimestamp": "t",
                          "currentServiceConfiguration": {"cpu": 512, "memory": 1024, "autoScalingConfiguration": "TargetTrackingScalingCpu"},
                          "utilizationMetrics": [{"name": "Cpu", "statistic": "Maximum", "value": 97.0},
                                                 {"name": "Memory", "statistic": "Average", "value": 40.0}],
                          "serviceRecommendationOptions": [{"cpu": 512, "memory": 2048,
                                                            "savingsOpportunity": {"estimatedMonthlySavings": {"currency": "USD", "value": -3.0}}}]}
        optimizer = Optimizer([{"ecsServiceRecommendations": [recommendation], "nextToken": "n"},
                               {"ecsServiceRecommendations": [], "errors": [{"code": "c", "message": "m"}]}])
        code, lines = run(["rightsizing", "{}"], clients={"compute-optimizer": optimizer})
        self.assertEqual(code, 0)
        self.assertEqual(lines[0], {"enrollment": "Active", "reason": None, "since": "t"})
        self.assertEqual(lines[1], {"service": "perfectory-platform-identity", "cluster": "perfectory-platform", "finding": "Underprovisioned",
                                    "reasons": ["CPUUnderprovisioned"], "risk": "High", "cpu": 512, "memory": 1024,
                                    "scaling": "TargetTrackingScalingCpu", "lookback_days": 14.0, "refreshed": "t",
                                    "utilization": {"cpu_maximum": 97.0, "memory_average": 40.0},
                                    "options": [{"cpu": 512, "memory": 2048, "monthly_savings_usd": -3.0}]})
        self.assertEqual(lines[2], {"error": "c", "message": "m"})
        self.assertEqual(optimizer.asked, [{}, {"nextToken": "n"}])
        self.assertEqual(run(["rightsizing", '{"days": 7}'], clients={"compute-optimizer": optimizer})[0], prod_check.REFUSED)

    def test_dagster_runs_sends_its_one_query_to_the_webserver_s_task(self):
        sent = []

        def urlopen(request, timeout):
            sent.append(request)
            return Answer(json.dumps({"data": {"runsOrError": {"__typename": "Runs", "results": [{
                "runId": "r1", "jobName": "j", "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0,
                "tags": [{"key": "perfectory-platform/lane", "value": "l"}]}]}}}).encode())

        code, lines = run(["dagster-runs", '{"lane": "l", "statuses": ["SUCCESS"], "hours": 2}'], clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(code, 0)
        [request] = sent
        self.assertEqual(request.full_url, "http://192.0.2.9:3000/graphql")
        payload = json.loads(request.data)
        self.assertEqual(payload["query"], prod_check.RUNS_QUERY)
        self.assertEqual(payload["variables"], {"limit": 20, "filter": {
            "updatedAfter": 1_000_000.0 - 7200, "tags": [{"key": "perfectory-platform/lane", "value": "l"}], "statuses": ["SUCCESS"]}})
        self.assertEqual(lines[0]["run"], "r1")
        self.assertEqual(lines[-1], {"check": "dagster-runs", "ok": True, "rows": 1})
        # The one text it sends is a query: it holds no mutation and no subscription.
        self.assertTrue(prod_check.RUNS_QUERY.startswith("query "))
        self.assertNotRegex(prod_check.RUNS_QUERY.lower(), r"mutation|subscription")

    def test_release_read_waits_until_the_webserver_holds_the_image_and_fails_when_it_never_does(self):
        def ask(held, args):
            held, naps = iter(held), []

            def urlopen(request, timeout):
                self.assertEqual(json.loads(request.data)["query"], prod_check.release_read.QUERY)
                return Answer(json.dumps({"data": {"assetNodes": [{"opVersion": next(held)}]}}).encode())

            return *run(["release-read", json.dumps(args)], clients={"ecs": Ecs()}, urlopen=urlopen, slept=naps), naps

        code, lines, naps = ask(["old", "new"], {"image": "new"})
        self.assertEqual((code, len(naps)), (0, 1))
        self.assertEqual(lines[0], {"image": "new", "webservers": 1})
        code, lines, _ = ask(["old"] * 20, {"image": "new"})
        self.assertEqual(code, 1)
        self.assertIn("['old'], not new", lines[-1]["unfinished"])
        self.assertEqual(ask([], {})[0], 2)

    def test_asset_checks_reads_one_check_s_evaluations_with_their_metadata(self):
        sent = []
        table = sorted(prod_check.collect_lane.lakekeeper_declaration()["tables"])[0]

        def urlopen(request, timeout):
            sent.append(request)
            return Answer(json.dumps({"data": {"assetCheckExecutions": [{
                "runId": "r1", "status": "FAILED", "timestamp": 5.0, "evaluation": {"success": False, "metadataEntries": [
                    {"label": "duplicated_keys", "intValue": 2}, {"label": "sample", "text": '["k1","k2"]'}]}}]}}).encode())

        code, lines = run(["asset-checks", json.dumps({"table": table, "check": "contract_key_unique"})],
                          clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(code, 0)
        [request] = sent
        payload = json.loads(request.data)
        self.assertEqual(payload["query"], prod_check.CHECKS_QUERY)
        self.assertEqual(payload["variables"], {"key": {"path": ["iceberg", *table.split(".", 1)]},
                                                "check": "contract_key_unique", "limit": 5})
        self.assertEqual(lines[0], {"run": "r1", "status": "FAILED", "at": 5.0, "passed": False,
                                    "metadata": {"duplicated_keys": 2, "sample": '["k1","k2"]'}})
        self.assertTrue(prod_check.CHECKS_QUERY.startswith("query "))
        self.assertNotRegex(prod_check.CHECKS_QUERY.lower(), r"mutation|subscription")
        code, _ = run(["asset-checks", json.dumps({"table": "silver.not_declared", "check": "c"})],
                      clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(code, 2)
        lane = sorted(CONTRACT["collect"]["lanes"])[0]
        code, _ = run(["asset-checks", json.dumps({"lane": lane, "check": "collected"})],
                      clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(sent[-1].data)["variables"]["key"], {"path": ["collect", lane]})
        for refused in ({"lane": "not_a_lane", "check": "c"}, {"table": table, "lane": lane, "check": "c"}):
            code, _ = run(["asset-checks", json.dumps(refused)], clients={"ecs": Ecs()}, urlopen=urlopen)
            self.assertEqual(code, 2)

    def instigators(self, action, name=None):
        sent = []
        node = {"name": "__repository__", "location": {"name": "foundation-aws"},
                "schedules": [{"name": "tiles_inputs", "defaultStatus": "RUNNING", "scheduleState": {"id": "s1", "status": "RUNNING"}}],
                "sensors": [
                    {"name": "lane_automation", "defaultStatus": "RUNNING", "targets": [], "sensorState": {"id": "a1", "status": "RUNNING"},
                     "assetSelection": {"assetSelectionString": "iceberg/silver/x"}},
                    {"name": "lane_release", "defaultStatus": "RUNNING", "targets": [{"pipelineName": "lane_job"}],
                     "assetSelection": None, "sensorState": {"id": "r1", "status": "STOPPED"}},
                    {"name": "alarm_on_check_failure", "defaultStatus": "RUNNING", "targets": [], "assetSelection": None,
                     "sensorState": {"id": "x1", "status": "RUNNING"}}]}

        def urlopen(request, timeout):
            payload = json.loads(request.data)
            sent.append(payload)
            if payload["query"] == prod_check.INSTIGATORS_QUERY:
                return Answer(json.dumps({"data": {"repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": [node]}}}).encode())
            field = next(field for field, text in prod_check.INSTIGATOR_MUTATIONS.values() if text == payload["query"])
            status = "STOPPED" if field.startswith("stop") else "RUNNING"
            state = {"stopSensor": "instigationState", "startSensor": "sensorState", "resetSensor": "sensorState"}.get(
                field, "scheduleState")
            return Answer(json.dumps({"data": {field: {"__typename": "Ok", state: {"status": status}}}}).encode())

        args = {**({"action": action} if action else {}), **({"name": name} if name else {})}
        code, lines = run(["instigators", json.dumps(args)], clients={"ecs": Ecs()}, urlopen=urlopen)
        return code, lines, sent[1:]

    def test_instigators_with_a_name_take_that_one_alone(self):
        code, lines, mutations = self.instigators("stop", "lane_automation")
        self.assertEqual(code, 0)
        self.assertEqual([payload["variables"] for payload in mutations], [{"id": "a1"}])
        self.assertEqual([(line["name"], line["status"]) for line in lines[:-1]], [("lane_automation", "STOPPED")])
        # The alarm starts no run, so it is no name here; nor is a name nobody has.
        self.assertEqual(self.instigators("start", "alarm_on_check_failure")[0], 2)
        self.assertEqual(self.instigators("start", "nobody")[:3:2], (2, []))

    def test_instigators_stop_and_start_what_can_start_a_run_and_leave_the_rest(self):
        # By nature, not by name: a schedule and a sensor with a target; the alarm, with none, is never listed or touched.
        code, lines, mutations = self.instigators(None)
        self.assertEqual((code, mutations), (0, []))
        self.assertEqual([(line["kind"], line["name"]) for line in lines[:-1]],
                         [("schedule", "tiles_inputs"), ("sensor", "lane_automation"), ("sensor", "lane_release")])
        code, lines, mutations = self.instigators("stop")
        self.assertEqual(code, 0)
        self.assertEqual([payload["variables"] for payload in mutations], [{"id": "s1"}, {"id": "a1"}])
        self.assertEqual({line["name"]: line["status"] for line in lines[:-1]},
                         {"tiles_inputs": "STOPPED", "lane_automation": "STOPPED", "lane_release": "STOPPED"})
        code, lines, mutations = self.instigators("start")
        self.assertEqual([payload["variables"] for payload in mutations], [
            {"selector": {"repositoryLocationName": "foundation-aws", "repositoryName": "__repository__", "sensorName": "lane_release"}}])
        self.assertEqual(lines[-1], {"check": "instigators", "ok": True, "rows": 3})
        # Reset hands every one back to its code, whatever its state, by its selector; the alarm still untouched.
        code, lines, mutations = self.instigators("reset")
        self.assertEqual(code, 0)
        self.assertEqual([(payload["query"].split("(")[0].split()[-1], payload["variables"]["selector"]) for payload in mutations], [
            ("Reset", {"repositoryLocationName": "foundation-aws", "repositoryName": "__repository__", "scheduleName": "tiles_inputs"}),
            ("Reset", {"repositoryLocationName": "foundation-aws", "repositoryName": "__repository__", "sensorName": "lane_automation"}),
            ("Reset", {"repositoryLocationName": "foundation-aws", "repositoryName": "__repository__", "sensorName": "lane_release"})])
        self.assertEqual(self.instigators("delete")[0], 2)
        # Each text sends one mutation of its own kind, and the listing none.
        self.assertNotRegex(prod_check.INSTIGATORS_QUERY.lower(), r"mutation|subscription")
        for (kind, action), (field, text) in prod_check.INSTIGATOR_MUTATIONS.items():
            self.assertEqual(len(re.findall(r"\bmutation\b", text)), 1)
            self.assertIn(f"{field}(", text)
            self.assertIn(action, field.lower().replace("stoprunning", "stop"))
            self.assertIn(kind, field.lower())

    def test_lanes_unproven_names_each_lane_never_succeeded_or_not_started_by_a_running_sensor(self):
        # 2026-12-20: a new lane's sensor was stopped by default, it never ran, and nobody saw it.
        ran, never, idle, *rest = sorted(CONTRACT["collect"]["lanes"])
        nodes = [{"assetKey": {"path": ["a"]}, "jobNames": [f"{ran}_job"], "assetMaterializations": [{"timestamp": "1"}]},
                 {"assetKey": {"path": ["b"]}, "jobNames": [f"{never}_job"], "assetMaterializations": [
                     {"metadataEntries": [{"label": "outcome", "text": "waiting"}]}]},
                 {"assetKey": {"path": ["c"]}, "jobNames": [f"{idle}_job"], "assetMaterializations": [{"timestamp": "2"}]},
                 *({"assetKey": {"path": [lane]}, "jobNames": [f"{lane}_job"], "assetMaterializations": [{"timestamp": "3"}]} for lane in rest)]
        repository = {"name": "__repository__", "location": {"name": "foundation-aws"}, "schedules": [], "sensors": [
            {"name": f"{lane}_automation", "defaultStatus": "STOPPED" if lane == idle else "RUNNING", "targets": [],
             "assetSelection": {"assetSelectionString": lane}, "sensorState": {"id": lane, "status": "STOPPED" if lane == idle else "RUNNING"}}
            for lane in (ran, never, idle, *rest)]}
        sent = []

        def urlopen(request, timeout):
            payload = json.loads(request.data)
            sent.append(payload["query"])
            if payload["query"] == prod_check.lanes_unproven.QUERY:
                return Answer(json.dumps({"data": {"assetNodes": nodes}}).encode())
            if payload["query"] == prod_check.INSTIGATORS_QUERY:
                return Answer(json.dumps({"data": {"repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": [repository]}}}).encode())
            raise AssertionError(payload["query"])

        code, lines = run(["lanes-unproven", "{}"], clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(code, 0, lines)
        self.assertEqual([(line["lane"], line["succeeded"]) for line in lines[:-2]], [(never, False), (idle, True)])
        self.assertEqual(lines[1]["sensors"], {f"{idle}_automation": {"status": "STOPPED", "default": "STOPPED"}})
        self.assertEqual(lines[-2], {"lanes": len(CONTRACT["collect"]["lanes"]), "unproven": [never], "stopped": [idle]})
        self.assertNotRegex(prod_check.lanes_unproven.QUERY.lower(), r"mutation|subscription")

    def launch(self, args, going=(), holders=1, answer=None, today=(), tagged=True, platform=None, version="v2", jobs=(), held=(), waited=(),
               added="AddDynamicPartitionSuccess", failed=(), unlisted=0, refused=(), after=None, slept=None):
        """The first `unlisted` listings come back empty and `refused` answers come before `answer`; `after` is what goes
        once a launch was sent."""
        sent, refused = [], list(refused)

        def urlopen(request, timeout):
            payload = json.loads(request.data)
            sent.append(payload)
            if payload["query"] == prod_check.RUNS_QUERY:
                asked = payload["variables"]["filter"]
                found = failed if "runIds" in asked else today if "tags" in asked else going
                if after is not None and any("params" in each["variables"] for each in sent):
                    found = after
                return Answer(json.dumps({"data": {"runsOrError": {"__typename": "Runs", "results": list(found)}}}).encode())
            if payload["query"] == prod_check.RECORDED_QUERY:
                asked = payload["variables"]["run"]
                kept = [] if asked in held else [{"metadataEntries": [
                    {"label": "outcome", "text": "waiting" if asked in waited else "loaded"}]}]
                return Answer(json.dumps({"data": {"runOrError": {"__typename": "Run", "assetMaterializations": kept}}}).encode())
            if payload["query"] == prod_check.JOBS_QUERY:
                nodes = [{"name": "__repository__", "location": {"name": f"location-{n}"},
                          "jobs": [{"name": name, "runTags": [{"key": "ecs/task_overrides", "value": f"role of {name}"}] if tagged else []}
                                   for name in ("lineage_stewardship_job", "legal_dong_code_current_job", "other_job",
                                                "event_log_cleanup_job", "lakehouse_maintenance_job", "privacy_erasure_job",
                                                "member_standing_job", "member_standing_rehearsal", "source_delivery_job",
                                                "contract_check_job", "table_move_job", "table_move_reshape", *jobs)],
                          "assetNodes": [{"jobNames": ["legal_dong_code_current_job"], "opVersion": version},
                                         {"jobNames": ["other_job"], "opVersion": "other"}]}
                         for n in range(holders)]
                if sum(each["query"] == prod_check.JOBS_QUERY for each in sent) <= unlisted:
                    nodes = []
                return Answer(json.dumps({"data": {"repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": nodes}}}).encode())
            if payload["query"] == prod_check.ADD_PARTITION_MUTATION:
                return Answer(json.dumps({"data": {"addDynamicPartition": {"__typename": added}}}).encode())
            field = "launchRunReexecution" if payload["query"] == prod_check.RELAUNCH_MUTATION else "launchRun"
            return Answer(json.dumps({"data": {field: refused.pop(0) if refused else answer or {"__typename": "LaunchRunSuccess", "run": {
                "runId": "r9", "jobName": "lineage_stewardship_job", "status": "QUEUED"}}}}).encode())

        code, lines = run(["launch-run", json.dumps(args)], clients={"ecs": Ecs()}, urlopen=urlopen, platform=platform, slept=slept)
        return code, lines, sent

    def test_launch_run_launches_a_listed_lane_for_one_sido_with_its_reason(self):
        code, lines, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "pairing shadow", "approved": True})
        self.assertEqual(code, 0)
        runs, jobs, launch = sent
        self.assertEqual(runs["variables"]["filter"], {"pipelineName": "lineage_stewardship_job", "statuses": prod_check.GOING})
        self.assertEqual(jobs["query"], prod_check.JOBS_QUERY)
        self.assertEqual(launch["query"], prod_check.LAUNCH_MUTATION)
        self.assertEqual(launch["variables"], {"params": {
            "selector": {"repositoryLocationName": "location-0", "repositoryName": "__repository__", "jobName": "lineage_stewardship_job"},
            # The 시도 is the run's config (sido_partitions.RunScope), the lane's op's.
            "runConfigData": {"ops": {"lineage_stewardship": {"config": {"sido": "36"}}}},
            # The job's own run tags (its task role) first: a GraphQL launch does not add them.
            "executionMetadata": {"tags": [{"key": "ecs/task_overrides", "value": "role of lineage_stewardship_job"},
                                           {"key": "perfectory-platform/approved-national", "value": "pairing shadow"},
                                           {"key": "perfectory-platform/launched-by", "value": "launch-run"},
                                           {"key": "perfectory-platform/operator-reason", "value": "pairing shadow"}]}}})
        self.assertEqual(lines[0]["run"], "r9")
        self.assertEqual(lines[-1], {"check": "launch-run", "ok": True, "rows": 1})
        # Without approved the run carries no approval: a lane Dagster holds stays held.
        _, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "pairing shadow"})
        self.assertNotIn("perfectory-platform/approved-national",
                         [tag["key"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]])
        # Every text but the launch is a query.
        for text in (prod_check.RUNS_QUERY, prod_check.JOBS_QUERY, prod_check.STALE_QUERY):
            self.assertNotRegex(text.lower(), r"mutation|subscription")
        self.assertEqual(prod_check.LAUNCH_MUTATION.lower().count("mutation"), 1)

    def test_a_launch_waits_for_a_code_server_that_is_away_and_never_launches_twice(self):
        args = {"lane": "lineage_stewardship", "sido": "36", "reason": "pairing shadow"}
        gone = {"__typename": "PythonError", "message": "dagster._core.errors.DagsterUserCodeUnreachableError: Could not reach "
                                                        "user code server. gRPC Error code: UNAVAILABLE"}
        standing = [{"runId": "r8", "jobName": "lineage_stewardship_job", "status": "QUEUED"}]

        def launches(**case):
            naps = []
            code, lines, sent = self.launch(args, slept=naps, **case)
            return code, lines, sum(each["query"] == prod_check.LAUNCH_MUTATION for each in sent), sum(naps)

        code, lines, asked, waited = launches(unlisted=2, refused=[gone])
        self.assertEqual((code, lines[0]["run"], len(lines), asked, waited), (0, "r9", 2, 2, 45))
        # The run stands in spite of the answer: it is not launched again.
        code, lines, asked, _ = launches(refused=[gone], after=standing)
        self.assertEqual((code, asked), (prod_check.REFUSED, 1))
        self.assertIn("already has run r8", lines[-1]["refused"])
        # Three minutes and no more.
        code, _, asked, waited = launches(unlisted=99)
        self.assertEqual((code, asked, waited), (prod_check.FAILED, 0, 180))
        # An answer with a reason ends it at once.
        for case, end in (({"going": standing}, prod_check.REFUSED), ({"holders": 2}, prod_check.FAILED),
                          ({"answer": {"__typename": "RunConfigValidationInvalid", "errors": []}}, prod_check.FAILED),
                          ({"answer": {"__typename": "PythonError", "message": "boom"}}, prod_check.FAILED)):
            code, _, asked, waited = launches(**case)
            self.assertEqual((code, waited), (end, 0), case)
            self.assertLessEqual(asked, 1, case)

    def test_a_failed_run_of_the_approved_plan_runs_once_more_with_what_its_job_has_now(self):
        # 2026-12-29: the plan asks for a lane once and nobody reaches Dagster's own screen, so a failed run ended the plan.
        again = "0a1b2c3d-1111-4222-8333-0123456789ab"
        plan = [{"key": prod_check.collect_lane.PLAN_TAG, "value": "a_lane@1"}, {"key": "dagster/partition", "value": "36"}]
        failed = {"runId": again, "jobName": "lineage_stewardship_job", "status": "FAILURE",
                  "tags": [*plan, {"key": "ecs/task_overrides", "value": "the size it failed with"}]}
        args = {"retry": again, "reason": "its input is there now"}
        code, lines, sent = self.launch(args, failed=[failed])
        self.assertEqual((code, lines[0]["run"], lines[0]["retry_of"]), (0, "r9", again))
        self.assertEqual([each["variables"].get("filter") for each in sent], [
            {"runIds": [again]}, {"pipelineName": "lineage_stewardship_job", "statuses": prod_check.GOING},
            {"tags": plan, "statuses": ["SUCCESS"]}, None, None])
        self.assertEqual(sent[-1], {"query": prod_check.RELAUNCH_MUTATION, "variables": {"params": {
            "parentRunId": again, "strategy": "ALL_STEPS", "extraTags": [
                {"key": "dagster/retry_on_asset_or_op_failure", "value": "true"},
                {"key": "ecs/task_overrides", "value": "role of lineage_stewardship_job"},
                {"key": "perfectory-platform/launched-by", "value": "launch-run"},
                {"key": "perfectory-platform/operator-reason", "value": "its input is there now"}]}}})
        other = [{"runId": "r8", "jobName": "lineage_stewardship_job", "status": "STARTED"}]
        for why, refused in (("it succeeded", {"failed": [failed | {"status": "SUCCESS"}]}), ("Dagster holds none", {}),
                             ("no run of the plan", {"failed": [failed | {"tags": plan[1:]}]}),
                             ("the lane is going", {"failed": [failed], "going": other}),
                             ("the plan has it already", {"failed": [failed], "today": other}),
                             ("a launch's own argument", {"failed": [failed], "args": args | {"lane": "lineage_stewardship"}}),
                             ("no reason", {"failed": [failed], "args": {"retry": again}}),
                             ("no run's id", {"failed": [failed], "args": args | {"retry": "r1"}})):
            code, _, sent = self.launch(**{"args": args} | refused)
            self.assertEqual(code, prod_check.REFUSED, why)
            self.assertNotIn(prod_check.RELAUNCH_MUTATION, [each["query"] for each in sent], why)
        code, _, _ = self.launch(args, failed=[failed], answer={"__typename": "PythonError", "message": "no"})
        self.assertEqual(code, prod_check.FAILED)

    @unittest.skipIf(importlib.util.find_spec("dagster_graphql") is None, "Dagster is not installed here")
    def test_dagster_s_own_schema_takes_every_text_it_sends(self):
        import graphql
        from dagster_graphql.schema import create_schema

        def texts(value):
            if isinstance(value, str):
                return [value] if value.startswith(("query ", "mutation ")) else []
            return [text for each in value for text in texts(each)] if isinstance(value, tuple) else []

        schema, sent = create_schema().graphql_schema, [
            text for value in vars(prod_check).values() for each in (value.values() if isinstance(value, dict) else (value,))
            for text in texts(each)]
        self.assertIn(prod_check.RELAUNCH_MUTATION, sent)
        for text in sent:
            self.assertEqual(graphql.validate(schema, graphql.parse(text)), [], text)

    def train(self, args, going=(), answer=None, approved=True, open_=(), parent=None):
        sent = []
        training = [{"path": path} for path in prod_check.matching.ASSETS]
        platform = json.loads(json.dumps(CONTRACT))
        if approved:
            platform["checks"]["launch"]["training"] = {"max_cost_usd": 9, "approved": "owner: the January training"}

        def urlopen(request, timeout):
            payload = json.loads(request.data)
            sent.append(payload)
            if payload["query"] == prod_check.RUNS_QUERY:
                return Answer(json.dumps({"data": {"runsOrError": {"__typename": "Runs", "results": list(going)}}}).encode())
            if payload["query"] == prod_check.TRAINING_QUERIES["open"][1]:
                return Answer(json.dumps({"data": {"partitionBackfillsOrError": {
                    "__typename": "PartitionBackfills", "results": list(open_)}}}).encode())
            if payload["query"] == prod_check.TRAINING_QUERIES["one"][1]:
                return Answer(json.dumps({"data": {"partitionBackfillOrError": parent or {
                    "__typename": "PartitionBackfill", "id": payload["variables"]["id"], "status": "COMPLETED_FAILED",
                    "assetSelection": training}}}).encode())
            field = next(field for field, text in prod_check.TRAINING_MUTATIONS.values() if text == payload["query"])
            return Answer(json.dumps({"data": {field: answer or {"__typename": "LaunchBackfillSuccess",
                                                                 "backfillId": "abcdefgh"}}}).encode())

        code, lines = run(["launch-training", json.dumps(args)], clients={"ecs": Ecs()}, urlopen=urlopen, platform=platform)
        return code, lines, sent, platform

    def test_launch_training_backfills_the_three_assets_every_sido_with_the_matching_runs_tags(self):
        code, lines, sent, platform = self.train({"reason": "January national training"})
        self.assertEqual(code, 0)
        runs, _, launch = sent
        self.assertEqual(runs["variables"]["filter"]["tags"],
                         [{"key": prod_check.collect_lane.KIND_TAG, "value": prod_check.matching.KIND}])
        self.assertEqual(launch["query"], prod_check.TRAINING_MUTATIONS["launch"][1])
        params = launch["variables"]["params"]
        self.assertEqual(params["assetSelection"], [{"path": path} for path in prod_check.matching.ASSETS])
        self.assertTrue(params["allPartitions"])
        tags = {tag["key"]: tag["value"] for tag in params["tags"]}
        self.assertLessEqual(prod_check.matching.run_tags(platform).items(), tags.items())
        self.assertEqual(tags["perfectory-platform/operator-reason"], "January national training")
        self.assertEqual(tags["dagster/max_retries"], "1")
        self.assertEqual(tags["dagster/max_runtime"], str(platform["matching"]["run_max_seconds"]))
        self.assertEqual(lines[0]["backfill"], "abcdefgh")

    def test_launch_training_retries_a_backfills_failed_partitions(self):
        code, lines, sent, _ = self.train({"reason": "경기 again", "retry": "abcdefgh"})
        self.assertEqual(code, 0)
        retry = sent[-1]
        self.assertEqual(retry["query"], prod_check.TRAINING_MUTATIONS["retry"][1])
        self.assertEqual((retry["variables"]["params"]["parentRunId"], retry["variables"]["params"]["strategy"]),
                         ("abcdefgh", "FROM_FAILURE"))
        self.assertEqual(lines[0]["retry_of"], "abcdefgh")
        for bad in ("ABCDEFGH", "abc", 7):
            self.assertEqual(self.train({"reason": "x", "retry": bad})[0], prod_check.REFUSED, bad)
        # Another backfill, or none, takes no training role and size: refused before any mutation.
        mutations = {text for _, text in prod_check.TRAINING_MUTATIONS.values()}
        for parent in ({"__typename": "PartitionBackfill", "id": "abcdefgh", "status": "COMPLETED_FAILED",
                        "assetSelection": [{"path": ["collect", "other"]}]},
                       {"__typename": "BackfillNotFoundError", "message": "no"}):
            code, _, sent, _ = self.train({"reason": "x", "retry": "abcdefgh"}, parent=parent)
            self.assertEqual(code, prod_check.REFUSED, parent)
            self.assertFalse(mutations & {payload["query"] for payload in sent})

    def test_launch_training_refuses_without_an_approval_beside_a_training_run_and_a_failed_launch(self):
        mutations = {text for _, text in prod_check.TRAINING_MUTATIONS.values()}
        code, _, sent, _ = self.train({"reason": "x"}, approved=False)
        self.assertEqual((code, sent), (prod_check.REFUSED, []))
        code, _, sent, _ = self.train({"reason": "x"}, going=[{"runId": "r1", "status": "STARTED"}])
        self.assertEqual(code, prod_check.REFUSED)
        self.assertFalse(mutations & {payload["query"] for payload in sent})
        # A training backfill still requested (its runs maybe not launched yet) is going too; another is not.
        requested = {"id": "qwertyui", "status": "REQUESTED",
                     "assetSelection": [{"path": path} for path in prod_check.matching.ASSETS]}
        code, _, sent, _ = self.train({"reason": "x"}, open_=[requested])
        self.assertEqual(code, prod_check.REFUSED)
        self.assertFalse(mutations & {payload["query"] for payload in sent})
        self.assertEqual(self.train({"reason": "x"}, open_=[{**requested, "assetSelection": [{"path": ["other"]}]}])[0], 0)
        self.assertEqual(sent[1]["variables"], {"filters": {"statuses": prod_check.OPEN_BACKFILL}})
        for text in (text for _, text in prod_check.TRAINING_QUERIES.values()):
            self.assertNotRegex(text.lower(), r"mutation|subscription")
        code, _, _, _ = self.train({"reason": "x"}, answer={"__typename": "PythonError", "message": "boom"})
        self.assertNotIn(code, (0, prod_check.REFUSED))
        for _, text in prod_check.TRAINING_MUTATIONS.values():
            self.assertEqual(len(re.findall(r"\bmutation\b", text)), 1)

    def test_launch_run_asks_a_bake_to_verify_the_sido_it_names(self):
        # The launch check (thread 6, 2026-12-19): the run's tag the bake lane reads as VERIFY_SIDO.
        _, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "verify_sido": "28"})
        self.assertIn({"key": prod_check.collect_lane.VERIFY_SIDO_TAG, "value": "28"},
                      sent[-1]["variables"]["params"]["executionMetadata"]["tags"])
        for verify in ("2", "28,11", 28):
            code, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "verify_sido": verify})
            self.assertEqual(code, prod_check.REFUSED, verify)
            self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])

    def test_launch_run_refetches_only_a_lane_that_reads_the_switch(self):
        platform = json.loads(json.dumps(CONTRACT))
        platform["collect"]["lanes"]["lineage_stewardship"] |= {"command": "collect", "environment": {"SOURCE": prod_check.refetch.SOURCE}}
        for given, contract, tagged in ((True, platform, [True]), (False, platform, [False]), (True, None, []), ("1", platform, [])):
            code, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "refetch": given}, platform=contract)
            self.assertEqual(code, 0 if tagged else prod_check.REFUSED)
            self.assertEqual([{"key": prod_check.refetch.TAG, "value": "1"} in payload["variables"]["params"]["executionMetadata"]["tags"]
                              for payload in sent if payload["query"] == prod_check.LAUNCH_MUTATION], tagged)

    def test_a_count_reads_no_post_and_does_not_spend_the_day(self):
        lane, tag = "industrial_land_sale_notice_kicox_collect", {"key": prod_check.collect_lane.COUNT_ONLY_TAG, "value": "1"}
        self.assertEqual(prod_check.collect_lane.attended_environment(prod_check.collect_lane.contract()["collect"]["lanes"][lane], {tag["key"]: "1"}),
                         {"FOUNDATION_PLATFORM_COLLECT_COUNT_ONLY": "1"})
        for tags, code in (([tag], 0), ([], prod_check.REFUSED)):
            today = [{"runId": "r7", "jobName": f"{lane}_job", "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0, "tags": tags}]
            self.assertEqual(self.launch({"lane": lane, "reason": "x"}, today=today, jobs=(f"{lane}_job",))[0], code)
        # Counts have a number of their own, so they never fill the page of runs a real one is looked for in.
        limit = CHECKS["launch"]["whole_per_day"]
        counts = [dict(today[0], tags=[tag])] * limit["counted"]
        for given, code in ((True, prod_check.REFUSED), (False, 0)):
            got, _, sent = self.launch({"lane": lane, "reason": "x", "count_only": given}, today=counts, jobs=(f"{lane}_job",))
            self.assertEqual(got, code)
            asked = [payload["variables"]["limit"] for payload in sent if "tags" in payload["variables"].get("filter", {})]
            self.assertEqual(asked, [limit["succeeded"] + limit["failed"] + limit["counted"] + 1])
        for name, given, tagged in ((lane, True, [True]), (lane, False, [False]), (lane, "1", []), ("legal_dong_code_current", True, [])):
            code, _, sent = self.launch({"lane": name, "reason": "x", "count_only": given}, jobs=(f"{lane}_job",))
            self.assertEqual(code, 0 if tagged else prod_check.REFUSED)
            self.assertEqual([tag in payload["variables"]["params"]["executionMetadata"]["tags"]
                              for payload in sent if payload["query"] == prod_check.LAUNCH_MUTATION], tagged)

    def test_a_bake_is_launched_here_only_to_verify(self):
        # A bake starts by its inputs: a launch of it here must name the 시도 it verifies.
        platform = json.loads(json.dumps(CONTRACT))
        platform["collect"]["lanes"]["lineage_stewardship"]["command"] = prod_check.collect_lane.BAKE_COMMAND
        code, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x"}, platform=platform)
        self.assertEqual(code, prod_check.REFUSED)
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        code, _, _ = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "verify_sido": "28"},
                                 platform=platform)
        self.assertEqual(code, 0)
        # One 시군구 is a smaller check of the same kind; anything else is no area.
        code, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "verify_sido": "28110"},
                                    platform=platform)
        self.assertEqual(code, 0)
        self.assertIn({"key": prod_check.collect_lane.VERIFY_SIDO_TAG, "value": "28110"},
                      sent[-1]["variables"]["params"]["executionMetadata"]["tags"])
        for area in ("281", "2811", "281100"):
            self.assertEqual(self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x", "verify_sido": area},
                                         platform=platform)[0], prod_check.REFUSED, area)

    def test_a_bake_whose_entry_says_so_is_started_whole(self):
        lane, forced = "by_pnu_court_auction_bake", prod_check.collect_lane.FULL_BAKE_REASON_TAG
        platform = json.loads(json.dumps(CONTRACT))
        platform["checks"]["launch"]["lanes"][lane] = {"scope": "whole", "bakes": True, "max_cost_usd": 0.03, "approved": "x"}
        for given, tag in (({}, "a new generation"), ({"verify_sido": "36"}, None)):
            code, _, sent = self.launch({"lane": lane, "reason": "a new generation", **given}, platform=platform,
                                        jobs=(f"{lane}_job",))
            self.assertEqual(code, 0, given)
            tags = {each["key"]: each["value"] for each in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
            self.assertEqual(tags.get(forced), tag, given)
        # One whose entry does not is verified alone, as before.
        del platform["checks"]["launch"]["lanes"][lane]["bakes"]
        code, _, sent = self.launch({"lane": lane, "reason": "x"}, platform=platform, jobs=(f"{lane}_job",))
        self.assertEqual((code, sent), (prod_check.REFUSED, []))

    def test_a_by_pnu_lane_is_rolled_back_only_to_a_state_its_dry_run_named(self):
        # Any bake lane, listed or not; a dry run unless told otherwise.
        lane, key = "by_pnu_parcel_energy_bake", "serving/parcels/energy/by-pnu/manifest-history/x.json"
        back = prod_check.by_pnu_rollback
        self.assertNotIn(lane, CHECKS["launch"]["lanes"])
        args = {"lane": lane, "job": "rollback", "reason": "bad publish"}
        spent = [{"runId": "r7", "jobName": f"{lane}_rollback", "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0, "tags": []}]
        for given, config in (({"to": "previous"}, {"to": "previous", "dry_run": True}),
                              ({"to": key, "dry_run": False}, {"to": key, "dry_run": False}),
                              ({"to": "release", "dry_run": False}, {"to": "release", "dry_run": False})):
            code, _, sent = self.launch({**args, **given}, today=spent, jobs=(f"{lane}_rollback",))
            self.assertEqual(code, 0, given)
            params = sent[-1]["variables"]["params"]
            self.assertEqual(params["selector"]["jobName"], f"{lane}_rollback")
            self.assertEqual(params["runConfigData"], {"ops": {f"{lane}_roll_back": {"config": {**config, "reason": "bad publish"}}}})
            tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
            self.assertEqual((tags["dagster/max_retries"], tags["ecs/task_overrides"]), ("0", f"role of {lane}_rollback"))
            self.assertIn("dagster/max_runtime", tags)
        for refused in ({}, {"to": ""}, {"to": "previous", "dry_run": False}, {"to": key, "dry_run": "no"},
                        {"to": key, "sido": "28"}, {"to": key, "verify_sido": "28"},
                        {"to": key, "lane": "lineage_stewardship"}, {"to": key, "job": "job", "lane": "by_pnu_parcel_bake"}):
            code, _, sent = self.launch({**args, **refused}, jobs=(f"{lane}_rollback",))
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)
        self.assertEqual(back.launch_entry(lane, {"job": "job"}, CONTRACT), None)

    def test_a_lane_s_readers_are_taken_back_by_a_run_with_that_lane_s_role(self):
        lane, job = "gold_place_id_versions_build", prod_check.table_release.JOB
        args = {"lane": lane, "job": "release", "to": "before", "reason": "a wrong edition"}
        jobs = {"jobs": (f"{lane}_job", job)}
        for to in ("before", "newest"):
            code, lines, sent = self.launch({**args, "to": to}, **jobs)
            self.assertEqual((code, lines[-1]["ok"]), (0, True))
            params = sent[-1]["variables"]["params"]
            self.assertEqual((params["selector"]["jobName"], params["runConfigData"]),
                             (job, {"ops": {"table_release_move": {"config": {"lane": lane, "to": to}}}}))
            tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
            self.assertEqual((tags["ecs/task_overrides"], tags["dagster/max_retries"], tags["perfectory-platform/operator-reason"]),
                             (f"role of {lane}_job", "0", "a wrong edition"))
            self.assertGreater(int(tags["dagster/max_runtime"]), 600, "it reads every table of the set")
        self.assertEqual([each["variables"]["filter"]["pipelineName"] for each in sent[:2]], [f"{lane}_job", job])
        going = [{"runId": "r8", "jobName": f"{lane}_job", "status": "STARTED"}]
        self.assertEqual(self.launch(args, going=going, **jobs)[0], prod_check.REFUSED, "its end moves the same mark")
        for refused in ({"to": "previous"}, {"to": None}, {"lane": "onbid_public_auction_collect"}, {"lane": "no_such_lane"},
                        {"approved": True}, {"reason": ""}):
            code, _, sent = self.launch({**args, **refused}, **jobs)
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_the_edition_file_is_written_by_hand_only_by_its_lane_and_only_to_what_a_dry_run_named(self):
        lane = CONTRACT["collect"]["serving_edition_lane"]
        args = {"lane": lane, "job": "rollback", "reason": "the switch was wrong"}
        for given in ({"to": "first_edition"}, {"to": "first_edition", "dry_run": False}, {"to": "previous_edition"},
                      {"to": "209912-123", "dry_run": False}, {"to": "release_edition", "dry_run": False}):
            code, _, sent = self.launch({**args, **given}, jobs=(f"{lane}_rollback",))
            self.assertEqual(code, 0, given)
            self.assertEqual(sent[-1]["variables"]["params"]["runConfigData"],
                             {"ops": {f"{lane}_roll_back": {"config": {"dry_run": True, **given, "reason": "the switch was wrong"}}}})
        for refused in ({"to": "previous_edition", "dry_run": False}, {"to": "first_edition", "lane": "by_pnu_building_bake"},
                        {"to": "209912-123", "lane": "by_pnu_building_bake"},
                        {"to": "release_edition", "lane": "by_pnu_building_bake"}):
            code, _, sent = self.launch({**args, **refused}, jobs=(f"{lane}_rollback", "by_pnu_building_bake_rollback"))
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_one_prefix_of_a_tile_lane_is_baked_twice_in_a_day(self):
        # Coordinator 2026-12-25: the second bake of the same rows must bake nothing, so the day's limit does not count it.
        for lane, prefix in (("parcel_tile_bake", "36"), ("zoning_tile_bake", "UQ99"), ("admin_tile_bake", "all")):
            job = f"{lane}_prefixes"
            args = {"lane": lane, "job": "prefixes", "prefix": prefix, "reason": "same rows twice"}
            spent = [{"runId": "r7", "jobName": job, "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0, "tags": []}]
            code, _, sent = self.launch(args, today=spent, jobs=(job,))
            self.assertEqual(code, 0, lane)
            params = sent[-1]["variables"]["params"]
            self.assertEqual((params["selector"]["jobName"], params["runConfigData"]), (job, {}))
            tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
            self.assertEqual((tags[prod_check.PARTITION_TAG], tags["dagster/max_retries"]), (prefix, "0"))
            self.assertEqual(tags["dagster/max_runtime"], str(prod_check.collect_lane.run_seconds(CONTRACT, lane, 0.1)))
            for refused in ({"prefix": ""}, {"prefix": "36,11"}, {"prefix": 36}, {"sido": "36"}, {"approved": True},
                            {"job": "address"}, {"lane": "lineage_stewardship"}):
                code, _, sent = self.launch({**args, **refused}, jobs=(job, f"{lane}_address"))
                self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_one_sido_of_a_bake_is_baked_and_not_published(self):
        lane = "by_pnu_unit_price_bake"
        args = {"lane": lane, "prefix": "36", "reason": "its first bake here"}
        code, _, sent = self.launch(args, jobs=(f"{lane}_job",))
        self.assertEqual(code, 0)
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertEqual(prod_check.collect_lane.attended_environment({"env_prefix": "X"}, tags),
                         {"X_FORCE_FULL_REASON": "its first bake here", "X_PREFIXES": "36"})
        self.assertEqual(tags["dagster/max_runtime"], str(prod_check.collect_lane.run_seconds(CONTRACT, lane, 0.1)))
        # Without a 시도, or with anything that would bake more, it is not launched here.
        for refused in ({"prefix": ""}, {"prefix": "36,11"}, {"prefix": "36110"}, {"prefix": 36}, {"approved": True},
                        {"verify_sido": "36"}, {"job": "job"}, {"lane": "gold_place_id_versions_build"}):
            code, _, sent = self.launch({**args, **refused}, jobs=(f"{lane}_job",))
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_a_lane_by_edition_is_launched_step_by_step(self):
        lane = "silver_refresh_real_estate_broker_office"
        jobs = tuple(f"{lane}_{step}" for step in ("editions", "exports", "job"))
        args = {"lane": lane, "reason": "rebuild it as the approved plan would", "approved": True}
        for given in ({"job": "editions"}, {"job": "exports", "edition": "20990101"},
                      {"job": "exports", "edition": "20990101n20990228n00012"}, {"job": "job"}):
            code, _, sent = self.launch({**args, **given}, jobs=jobs)
            self.assertEqual(code, 0, given)
            params = sent[-1]["variables"]["params"]
            self.assertEqual(params["selector"]["jobName"], f"{lane}_{given['job']}")
            tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
            self.assertEqual(tags.get(prod_check.PARTITION_TAG), given.get("edition"))
            # An edition's export is held beside its own runs alone, going and of the day.
            asked = [call["variables"]["filter"].get("tags", []) for call in sent if call["query"] == prod_check.RUNS_QUERY]
            own = {"key": prod_check.PARTITION_TAG, "value": given.get("edition")}
            self.assertEqual([own in tags for tags in asked], ["edition" in given] * 2, given)
        # The lane's own job alone would commit nothing and call it done; an export is of one named edition.
        for refused in ({}, {"job": "exports"}, {"job": "exports", "edition": "2099"}, {"job": "exports", "edition": 20990101},
                        {"job": "exports", "edition": "20990101n"}, {"job": "exports", "edition": "20990101n20990228n12"},
                        {"job": "job", "edition": "20990101"}, {"job": "editions", "edition": None}, {"job": "other"},
                        {"lane": "legal_dong_code_current", "edition": "20990101"}):
            code, _, sent = self.launch({**args, **refused}, jobs=jobs)
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_older_editions_are_set_under_the_held_ones_only_by_a_run_that_names_them(self):
        tag, by_month = prod_check.collect_lane.PAST_EDITIONS_TAG, "silver_refresh_building_register_sub_parcel"
        by_day = "silver_refresh_real_estate_broker_office"
        for args, named in (({"lane": by_month}, ["209904", "209905"]), ({"lane": by_day, "job": "editions"}, ["20990401"]),
                            ({"lane": by_day, "job": "job"}, ["20990401"]), ({"lane": by_month}, None)):
            jobs = (f"{args['lane']}_{args.get('job', 'job')}",)
            given = {**args, "reason": "the months before it", **({"past_editions": named} if named else {})}
            code, _, sent = self.launch(given, jobs=jobs)
            self.assertEqual(code, 0, given)
            tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
            self.assertEqual(tags.get(tag), ",".join(named) if named else None)
            self.assertEqual(prod_check.collect_lane.attended_environment({"env_prefix": "X"}, tags),
                             {"X_PAST_EDITIONS": ",".join(named)} if named else {})
        for refused in ({"lane": by_month, "past_editions": []}, {"lane": by_month, "past_editions": "209904"},
                        {"lane": by_month, "past_editions": ["20990401"]}, {"lane": by_day, "job": "editions", "past_editions": ["209904"]},
                        {"lane": by_day, "job": "editions", "past_editions": ["20990401n20990430n00012"]},
                        {"lane": by_day, "job": "exports", "edition": "20990401", "past_editions": ["20990401"]},
                        {"lane": "legal_dong_code_current", "past_editions": ["209904"]}):
            code, _, sent = self.launch({"reason": "x", **refused}, jobs=(f"{refused['lane']}_job",))
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_one_provider_file_is_received_without_a_plan(self):
        lane, release = "vworld_dataset_sweep", "20991231DS99991-997-20990403"
        job = f"{lane}_files_job"
        args = {"lane": lane, "job": "files_job", "release": release, "reason": "read one file of the past first"}
        for added in ("AddDynamicPartitionSuccess", "DuplicateDynamicPartitionError"):
            code, _, sent = self.launch(args, jobs=(job,), added=added)
            self.assertEqual(code, 0, added)
            add, launched = sent[-2:]
            self.assertEqual((add["query"], add["variables"]), (prod_check.ADD_PARTITION_MUTATION, {
                "repository": {"repositoryLocationName": "location-0", "repositoryName": "__repository__"},
                "set": f"{lane}_files", "partition": release}))
            params = launched["variables"]["params"]
            self.assertEqual(params["selector"]["jobName"], job)
            tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
            self.assertEqual((tags[prod_check.PARTITION_TAG], tags["dagster/max_retries"]), (release, "0"))
            self.assertIn("dagster/max_runtime", tags)
        code, _, sent = self.launch(args, jobs=(job,), added="UnauthorizedError")
        self.assertEqual((code, sent[-1]["query"]), (prod_check.FAILED, prod_check.ADD_PARTITION_MUTATION))
        for refused in ({"release": f"{release},x"}, {"release": 7}, {"job": "job"}, {"approved": True}, {"sido": "36"},
                        {"lane": "juso_electronic_map"}):
            code, _, sent = self.launch({**args, **refused}, jobs=(job,))
            self.assertEqual((code, sent), (prod_check.REFUSED, []), refused)

    def test_the_files_a_plan_added_are_received_in_one_run_once_approved(self):
        lane, first, last = "building_hub_bulk_sweep", "OPN209912200000000001", "OPN209912200000000055"
        job = f"{lane}_files_job"
        args = {"lane": lane, "job": "files_job", "release": first, "last_release": last, "reason": "the month's files"}
        platform = json.loads(json.dumps(CONTRACT))
        files = platform["checks"]["launch"]["files"]
        files["range"].pop("approved", None)
        code, _, sent = self.launch(args, jobs=(job,), platform=platform)
        self.assertEqual((code, sent), (prod_check.REFUSED, []))
        files["range"]["approved"] = "owner 2099-01-01"
        code, _, sent = self.launch(args, jobs=(job,), platform=platform)
        self.assertEqual(code, 0)
        self.assertNotIn(prod_check.ADD_PARTITION_MUTATION, [each["query"] for each in sent])
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertEqual([tags[key] for key in prod_check.PARTITION_RANGE_TAGS], [first, last])
        self.assertNotIn(prod_check.PARTITION_TAG, tags)
        self.assertEqual(tags["dagster/max_runtime"], str(prod_check.collect_lane.run_seconds(
            platform, lane, files["range"]["max_cost_usd"])))
        code, _, sent = self.launch({**args, "last_release": "OPN 55"}, jobs=(job,), platform=platform)
        self.assertEqual((code, sent), (prod_check.REFUSED, []))

    def test_the_launch_check_launches_a_verifying_lane_for_its_one_sido_once_approved(self):
        # Coordinator 2026-12-19: after January's builds and bakes every verifying lane runs once for one 시도
        # (checks.acceptance), the lanes checks.launch.lanes does not name only once the owner approved it.
        platform = json.loads(json.dumps(CONTRACT))
        verifying = next(entry for entry in platform["collect"]["lanes"].values()
                         if entry.get("command") == prod_check.collect_lane.BAKE_COMMAND)
        platform["collect"]["lanes"]["other"] = verifying
        sido = platform["checks"]["acceptance"]["sido"]
        args = {"lane": "other", "reason": "launch check", "verify_sido": sido}
        code, _, sent = self.launch(args, platform=platform)
        self.assertEqual(code, prod_check.REFUSED)
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        platform["checks"]["acceptance"]["approved"] = "owner 2027-01-02"
        code, _, sent = self.launch(args, platform=platform)
        self.assertEqual(code, 0)
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertEqual(tags[prod_check.collect_lane.VERIFY_SIDO_TAG], sido)
        self.assertEqual(tags["dagster/max_runtime"], str(prod_check.collect_lane.run_seconds(
            platform, "other", platform["checks"]["acceptance"]["max_cost_usd"])))
        # Another 시도, a lane that verifies nothing, or no lane at all is no launch check.
        for refused in ({**args, "verify_sido": "11"}, {**args, "lane": "legal_dong_code_current_x"},
                        {**args, "lane": ["other"]}):
            self.assertEqual(self.launch(refused, platform=platform)[0], prod_check.REFUSED, refused)
        platform["collect"]["lanes"]["other"] = {**verifying, "command": "run-gold-versions"}
        self.assertEqual(self.launch(args, platform=platform)[0], prod_check.REFUSED)

    def test_launch_run_runs_one_partition_of_a_partitioned_lane(self):
        platform = json.loads(json.dumps(CONTRACT))
        platform["checks"]["launch"]["lanes"]["lineage_stewardship"] = {"scope": "partition"}
        code, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "28", "reason": "shadow"}, platform=platform)
        self.assertEqual(code, 0)
        params = sent[-1]["variables"]["params"]
        self.assertEqual(params["runConfigData"], {})
        self.assertIn({"key": prod_check.PARTITION_TAG, "value": "28"}, params["executionMetadata"]["tags"])
        self.assertNotIn("dagster/max_runtime", {tag["key"] for tag in params["executionMetadata"]["tags"]})
        self.assertEqual(self.launch({"lane": "lineage_stewardship", "reason": "national"}, platform=platform)[0],
                         prod_check.REFUSED)
        # An approved cost bounds a partition's run as it does a whole lane's.
        platform["checks"]["launch"]["lanes"]["lineage_stewardship"] = {"scope": "partition", "max_cost_usd": 0.1,
                                                                         "approved": "one 시도"}
        _, _, sent = self.launch({"lane": "lineage_stewardship", "sido": "28", "reason": "shadow"}, platform=platform)
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertEqual(tags["dagster/max_retries"], "0")
        self.assertEqual(tags["dagster/max_runtime"], str(prod_check.whole_run_seconds(
            "lineage_stewardship", platform["checks"]["launch"]["lanes"]["lineage_stewardship"], platform)))

    def test_launch_run_builds_several_partitions_of_a_partitioned_lane_in_one_run_at_its_cost(self):
        platform = json.loads(json.dumps(CONTRACT))
        lanes, codes = platform["checks"]["launch"]["lanes"], platform["collect"]["sido_partitions"]["codes"]
        lanes["lineage_stewardship"] = {"scope": "partition", "max_cost_usd": 0.1, "approved": "every 시도"}
        args = {"lane": "lineage_stewardship", "sido": codes[0], "last_sido": codes[-1], "reason": "every one"}
        code, _, sent = self.launch(args, platform=platform)
        self.assertEqual(code, 0)
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertLessEqual(prod_check.collect_lane.every_sido(platform).items(), tags.items())
        self.assertNotIn(prod_check.PARTITION_TAG, tags)
        self.assertEqual(tags["dagster/max_runtime"], str(prod_check.whole_run_seconds(
            "lineage_stewardship", lanes["lineage_stewardship"], platform)))
        for wrong in ({"sido": codes[-1], "last_sido": codes[0]}, {"last_sido": codes[0]}, {"last_sido": "99"},
                      {"sido": "99"}, {"last_sido": [codes[-1]]}):
            self.assertEqual(self.launch({**args, **wrong}, platform=platform)[0], prod_check.REFUSED, wrong)
        for entry in ({"scope": "partition"}, {"scope": "sido"}):
            lanes["lineage_stewardship"] = entry
            self.assertEqual(self.launch(args, platform=platform)[0], prod_check.REFUSED, entry)

    def test_launch_run_refuses_a_national_run_an_unlisted_lane_and_a_second_run(self):
        for args in ({"lane": "lineage_stewardship", "reason": "x"},
                     {"lane": "lineage_stewardship", "sido": "", "reason": "x"},
                     {"lane": "lineage_stewardship", "sido": "1", "reason": "x"},
                     {"lane": "lineage_stewardship", "sido": "11,26", "reason": "x"},
                     {"lane": "lineage_stewardship", "sido": 36, "reason": "x"},
                     {"lane": "lineage_derive", "sido": "36", "reason": "x"},
                     {"lane": "gold_parcel_boundary_served_versions_build", "sido": "36", "reason": "x"},
                     {"lane": "lineage_stewardship", "sido": "36", "reason": " "},
                     {"lane": "lineage_stewardship", "sido": "36", "reason": "a\nb"},
                     {"lane": "lineage_stewardship", "sido": "36", "reason": "x", "approved": "yes"},
                     {"lane": "lineage_stewardship", "sido": "36", "reason": "x", "tags": {}},
                     {"lane": "legal_dong_code_current", "sido": "36", "reason": "x"}):
            code, lines, sent = self.launch(args)
            self.assertEqual(code, prod_check.REFUSED, args)
            self.assertIn("refused", lines[-1], args)
            self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent], args)
        code, lines, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x"},
                                        going=[{"runId": "r1", "jobName": "lineage_stewardship_job", "status": "STARTED",
                                                "startTime": 1.0, "endTime": None, "tags": []}])
        self.assertEqual(code, prod_check.REFUSED)
        self.assertIn("r1", lines[-1]["refused"])
        self.assertEqual(len(sent), 1)
        # A job no repository or two hold, and a launch Dagster turns down, are unfinished.
        self.assertEqual(self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x"}, holders=2)[0], prod_check.FAILED)
        # A job Dagster lists without its run tags would run as the default role (2026-12-18).
        code, lines, sent = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x"}, tagged=False)
        self.assertEqual(code, prod_check.FAILED)
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        code, lines, _ = self.launch({"lane": "lineage_stewardship", "sido": "36", "reason": "x"},
                                     answer={"__typename": "PythonError", "message": "boom"})
        self.assertEqual(code, prod_check.FAILED)
        self.assertIn("PythonError boom", lines[-1]["unfinished"])

    def test_a_run_held_to_its_cost_keeps_the_task_its_job_asks_for(self):
        contract = prod_check.collect_lane.contract()
        tags = prod_check.held_to_its_cost(privacy.run_tags(contract), "privacy_erasure", contract["checks"]["launch"]["jobs"]["privacy_erasure"],
                                           contract)
        self.assertEqual(sorted(json.loads(tags["ecs/run_task_kwargs"])), ["capacityProviderStrategy", "taskDefinition"])

    def test_launch_run_runs_an_approved_whole_lane_once_a_day_within_its_cost(self):
        code, lines, sent = self.launch({"lane": "legal_dong_code_current", "reason": "first fill", "approved": True})
        self.assertEqual(code, 0)
        going, _, today, launch = sent
        self.assertEqual(today["variables"]["filter"], {"pipelineName": "legal_dong_code_current_job",
                                                        "tags": [prod_check.LAUNCHED_BY], "updatedAfter": 1_000_000.0 - 86400})
        self.assertEqual(today["variables"]["limit"], 8)
        tags = {tag["key"]: tag["value"] for tag in launch["variables"]["params"]["executionMetadata"]["tags"]}
        # 0.01 USD at the small size (0.25 vCPU, 1 GB) on-demand: about 45 minutes.
        self.assertEqual(tags["dagster/max_runtime"], "2686")
        self.assertEqual(tags["dagster/max_retries"], "0")
        self.assertEqual(json.loads(tags["ecs/run_task_kwargs"]),
                         {"capacityProviderStrategy": [{"capacityProvider": "FARGATE", "weight": 1}]},
                         "a run nothing retries is not on Spot")
        self.assertNotIn(prod_check.PARTITION_TAG, tags)
        self.assertEqual(launch["variables"]["params"]["runConfigData"], {})
        self.assertEqual(tags["perfectory-platform/approved-national"], "first fill")
        self.assertEqual(tags[prod_check.CODE_VERSION_TAG], "v2", "the job's own assets' version, not another job's")
        succeeded_under = [{"runId": "r7", "jobName": "legal_dong_code_current_job", "status": "SUCCESS",
                            "startTime": 1.0, "endTime": 2.0, "tags": [{"key": prod_check.CODE_VERSION_TAG, "value": "v2"}]}]
        code, lines, sent = self.launch({"lane": "legal_dong_code_current", "reason": "again"}, today=succeeded_under)
        self.assertEqual(code, prod_check.REFUSED)
        self.assertIn("r7", lines[-1]["refused"])
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        # 2026-12-26: a run launched without `approved` was held for its new code, succeeded in seconds having built
        # nothing, and the approved run after it was refused for a day. 2026-12-29: so did one whose input held no rows.
        for nothing_built in ({"held": ("r7",)}, {"waited": ("r7",)}):
            code, _, sent = self.launch({"lane": "legal_dong_code_current", "reason": "again", "approved": True},
                                        today=succeeded_under, **nothing_built)
            self.assertEqual(code, 0, nothing_built)
            self.assertIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        # Coordinator 2026-12-18: the day limits a version's repeat runs, never the build of a new version; a run that
        # names no version (launched before the tag) is no run of this one.
        for earlier in ("v1", None):
            run = dict(succeeded_under[0], tags=[] if earlier is None else [{"key": prod_check.CODE_VERSION_TAG, "value": earlier}])
            code, _, sent = self.launch({"lane": "legal_dong_code_current", "reason": "new code"}, today=[run])
            self.assertEqual(code, 0, earlier)
            self.assertIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        # A job whose assets carry no code version spends its day on any run that succeeded.
        code, _, _ = self.launch({"lane": "legal_dong_code_current", "reason": "again"}, version=None,
                                 today=[dict(succeeded_under[0], tags=[])])
        self.assertEqual(code, prod_check.REFUSED)

    def test_launch_run_accepts_the_rows_of_the_lane_s_tables_for_that_run_alone(self):
        table = "silver.legal_dong_code_current"
        asked = {"lane": "legal_dong_code_current", "reason": "the source dropped them", "approved": True}
        code, lines, sent = self.launch({**asked, "rows": {table: [6041, 3307]}})
        self.assertEqual(code, 0, lines)
        tags = {tag["key"]: tag["value"] for tag in sent[-1]["variables"]["params"]["executionMetadata"]["tags"]}
        self.assertEqual(prod_check.collect_lane.accepted_rows(tags), {table: [6041, 3307]})
        _, _, sent = self.launch(asked)
        self.assertNotIn(prod_check.collect_lane.ACCEPTED_ROWS_TAG, json.dumps(sent[-1]))
        for rows in ({}, [], {table: 3307}, {table: [6041]}, {table: ["6041", 3307]}, {table: [True, 3307]},
                     {table: [6041, -1]}, {"silver.of_another_lane": [2, 1]}):
            code, lines, sent = self.launch({**asked, "rows": rows})
            self.assertEqual(code, prod_check.REFUSED, rows)
            self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent], rows)

    def test_a_rehearsal_which_commits_nothing_has_three_runs_a_day(self):
        job = "gold_building_profile_versions_build_rehearsal"
        platform = json.loads(json.dumps(CONTRACT))
        platform["checks"]["launch"]["lanes"]["gold_building_profile_versions_build"] = {
            "scope": "whole", "jobs": ["rehearsal"], "max_cost_usd": 0.1, "approved": "synthetic"}
        for before, launched in ((2, True), (3, False)):
            today = [{"runId": f"r{n}", "jobName": job, "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0, "tags": []}
                     for n in range(before)]
            code, _, sent = self.launch({"lane": "gold_building_profile_versions_build", "job": "rehearsal", "approved": True,
                                         "reason": "compare"}, today=today, jobs=[job], platform=platform)
            self.assertEqual(code == 0, launched, before)
            self.assertEqual(prod_check.LAUNCH_MUTATION in [payload["query"] for payload in sent], launched, before)

    def test_a_lane_whose_whole_is_several_runs_has_them_in_a_day(self):
        job, allowed = "complex_document_facts_job", CHECKS["launch"]["lanes"]["complex_document_facts"]["per_day"]["succeeded"]
        for before, launched in ((allowed - 1, True), (allowed, False)):
            today = [{"runId": f"r{n}", "jobName": job, "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0,
                      "tags": [{"key": prod_check.CODE_VERSION_TAG, "value": "v2"}]} for n in range(before)]
            code, _, _ = self.launch({"lane": "complex_document_facts", "reason": "the next 360"}, today=today, jobs=[job])
            self.assertEqual(code == 0, launched, before)

    def test_a_whole_lane_whose_entry_says_so_is_tried_on_one_sido_first(self):
        lane, jobs = "parcel_places_sync", ["parcel_places_sync_job"]
        code, _, sent = self.launch({"lane": lane, "sido": "36", "reason": "one first"}, jobs=jobs)
        self.assertEqual(code, 0)
        params = sent[-1]["variables"]["params"]
        self.assertEqual(params["runConfigData"], {"ops": {lane: {"config": {"sido": "36"}}}})
        self.assertIn("dagster/max_runtime", {tag["key"] for tag in params["executionMetadata"]["tags"]})
        code, _, sent = self.launch({"lane": lane, "reason": "then the country"}, jobs=jobs)
        self.assertEqual((code, sent[-1]["variables"]["params"]["runConfigData"]), (0, {}))
        for wrong in ("", "1", "11,26", 36):
            code, _, sent = self.launch({"lane": lane, "sido": wrong, "reason": "x"}, jobs=jobs)
            self.assertEqual((code, sent), (prod_check.REFUSED, []), wrong)

    def test_the_closing_lane_is_told_one_thing_which_no_tag_names(self):
        job, sale = "public_closing_job", {"cltr_mng_no": "9999-1"}
        code, output, sent = self.launch({"lane": "public_closing", "close": sale, "reason": "asked"}, jobs=[job])
        params = sent[-1]["variables"]["params"]
        self.assertEqual((code, json.loads(params["runConfigData"]["ops"]["public_closing"]["config"]["request"])),
                         (0, {"close": sale}))
        tags = {tag["key"]: tag["value"] for tag in params["executionMetadata"]["tags"]}
        self.assertEqual(tags[prod_check.collect_lane.APPROVED_TAG], "asked")
        self.assertNotIn("9999-1", json.dumps(tags) + str(output))
        for wrong in ({"close": sale, "open": sale}, {"close": {}}, {"close": "9999-1"}, {"open": {"case": "9999-1"}},
                      {"open": {"cltr_mng_no": 1}}):
            code, _, sent = self.launch({"lane": "public_closing", "reason": "asked"} | wrong, jobs=[job])
            self.assertEqual((code, sent), (prod_check.REFUSED, []), wrong)
        code, _, _ = self.launch({"lane": "deals_sync", "close": sale, "reason": "asked"}, jobs=["deals_sync_job"])
        self.assertEqual(code, prod_check.REFUSED)

    def test_a_person_looks_at_an_edition_takes_it_back_or_lets_it_go(self):
        lane, jobs = "serving_edition_switch", ["serving_edition_switch_job"]
        former = {"dataset": "parcel", "list": f"{'0' * 64}-20990101T000000Z"}
        for word, thing, told in (("rehearse", True, None), ("let_go", True, None), ("back_to_edition", "7", "7"),
                                  ("back_to_list", former, former)):
            code, _, sent = self.launch({"lane": lane, "reason": "asked", word: thing}, jobs=jobs)
            self.assertEqual(code, 0, word)
            config = sent[-1]["variables"]["params"]["runConfigData"]["ops"][lane]["config"]
            self.assertEqual(json.loads(config["request"]), {word: told})
        for wrong in ({"rehearse": True, "let_go": True}, {"let_go": False}, {"back_to_edition": ""},
                      {"back_to_list": "parcel"}):
            code, _, sent = self.launch({"lane": lane, "reason": "asked"} | wrong, jobs=jobs)
            self.assertEqual((code, sent), (prod_check.REFUSED, []), wrong)
        code, _, _ = self.launch({"lane": "deals_sync", "rehearse": True, "reason": "asked"}, jobs=["deals_sync_job"])
        self.assertEqual(code, prod_check.REFUSED)

    def test_an_entry_of_some_tables_asks_dagster_for_those_tables_alone(self):
        for lane, chosen in (("silver_refresh_hub_lane_family", [
                {"path": ["iceberg", "silver", "building_register_closed_main"]},
                {"path": ["iceberg", "silver", "building_register_sewage_facility"]}]), ("legal_dong_code_current", None)):
            code, _, sent = self.launch({"lane": lane, "reason": "the new tables"}, jobs=[f"{lane}_job"])
            self.assertEqual(code, 0, lane)
            selector = sent[-1]["variables"]["params"]["selector"]
            self.assertEqual((selector["jobName"], selector.get("assetSelection")), (f"{lane}_job", chosen))

    def test_an_entry_s_job_launches_that_job_of_the_lane(self):
        platform = json.loads(json.dumps(CONTRACT))
        platform["checks"]["launch"]["lanes"]["legal_dong_code_current"]["jobs"] = ["address", "manifest"]
        code, _, sent = self.launch({"lane": "legal_dong_code_current", "reason": "readdress"}, platform=platform)
        self.assertEqual(sent[0]["variables"]["filter"]["pipelineName"], "legal_dong_code_current_address")
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent], "the stub lists no such job")
        self.assertNotEqual(code, 0)
        _, _, sent = self.launch({"lane": "legal_dong_code_current", "job": "manifest", "reason": "publish"}, platform=platform)
        self.assertEqual(sent[0]["variables"]["filter"]["pipelineName"], "legal_dong_code_current_manifest")
        for job in ("release", 1, None):
            code, lines, sent = self.launch({"lane": "legal_dong_code_current", "job": job, "reason": "x"}, platform=platform)
            self.assertEqual((code, sent), (prod_check.REFUSED, []), job)

    def test_a_failed_whole_run_is_retried_and_the_fourth_failure_is_refused(self):
        # Coordinator 2026-12-18: the day counts the runs that succeeded; a failed one does not spend it.
        def runs(*statuses):
            return [{"runId": f"r{n}", "jobName": "legal_dong_code_current_job", "status": status, "startTime": 1.0,
                     "endTime": 2.0, "tags": []} for n, status in enumerate(statuses)]

        code, _, sent = self.launch({"lane": "legal_dong_code_current", "reason": "again"}, today=runs("FAILURE"))
        self.assertEqual(code, 0)
        self.assertIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        code, lines, sent = self.launch({"lane": "legal_dong_code_current", "reason": "again"},
                                        today=runs("FAILURE", "CANCELED", "FAILURE"))
        self.assertEqual(code, prod_check.REFUSED)
        self.assertIn("failed here 3 times", lines[-1]["refused"])
        self.assertNotIn(prod_check.LAUNCH_MUTATION, [payload["query"] for payload in sent])
        self.assertEqual(CHECKS["launch"]["whole_per_day"]["failed"], 3)

    def test_every_launchable_lane_is_a_lane_with_a_scope_and_a_whole_one_an_approved_cost(self):
        for lane, entry in CHECKS["launch"]["lanes"].items():
            self.assertIn(lane, CONTRACT["collect"]["lanes"], lane)
            self.assertIn(entry["scope"], ("sido", "partition", "whole"), lane)
            # A versions build that commits a 시도 at a time runs the 시도 its run names, and no other lane does: launched
            # as the other kind, its run ends before it reads.
            cut = prod_check.collect_lane.cut_into_sido(lane, CONTRACT["collect"]["lanes"][lane])
            self.assertEqual(entry["scope"] == "partition", cut, lane)
            if "max_cost_usd" in entry or entry["scope"] == "whole":
                self.assertLessEqual({"scope", "max_cost_usd", "approved"}, set(entry), lane)
                self.assertLessEqual(set(entry), {"scope", "one_sido", "max_cost_usd", "approved", "jobs", "per_day", "tables",
                                                  "bakes"}, lane)
                if "bakes" in entry:
                    self.assertEqual(CONTRACT["collect"]["lanes"][lane]["command"], prod_check.collect_lane.BAKE_COMMAND, lane)
                if "tables" in entry:  # only a lane whose command reads the selection runs some of its tables
                    self.assertTrue(CONTRACT["collect"]["lanes"][lane]["selects_tables"], lane)
                    self.assertLessEqual(set(entry["tables"]), set(prod_check.collect_lane.judged_tables(
                        lane, prod_check.collect_lane.contract()["collect"]["lanes"][lane])), lane)
                    self.assertTrue(entry["tables"], lane)
                # Other jobs of the lane: a tile lane's address and the one manifest (tile_lane.py, tile_manifest.py), a
                # versions build's rehearsal (rehearsal_lane.py), alone or beside its own job.
                if "jobs" in entry:
                    held = CONTRACT["collect"]["lanes"][lane]
                    self.assertTrue(entry["jobs"], lane)
                    self.assertLessEqual(set(entry["jobs"]), {"address", "manifest"} if "tiles" in held else {"job", "rehearsal"}, lane)
                    self.assertTrue("tiles" in held or held["command"] in ("run-gold-versions", "import-gongzzang-listings"), lane)
                self.assertGreater(entry["max_cost_usd"], 0, lane)
                self.assertTrue(entry["approved"].strip(), lane)
                self.assertGreater(prod_check.whole_run_seconds(lane, entry, CONTRACT), 60, lane)
            else:
                self.assertEqual(set(entry), {"scope"}, lane)

    def test_launch_run_runs_dagster_s_own_job_whole_under_its_cost(self):
        for job, entry in CHECKS["launch"]["jobs"].items():
            self.assertNotIn(job, CONTRACT["collect"]["lanes"], job)
            self.assertGreater(prod_check.collect_lane.hourly_usd(CONTRACT, job), 0, job)
            self.assertEqual(set(entry) - {"jobs", "per_day"}, {"scope", "block", "max_cost_usd", "approved"}, job)
            self.assertEqual(entry["scope"], "whole", job)
            # A run that may cost more is the owner's to approve.
            self.assertTrue(entry["max_cost_usd"] <= 0.1 or entry["approved"].startswith("owner "), job)
            code, _, sent = self.launch({"lane": job, "reason": "count",
                                         **({"tables": ["gold.search_name"]} if job in ("contract_check", "table_move") else {})})
            self.assertEqual(code, 0, job)
            params = sent[-1]["variables"]["params"]
            self.assertEqual(params["selector"]["jobName"], f"{job}_job")
            self.assertIn("dagster/max_runtime", {tag["key"] for tag in params["executionMetadata"]["tags"]})
        # A rehearsal is a job of its own: its day is not the run's, and the run's is not its.
        done = [{"runId": f"r{n}", "jobName": "member_standing_rehearsal", "status": "SUCCESS", "startTime": 1.0, "endTime": 2.0,
                 "tags": []} for n in range(2)]
        code, _, sent = self.launch({"lane": "member_standing", "job": "rehearsal", "reason": "first"}, today=done)
        self.assertEqual((code, sent[-1]["variables"]["params"]["selector"]["jobName"]), (0, "member_standing_rehearsal"))
        self.assertEqual({payload["variables"]["filter"]["pipelineName"] for payload in sent if "filter" in payload["variables"]},
                         {"member_standing_rehearsal"})
        order = {"ordered_by": "github:9", "erase_now": ["99999999-0000-7000-8000-000000000001"]}
        code, _, sent = self.launch({"lane": "privacy_erasure", "reason": "they asked", **order}, platform=json.loads(json.dumps(CONTRACT)))
        self.assertEqual((code, sent[-1]["variables"]["params"]["runConfigData"]),
                         (0, {"ops": {"privacy__erasure": {"config": order}}}))
        code, _, sent = self.launch({"lane": "contract_check", "reason": "as they stand", "tables": ["gold.search_name"]})
        self.assertEqual((code, sent[-1]["variables"]["params"]["runConfigData"]),
                         (0, {"ops": {"contract_check_judge": {"config": {"tables": ["gold.search_name"]}}}}))
        asked = {"tables": ["gold.search_name"], "questions": ["SELECT count(*) AS n FROM lakehouse.gold.search_name"]}
        code, _, sent = self.launch({"lane": "contract_check", "reason": "how many", **asked})
        self.assertEqual((code, sent[-1]["variables"]["params"]["runConfigData"]),
                         (0, {"ops": {"contract_check_judge": {"config": asked}}}))
        words = ["silver.legal_dong_code", "silver.legal_dong_code=silver.legal_dong_code_smoke"]
        code, _, sent = self.launch({"lane": "table_move", "job": "reshape", "reason": "one trial", "tables": words})
        params = sent[-1]["variables"]["params"]
        self.assertEqual((code, params["selector"]["jobName"], params["runConfigData"]),
                         (0, "table_move_reshape", {"ops": {"table_move_change": {"config": {"tables": words}}}}))
        for lane in ("contract_check", "table_move"):
            code, _, _ = self.launch({"lane": lane, "reason": "no table named"})
            self.assertEqual(code, prod_check.REFUSED, lane)
        code, _, _ = self.launch({"lane": "event_log_cleanup", "reason": "count", "refetch": True})
        self.assertEqual(code, prod_check.REFUSED)

    def test_each_launchable_lane_s_command_narrows_to_the_sido_its_tag_names(self):
        sources = [path.read_text(encoding="utf-8") for path in
                   (PLATFORM / "services" / "foundation-outbox-publisher" / "src").rglob("*.rs")]
        lanes = CONTRACT["collect"]["lanes"]
        prefixes = CONTRACT["collect"]["command_env_prefixes"]
        for lane in [lane for lane, entry in CHECKS["launch"]["lanes"].items() if entry["scope"] == "sido" or "one_sido" in entry]:
            prefix = prefixes[lanes[lane]["command"]]
            # The setting as one literal, or as the file's PREFIX const and `{PREFIX}_SIDO`.
            self.assertTrue(any(f'"{prefix}_SIDO"' in text or (f'PREFIX: &str = "{prefix}";' in text and '"{PREFIX}_SIDO"' in text)
                                for text in sources), lane)

    def test_a_lane_cut_into_sido_is_priced_the_run_the_plan_starts(self):
        # One run of every 시도, or one a 시도: a national run over the 시도, else the median 시도 run.
        lane = next(name for name, entry in sorted(CONTRACT["collect"]["lanes"].items()) if "size" in entry)
        context = types.SimpleNamespace(contract=CONTRACT)

        def run(hours, sido=None, last=None):
            tags = {prod_check.PARTITION_TAG: sido} if last is None else dict(
                zip(prod_check.PARTITION_RANGE_TAGS, (sido, last), strict=True))
            return {"startTime": 0.0, "endTime": hours * 3600,
                    "tags": [{"key": key, "value": value} for key, value in tags.items() if value]}

        def price(runs, partitions, one_run=False):
            with mock.patch.object(prod_check, "runs_of", return_value=runs), \
                    mock.patch.object(prod_check, "usage", return_value=[]):
                row = prod_check.lane_price(context, lane, [], "u", partitions, one_run)
            return row["longest_run_hours"], row.get("per_sido")

        codes = CONTRACT["collect"]["sido_partitions"]["codes"]
        every, some = run(17.0, codes[0], codes[-1]), run(40.0, codes[0], codes[1])
        self.assertEqual(price([every, some, run(3.0, "41")], 17), (1.0, "national run / 17"))
        self.assertEqual(price([every, some, run(30.0, "41")], 17, True), (17.0, None))
        self.assertEqual(price([some, run(1.0, "11"), run(3.0, "41"), run(2.0, "26")], 17, True), (3.0, "longest of 3 시도 runs"))

        self.assertEqual(price([run(17.0), run(3.0, "41")], 17), (1.0, "national run / 17"))
        self.assertEqual(price([run(1.0, "11"), run(3.0, "41"), run(2.0, "26")], 17), (2.0, "median of 3 시도 runs"))
        self.assertEqual(price([run(17.0), run(3.0, "41")], 1), (17.0, None))
        self.assertEqual(price([], 17), (None, None))

    def test_a_lane_whose_work_runs_in_a_task_of_its_own_is_priced_at_that_task_s_size(self):
        # Until 2026-12-23 the map tile bakes were priced at the small task that waits for theirs, a sixteenth of it.
        context, lane = types.SimpleNamespace(contract=CONTRACT), "parcel_tile_bake"
        run = {"startTime": 0.0, "endTime": 36000.0, "tags": []}
        with mock.patch.object(prod_check, "runs_of", return_value=[run]), \
                mock.patch.object(prod_check, "usage", return_value=[(36000.0, 700, 3600.0)]):
            row = prod_check.lane_price(context, lane, [], "u")
        task = CONTRACT["collect"]["lanes"][lane]["task"]
        self.assertEqual((row["cpu"], row["memory"], row["fits"]), (task["cpu"], task["memory"], None))
        self.assertEqual(row["usd_estimate"], round(10 * prod_check.collect_lane.hourly_usd(CONTRACT, lane), 2))
        self.assertGreater(row["usd_estimate"], 2)

    def test_a_run_that_settled_nothing_does_not_hide_a_code_change(self):
        def record(version, **facts):
            return {"tags": [{"key": "dagster/code_version", "value": version}],
                    "metadataEntries": [{"label": label, "text": text} for label, text in facts.items()]}

        def unsettled(*events, **node):
            return prod_check.unsettled({"opVersion": "new", "assetMaterializations": list(events), **node})

        sido, candidate = ({label: "x"} for label in prod_check.UNSETTLING_LABELS)
        old, new = record("old", outcome="changed"), record("new", outcome="changed")
        self.assertEqual(unsettled(), prod_check.FIRST)
        self.assertFalse(unsettled(new, old))
        for facts in ({"outcome": "not_rebuilt"}, {"outcome": "waiting"}, {"outcome": "held"}, sido, candidate):
            with self.subTest(facts=facts):
                self.assertTrue(unsettled(record("new", **facts), old), "the table is still the old code's")
                self.assertFalse(unsettled(record("new", **facts), new), "built under it before")
        waits = record("new", outcome="waiting")
        self.assertEqual(unsettled(waits), prod_check.FIRST, "its first run reads everything")
        self.assertTrue(unsettled(*[waits] * prod_check.STALE_RECORDS), "what was built is past the page")

        def partitions(*newest, **node):
            return prod_check.unsettled_partitions({"opVersion": "new", **node}, list(newest))

        self.assertFalse(partitions(new, new))
        for newest in ((new, old), (new, None), (new, record("new", outcome="not_rebuilt")), (new, record("new", **sido)),
                       (new, record("new", **{prod_check.PROBE_LABEL: "differs in 시도 41"}))):
            with self.subTest(newest=newest):
                self.assertEqual(partitions(*newest), prod_check.MOVED)
        self.assertEqual(partitions(None, None), prod_check.FIRST)
        self.assertEqual(partitions(None, None, assetMaterializations=[old]), prod_check.MOVED, "settled before it was cut")

    def test_code_changed_lanes_lists_what_a_lane_s_partitions_owe_under_the_version_it_waits_at(self):
        lanes = prod_check.collect_lane.contract()["collect"]["lanes"]
        loads = [name for name, lane in sorted(lanes.items()) if prod_check.code_change.rebuilds(lane)]
        tiles = next(name for name in loads if "tiles" in lanes[name])
        cut, mixed, current = [name for name in loads if "tiles" not in lanes[name]][:3]
        collector = next(name for name, lane in sorted(lanes.items()) if not prod_check.code_change.rebuilds(lane))

        def record(code):
            return {"tags": [{"key": "dagster/code_version", "value": code}], "metadataEntries": []}

        def node(lane, name, records=(), suffix="_job", **more):
            return {"assetKey": {"path": [name]}, "jobNames": [lane + suffix], "opVersion": "v5", "staleCauses": [],
                    "assetMaterializations": list(records), **more}

        parts = {"partitionKeys": ["11", "36"]}
        nodes = [node(cut, "cut", [record("v5")], **parts), node(current, "current", [record("v5")], **parts),
                 # Its table never built has the lesser version: the lane waits at the one its other table moved to.
                 node(mixed, "new", opVersion="v1"), node(mixed, "moved", [record("v5"), record("v4")], staleCauses=[
                     {"key": {"path": ["moved"]}, "category": "CODE", "dependency": None}]),
                 node(tiles, "prefixes", [record("v5")], "_prefixes", **parts), node(collector, "raw")]
        newest = {"cut": [record("v5"), record("v4")], "current": [record("v5")] * 2, "prefixes": [record("v5"), None]}

        def urlopen(request, timeout):
            asked = json.loads(request.data)
            answer = {prod_check.STALE_QUERY: {"assetNodes": nodes},
                      prod_check.INSTIGATORS_QUERY: {"repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": [
                          {"name": "r", "location": {"name": "l"}}]}},
                      prod_check.RUNS_QUERY: {"runsOrError": {"__typename": "Runs", "results": []}}}.get(asked["query"])
            if asked["query"] == prod_check.PARTITIONS_QUERY:
                name = asked["variables"]["key"]["path"][0]
                answer = {"assetNodeOrError": {"latestMaterializationByPartition": newest[name]}}
            return Answer(json.dumps({"data": answer or {"assetNodeOrError": {"assetMaterializations": []}}}).encode())

        with mock.patch.object(prod_check, "catalog_tables", return_value=lambda table: None):
            _, lines = run(["code-changed-lanes", "{}"], clients={"ecs": Ecs()}, urlopen=urlopen)
        listed = {line["lane"]: (line["assets"], line["version"], line.get("first_build"))
                  for line in lines if "lane" in line and "downstream_of" not in line}
        # A map's new prefix is a day's input, and no approval waits for a collector's first run.
        self.assertEqual(listed, {cut: (["cut"], "v5", None), mixed: (["moved", "new"], "v5", ["new"])})

    def test_a_webserver_without_its_code_server_is_unfinished_not_a_deployment_that_owes_nothing(self):
        away = {"assetNodes": [], "repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": []}}
        for name in ("code-changed-lanes", "lanes-unproven", "instigators"):
            with self.subTest(name):
                code, lines = run([name, "{}"], clients={"ecs": Ecs()},
                                  urlopen=lambda request, timeout: Answer(json.dumps({"data": away}).encode()))
                self.assertEqual((code, len(lines), lines[0]["ok"]), (prod_check.FAILED, 1, False))
                self.assertIn("unfinished", lines[0])

    def test_code_changed_lanes_lists_each_lane_stale_for_its_own_code_with_a_national_run_s_price(self):
        # Owner 2026-12-17: the January list, each lane a code change holds, priced from its newest successful run.
        lanes = CONTRACT["collect"]["lanes"]
        lane = next(name for name, entry in sorted(prod_check.collect_lane.contract()["collect"]["lanes"].items())
                    if "size" in entry and prod_check.collect_lane.started_by_inputs(entry))
        size = CONTRACT["collect"]["size_classes"][lanes[lane]["size"]]
        sent = []

        def urlopen(request, timeout):
            payload = json.loads(request.data)
            sent.append(payload)
            if payload["query"] == prod_check.INSTIGATORS_QUERY:
                return Answer(json.dumps({"data": {"repositoriesOrError": {"__typename": "RepositoryConnection", "nodes": [
                    {"name": "r", "location": {"name": "l"}, "schedules": [],
                     "sensors": [{"name": f"{lane}_sensor", "defaultStatus": "STOPPED", "targets": [{"pipelineName": "x"}],
                                  "sensorState": {"id": "1", "status": "STOPPED"}},
                                 {"name": "alerts", "defaultStatus": "RUNNING", "targets": [],
                                  "sensorState": {"id": "2", "status": "RUNNING"}}]}]}}}).encode())
            if payload["query"] == prod_check.STALE_QUERY:
                own = {"key": {"path": ["iceberg", "t"]}, "category": "CODE", "dependency": None}
                upstream = {"key": {"path": ["iceberg", "u"]}, "category": "CODE", "dependency": {"path": ["x"]}}
                return Answer(json.dumps({"data": {"assetNodes": [
                    {"assetKey": {"path": ["iceberg", "t"]}, "jobNames": [f"{lane}_job"], "staleCauses": [own], "opVersion": "v9"},
                    {"assetKey": {"path": ["iceberg", "u"]}, "jobNames": [f"{lane}_job"], "staleCauses": [upstream]},
                    {"assetKey": {"path": ["iceberg", "p"]}, "jobNames": [f"{lane}_job"], "staleCauses": [],
                     "assetMaterializations": [{"metadataEntries": [
                         {"label": prod_check.PROBE_LABEL, "text": "differs in 시도 41"}]}]},
                    {"assetKey": {"path": ["iceberg", "q"]}, "jobNames": [f"{lane}_job"], "staleCauses": [],
                     "assetMaterializations": [{"metadataEntries": [
                         {"label": prod_check.PROBE_LABEL, "text": "same in 시도 41"}]}]},
                    {"assetKey": {"path": ["iceberg", "n"]}, "jobNames": [f"{lane}_job"], "staleCauses": [],
                     "assetMaterializations": [{"metadataEntries": [{"label": "outcome", "text": "not_rebuilt"}]}]},
                    {"assetKey": {"path": ["iceberg", "c"]}, "jobNames": [f"{lane}_job"], "staleCauses": [],
                     "assetMaterializations": [{"metadataEntries": [{"label": "outcome", "text": "unchanged"}]}]},
                    {"assetKey": {"path": ["other"]}, "jobNames": ["no_lane_job"], "staleCauses": [own]}]}}).encode())
            if payload["query"] == prod_check.PEAK_QUERY:
                # The national run's peak and a held run's few MiB: the highest sizes the lane.
                peaks = {"t": [(700, 7000.0), (12, 20.0)], "n": [(None, 1.0)]}.get(payload["variables"]["key"]["path"][-1], [])
                return Answer(json.dumps({"data": {"assetNodeOrError": {"assetMaterializations": [
                    {"metadataEntries": [{"label": "peak_rss_mib", "intValue": peak}, {"label": "outcome", "text": "x"},
                                         {"label": "seconds", "floatValue": seconds}, {"label": "cpu_seconds", "floatValue": 700.0}]}
                    for peak, seconds in peaks]}}}).encode())
            # A held run of seconds after the national one: the longest prices it.
            return Answer(json.dumps({"data": {"runsOrError": {"__typename": "Runs", "results": [
                {"runId": "h", "jobName": f"{lane}_job", "status": "SUCCESS", "startTime": 9000.0, "endTime": 9030.0,
                 "tags": []},
                {"runId": "r", "jobName": f"{lane}_job", "status": "SUCCESS", "startTime": 0.0, "endTime": 7200.0,
                 "tags": []}]}}}).encode())

        # What the plan's lanes read is asked of the catalog; here it holds nothing.
        with mock.patch.object(prod_check, "catalog_tables", return_value=lambda table: None):
            code, lines = run(["code-changed-lanes", "{}"], clients={"ecs": Ecs()}, urlopen=urlopen)
        self.assertEqual(lines[4], {"current_tables": {"read": 0, "built": 0, "held": []}})
        self.assertEqual(code, 0)
        price = CHECKS["code_changed"]
        usd = round(2 * (size["cpu"] / 1024 * price["vcpu_hour_usd"] + size["memory"] / 1024 * price["gb_hour_usd"]), 2)
        fits = prod_check.january_preview.fitting_size(CONTRACT["collect"]["size_classes"], 700)
        at_fits = round(2 * prod_check.run_usage.hourly_usd(CONTRACT["collect"]["size_classes"][fits], price), 2)
        self.assertEqual(lines[0], {"lane": lane, "assets": ["iceberg/n", "iceberg/p", "iceberg/t"], "version": "v9",
                                    "longest_run_hours": 2.0, "cpu": size["cpu"],
                                    "memory": size["memory"], "usd_estimate": usd, "size": lanes[lane]["size"],
                                    "peak_rss_mib": 700, "peak_run_hours": 1.94, "vcpus_used": 0.1, "fits": fits, "usd_at_fits": at_fits,
                                    "plan": {"step": 0, "runs": 1}})
        self.assertEqual(lines[1], {"lanes": 1, "total_usd_estimate": usd, "unpriced": [],
                                    "plan": {"runs": 1, "usd": usd, "usd_at_fits": at_fits, "hours": 2.0,
                                             "unpriced": [], "beat": []}})
        # The deployment's sensors, the alarms' among them: the preview compares their names with the code's.
        self.assertEqual(sorted(lines[2]["instigators"], key=lambda row: row["runs"]), [
            {"kind": "sensor", "name": "alerts", "status": "RUNNING", "default": "RUNNING", "runs": False},
            {"kind": "sensor", "name": f"{lane}_sensor", "status": "STOPPED", "default": "STOPPED", "runs": True}])
        # Then the launch check: every verifying lane once for the acceptance's 시도, priced from its runs that verified it.
        verifying = sorted(name for name, entry in lanes.items()
                           if entry.get("command") in prod_check.collect_lane.VERIFYING_COMMANDS)
        acceptance = lines[3]["acceptance"]
        self.assertEqual([row["lane"] for row in acceptance["lanes"]], verifying)
        self.assertTrue(all(row["measured"] and row["hours"] == 2.0 for row in acceptance["lanes"]))
        self.assertEqual((acceptance["sido"], acceptance["approved"], acceptance["hours"]),
                         (CHECKS["acceptance"]["sido"], False, 2.0))
        self.assertEqual(acceptance["usd"], round(sum(row["usd"] for row in acceptance["lanes"]), 2))
        runs_sent = [payload for payload in sent if payload["query"] == prod_check.RUNS_QUERY]
        self.assertIn({"tags": [{"key": "perfectory-platform/lane", "value": verifying[0]},
                                {"key": prod_check.collect_lane.VERIFY_SIDO_TAG, "value": CHECKS["acceptance"]["sido"]}],
                       "statuses": ["SUCCESS"]}, [payload["variables"]["filter"] for payload in runs_sent])
        self.assertEqual(runs_sent[0]["variables"]["filter"],
                         {"tags": [{"key": "perfectory-platform/lane", "value": lane}], "statuses": ["SUCCESS"]})
        self.assertTrue(prod_check.STALE_QUERY.startswith("query "))
        self.assertNotRegex(prod_check.STALE_QUERY.lower(), r"mutation|subscription")
        self.assertNotRegex(prod_check.PEAK_QUERY.lower(), r"mutation|subscription")

    def test_a_check_that_cannot_finish_says_so_and_fails(self):
        code, lines = run(["dagster-runs", "{}"], clients={"ecs": Ecs(webserver=False)})
        self.assertEqual(code, prod_check.FAILED)
        self.assertEqual(lines, [{"check": "dagster-runs", "ok": False, "unfinished": "the Dagster webserver has no running task", "rows": 0}])
        error = Answer(json.dumps({"data": {"runsOrError": {"__typename": "PythonError", "message": "boom"}}}).encode())
        code, lines = run(["dagster-runs", "{}"], clients={"ecs": Ecs()}, urlopen=lambda request, timeout: error)
        self.assertEqual((code, lines[-1]["ok"]), (prod_check.FAILED, False))

    def test_logs_query_reads_one_platform_group_and_redacts_what_it_prints(self):
        logs = Logs(["Running", "Complete"], [[{"field": "@timestamp", "value": "t"}, {"field": "@message", "value": "SecretAccessKey=abc123def"},
                                              {"field": "@ptr", "value": "p"}]])
        code, lines = run(["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": "run 3f50", "stream": "ledger", "minutes": 43200}'],
                          clients={"logs": logs})
        self.assertEqual(code, 0)
        self.assertEqual(logs.started["logGroupName"], "/perfectory-platform/dagster")
        # Its own query text, never a caller's: the caller gives the text to find and nothing of the query.
        self.assertEqual(logs.started["queryString"], 'fields @timestamp, @logStream, @message | filter @message like "run 3f50" '
                                                      'and @logStream like "ledger" | sort @timestamp desc | limit 100')
        self.assertEqual(logs.started["startTime"], 1_000_000 - 30 * 86400)
        self.assertEqual(set(lines[0]), {"@timestamp", "@message"})
        self.assertNotIn("abc123def", lines[0]["@message"])
        code, lines = run(["logs-query", '{"log_group": "/perfectory-platform/dagster", "contains": "x"}'], clients={"logs": Logs(["Failed"])})
        self.assertEqual((code, lines[-1]["unfinished"]), (prod_check.FAILED, "the query ended Failed"))

    def test_metric_stats_reads_one_metric_by_its_own_query_and_refuses_a_shape_it_does_not_take(self):
        cloudwatch = CloudWatch([{"MetricDataResults": [{"Id": "m0", "Label": "p95", "Timestamps": ["t"], "Values": [12.5]}], "NextToken": "n"},
                                 {"MetricDataResults": [{"Id": "m1", "Label": "SampleCount", "Timestamps": ["t"], "Values": [3.0]}]}])
        args = {"namespace": "AWS/ECS", "metric": "CPUUtilization", "dimensions": {"ServiceName": "t", "ClusterName": "c"},
                "stats": ["p95", "SampleCount"], "minutes": 90}
        code, lines = run(["metric-stats", json.dumps(args)], clients={"cloudwatch": cloudwatch})
        self.assertEqual(code, 0)
        self.assertEqual(lines[:2], [{"stat": "p95", "at": "t", "value": 12.5}, {"stat": "SampleCount", "at": "t", "value": 3.0}])
        first = cloudwatch.asked[0]
        self.assertEqual([query["MetricStat"]["Stat"] for query in first["MetricDataQueries"]], ["p95", "SampleCount"])
        self.assertEqual(first["MetricDataQueries"][0]["MetricStat"]["Period"], 5400)
        self.assertEqual(first["MetricDataQueries"][0]["MetricStat"]["Metric"]["Dimensions"],
                         [{"Name": "ClusterName", "Value": "c"}, {"Name": "ServiceName", "Value": "t"}])
        self.assertEqual((first["EndTime"] - first["StartTime"]).total_seconds(), 5400)
        self.assertEqual(cloudwatch.asked[1]["NextToken"], "n")
        # A month back by day (the budget's notices of a month), and never more than 1440 periods.
        code, _ = run(["metric-stats", json.dumps({**args, "minutes": 31 * 1440, "period": 86400})],
                      clients={"cloudwatch": CloudWatch([{"MetricDataResults": []}])})
        self.assertEqual(code, 0)
        code, _ = run(["metric-stats", json.dumps({**args, "metric": "EBSIOBalance%"})],
                      clients={"cloudwatch": CloudWatch([{"MetricDataResults": []}])})
        self.assertEqual(code, 0)
        for bad in ({"namespace": "AWS/ECS"}, {**args, "stats": ["p95", "Median"]}, {**args, "period": 90},
                    {**args, "dimensions": {"ServiceName": 'a"b'}}, {**args, "stats": []},
                    {**args, "minutes": 31 * 1440 + 1}, {**args, "minutes": 1441, "period": 60}):
            code, lines = run(["metric-stats", json.dumps(bad)], clients={"cloudwatch": CloudWatch([])})
            self.assertEqual(code, prod_check.REFUSED, bad)
            self.assertEqual(cloudwatch.asked[2:], [])


class CloudWatch:
    """CloudWatch's GetMetricData: the pages it answers, and what it was asked."""

    def __init__(self, pages):
        self.pages, self.asked = list(pages), []

    def get_metric_data(self, **request):
        self.asked.append(request)
        return self.pages.pop(0)


class LakeSnapshotReadsMetadataAsTheReader(unittest.TestCase):
    TABLE = sorted(prod_check.collect_lane.lakekeeper_declaration()["tables"])[0]
    AT_LAKEKEEPER = {**CONTRACT, "lakehouse": {**CONTRACT["lakehouse"], "catalog": "lakekeeper"}}

    def catalog(self, seen, **changed):
        namespace, name = self.TABLE.split(".", 1)
        mark = {"run": "r2", "tables": {self.TABLE: {"log": 2}}, "before": {"run": "r1", "tables": {self.TABLE: {"log": 1}}}}
        metadata = changed or {"table-uuid": "u", "format-version": 2, "current-snapshot-id": 2, "current-schema-id": 0, "last-updated-ms": 2000,
                    "properties": {"foundation.release": json.dumps(mark)},
                    "schemas": [{"schema-id": 0, "fields": [{"id": 1}, {"id": 2}]}],
                    "snapshots": [{"snapshot-id": 1, "timestamp-ms": 1000, "summary": {"operation": "append", "foundation.build-source-sha256": "{}"}},
                                  {"snapshot-id": 2, "parent-snapshot-id": 1, "timestamp-ms": 2000, "summary": {"operation": "overwrite"}}]}

        def urlopen(request, timeout):
            seen.append(request)
            if request.full_url == CLIENT["token_uri"]:
                return Answer(json.dumps({"access_token": "tok-123"}).encode())
            if request.full_url == f"{CLIENT['catalog_uri']}/v1/config?warehouse=wh":
                return Answer(json.dumps({"overrides": {"prefix": "wh-id"}}).encode())
            if request.full_url == f"{CLIENT['catalog_uri']}/v1/wh-id/namespaces/{namespace}/tables/{name}":
                return Answer(json.dumps({"metadata": metadata}).encode())
            raise AssertionError(request.full_url)

        return urlopen

    def test_it_prints_the_table_and_its_snapshots_newest_first_and_never_its_client(self):
        seen, ssm = [], Ssm(CLIENT)
        code, lines = run(["lake-snapshot", json.dumps({"table": self.TABLE})], clients={"ssm": ssm}, urlopen=self.catalog(seen),
                          platform=self.AT_LAKEKEEPER)
        self.assertEqual(code, 0, lines)
        self.assertEqual(lines[0], {"table": self.TABLE, "uuid": "u", "format_version": 2, "current_snapshot": 2, "snapshots": 2,
                                    "schema_fields": 2, "updated": "1970-01-01T00:00:02+00:00",
                                    "read": {"run": "r2", "snapshot": 2, "before": {"run": "r1", "snapshot": 1, "before": None}}})
        self.assertEqual([(line["snapshot"], line["current"]) for line in lines[1:3]], [(2, True), (1, False)])
        self.assertEqual(lines[-1], {"check": "lake-snapshot", "ok": True, "rows": 3})
        # As the contract's reader principal, by the names the catalog's stack writes.
        names, decrypted = ssm.asked
        self.assertTrue(decrypted)
        self.assertIn(f"/perfectory-lakekeeper-prod/principal/{CHECKS['catalog_principal']}/client_secret", names)
        token, config, table = seen
        self.assertEqual(token.get_method(), "POST")
        self.assertEqual((config.get_method(), table.get_method()), ("GET", "GET"))
        self.assertEqual(table.get_header("Authorization"), "Bearer tok-123")
        printed = json.dumps(lines)
        for secret in ("s3cr3t-value", "tok-123"):
            self.assertNotIn(secret, printed)

    def test_at_glue_it_reads_the_file_the_entry_names_and_no_client(self):
        platform = {**CONTRACT, "lakehouse": {**CONTRACT["lakehouse"], "catalog": "glue"}}
        asked, missing = [], type("EntityNotFoundException", (Exception,), {})

        def get_table(DatabaseName, Name):
            asked.append(f"{DatabaseName}.{Name}")
            if asked[-1] != self.TABLE:
                raise missing
            return {"Table": {"Parameters": {"metadata_location": "s3://synthetic-bucket/tables/x/metadata/00001-a.gz.metadata.json"}}}

        def get_object(Bucket, Key):
            asked.append(f"{Bucket}/{Key}")
            return {"Body": io.BytesIO(gzip.compress(json.dumps({"table-uuid": "u", "format-version": 2, "snapshots": []}).encode()))}

        clients = {"glue": types.SimpleNamespace(get_table=get_table, exceptions=types.SimpleNamespace(EntityNotFoundException=missing)),
                   "s3": types.SimpleNamespace(get_object=get_object)}
        context = types.SimpleNamespace(contract=platform, client=clients.__getitem__)
        self.assertEqual(prod_check.catalog_tables(context)(self.TABLE)["table-uuid"], "u")
        self.assertEqual(asked, [self.TABLE, "synthetic-bucket/tables/x/metadata/00001-a.gz.metadata.json"])
        self.assertIsNone(prod_check.catalog_tables(context, missing_ok=True)("gold.not_there"))
        with self.assertRaisesRegex(prod_check.Unfinished, "gold.not_there"):
            prod_check.catalog_tables(context)("gold.not_there")

    def test_property_keeps_the_snapshots_that_carry_it(self):
        code, lines = run(["lake-snapshot", json.dumps({"table": self.TABLE, "property": "foundation.build-source-sha256", "limit": 5})],
                          clients={"ssm": Ssm(CLIENT)}, urlopen=self.catalog([]), platform=self.AT_LAKEKEEPER)
        self.assertEqual(code, 0)
        self.assertEqual([line["snapshot"] for line in lines[1:-1]], [1])

    def test_a_table_it_does_not_declare_or_a_client_not_yet_there(self):
        code, lines = run(["lake-snapshot", '{"table": "gold.not_declared_here"}'], clients={"ssm": Ssm(CLIENT)})
        self.assertEqual((code, "refused" in lines[-1]), (prod_check.REFUSED, True))
        code, lines = run(["lake-snapshot", json.dumps({"table": self.TABLE})], clients={"ssm": Ssm({})}, platform=self.AT_LAKEKEEPER)
        self.assertEqual(code, prod_check.FAILED)
        self.assertIn("client_secret", lines[-1]["unfinished"])


@unittest.skipUnless(os.name == "posix", "a POSIX signal")
class TheTasksSigtermReachesK6(unittest.TestCase):
    def test_a_sigterm_to_the_runner_is_passed_on_and_k6_s_own_exit_comes_back(self):
        # A stand-in for k6: it exits 105 (k6's code for a signal) on the SIGTERM it is passed.
        child = [sys.executable, "-c", "import signal, sys, time\n"
                 "signal.signal(signal.SIGTERM, lambda *a: sys.exit(105))\n"
                 "print('ready', flush=True)\n"
                 "time.sleep(30)\n"
                 "sys.exit(0)"]
        before = signal.getsignal(signal.SIGTERM)
        timer = threading.Timer(1.5, os.kill, (os.getpid(), signal.SIGTERM))
        timer.start()
        try:
            code, output, _ = prod_check.run_k6(child, sample_seconds=0.2)
        finally:
            timer.cancel()
        self.assertEqual(code, 105, output)
        self.assertIs(signal.getsignal(signal.SIGTERM), before)
        # So is what `stop` says, asked at each sample.
        until = time.monotonic() + 1.5
        code, output, _ = prod_check.run_k6(child, stop=lambda: time.monotonic() > until, sample_seconds=0.2)
        self.assertEqual(code, 105, output)


if __name__ == "__main__":
    unittest.main()
