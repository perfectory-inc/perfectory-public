"""The webserver and the daemon on AWS are each their own always-on service, sized in the contract.

Read from the stack and the contract as their parsers read them (aws_stack.py). Until 2026-11-27 (W101b) both
were the two essential containers of one task of 0.5 vCPU and 2 GB: neither could be sized or deployed alone, a
webserver that died stopped the daemon with it, and every deploy, which stops the one daemon first, took the UI
down too. Dagster 1.13 (deploying-dagster-as-a-service): a deployment may run several webservers and a single
daemon.

Every always-on service is named before it outgrows its task (contract alarms.near_limit):
on ai-server foundation-api sat at its memory cap for two weeks and was killed 69 times, and the
daemon stood at 379 of its 384 MiB on 2026-11-19. On AWS the sizes are Fargate's smallest, and the daemon's
CPU grows with every lane's sensors.

The channel hears an alarm and its end, not a deploy or a new alarm (contract alarms.not_running, alarms.route_reason):
on 2026-11-27 the applies of #1770 and #1771 sent ALARM and OK to Slack for services that were running. The new
services had no sample yet (missing counts as breaching for not-running), and every new alarm's own OK action
fired as it left INSUFFICIENT_DATA. So not-running waits a window longer than a deploy's stop, and an OK is sent
only by one EventBridge rule, after ALARM.
"""

import ast
import json
import re
import unittest

import aws_stack
from aws_stack import alarms, body, references

PER_SERVICE = ("aws_ecs_task_definition.dagster", "aws_ecs_service.dagster")


class EveryProcessIsItsOwnService(unittest.TestCase):
    def setUp(self):
        self.services = aws_stack.contract()["dagster"]["services"]
        self.processes = body("local.dagster_processes")

    def test_the_contract_names_each_process_its_service_and_its_size(self):
        self.assertEqual(sorted(self.services), ["daemon", "webserver"])
        self.assertEqual(sorted(self.processes), sorted(self.services), "a process the contract does not size never runs")
        for address in PER_SERVICE:
            self.assertEqual(body(address)["for_each"], "${local.dagster.services}", address)
        task = body("aws_ecs_task_definition.dagster")
        self.assertEqual((task["cpu"], task["memory"]), ("${each.value.cpu}", "${each.value.memory}"))
        self.assertEqual(body("aws_ecs_service.dagster")["name"], "${each.value.name}")
        names = [service["name"] for service in self.services.values()]
        self.assertEqual(len(set(names)), len(names))

    def test_a_task_runs_its_one_process(self):
        task = body("aws_ecs_task_definition.dagster")
        self.assertIn("local.dagster_processes", references(task["container_definitions"]))
        self.assertIn("local.dagster_container", references(task["container_definitions"]))
        self.assertEqual(self.processes["webserver"]["command"][0], "dagster-webserver")
        self.assertEqual(self.processes["daemon"]["command"][:2], ["dagster-daemon", "run"])

    def test_one_daemon_at_a_time_and_the_webserver_starts_its_new_task_first(self):
        daemon, webserver = self.processes["daemon"], self.processes["webserver"]
        self.assertEqual((daemon["minimum_healthy_percent"], daemon["maximum_percent"]), (0, 100))
        self.assertEqual((webserver["minimum_healthy_percent"], webserver["maximum_percent"]), (100, 200))
        service = body("aws_ecs_service.dagster")
        # One daemon (it has no scaling); the webserver starts at its scaling's minimum (test_aws_autoscaling.py).
        self.assertEqual(service["desired_count"], "${try(each.value.scaling.min_tasks, 1)}")
        self.assertNotIn("scaling", self.services["daemon"])
        self.assertIn("local.dagster_processes", references(service["deployment_minimum_healthy_percent"]))
        self.assertIn("local.dagster_processes", references(service["deployment_maximum_percent"]))

    def test_each_service_has_its_not_running_alarm_over_the_contracts_window_of_one_minute_periods(self):
        alarm = alarms()["dagster_not_running"]
        self.assertEqual((alarm["for_each"], alarm["told"]), ("${local.dagster.services}", "slack"))
        watch = alarm["watch"]
        self.assertIn("aws_ecs_service.dagster", references(watch["of"]["dimensions"]))
        self.assertEqual((watch["of"]["period"], watch["periods"], watch["under"], watch["missing"]),
                         (60, "${local.contract.alarms.not_running.window_minutes}", 1, "breaching"))
        declared = aws_stack.contract()["alarms"]["not_running"]["window_minutes"]
        # 2 min 22 s without a daemon task on 2026-11-27 (#1770's apply): the window must outlast it.
        self.assertGreater(declared * 60, 142)


class AFailingSensorIsNamed(unittest.TestCase):
    # W136 2026-12-11: the lane incident sensor's ticks failed every minute for 11 hours and nothing said so.
    def test_the_daemons_failed_tick_lines_are_counted_and_alarm_when_they_go_on_for_the_window(self):
        declared = aws_stack.contract()["alarms"]["sensor_ticks_failing"]
        counted = body("aws_cloudwatch_log_metric_filter.sensor_tick_failed")
        self.assertEqual(counted["log_group_name"], "${aws_cloudwatch_log_group.dagster.name}")
        # The line dagster/_daemon/sensor.py logs for each failed tick of any sensor.
        self.assertEqual(counted["pattern"], '"Sensor daemon caught an error for sensor"')
        [metric] = counted["metric_transformation"]
        self.assertEqual((metric["name"], metric["namespace"], metric["value"], metric["default_value"]),
                         ("${local.contract.alarms.sensor_ticks_failing.metric}",
                          "${local.contract.alarms.sensor_ticks_failing.namespace}", "1", "0"))
        watch = alarms()["sensor_ticks_failing"]["watch"]
        self.assertEqual((watch["of"]["statistic"], watch["of"]["period"], watch["at_least"], watch["periods"]),
                         ("Sum", 300, 1, "${local.contract.alarms.sensor_ticks_failing.window_minutes / 5}"))
        self.assertEqual(references(watch["of"]["metric"]),
                         ["aws_cloudwatch_log_metric_filter.sensor_tick_failed.metric_transformation[0].name"])
        self.assertEqual(declared["window_minutes"] % 5, 0, "whole 5-minute periods")
        self.assertGreaterEqual(declared["window_minutes"], 15, "longer than a code server's restart in a deploy")


class AClosedEyeIsTold(unittest.TestCase):
    def test_each_sensor_that_judges_the_data_is_counted_by_the_line_it_writes_and_no_line_is_an_alarm(self):
        declared = aws_stack.contract()["alarms"]["judging"]
        counted = body("aws_cloudwatch_log_metric_filter.judged")
        self.assertEqual((counted["log_group_name"], counted["pattern"].replace("\\", "")),
                         ("${aws_cloudwatch_log_group.dagster.name}", '"${local.contract.alarms.judging.says} ${each.key}"'))
        alarm = alarms()["nobody_judges"]
        self.assertEqual((alarm["told"], alarm["watch"]["under"], alarm["watch"]["missing"], alarm["watch"]["periods"]),
                         ("slack", 1, "breaching", "${local.contract.alarms.judging.window_minutes / 5}"))
        self.assertEqual(declared["window_minutes"] % 5, 0, "whole 5-minute periods")
        self.assertGreaterEqual(declared["window_minutes"], 15, "longer than a code server's restart in a deploy")


class WhatSomeoneSentAndWeFailedIsTold(unittest.TestCase):
    def test_every_service_of_the_shell_counts_it_and_one_alarms(self):
        for name in ("listing_api", "data_api"):
            counted = body(f"aws_cloudwatch_log_metric_filter.{name}_sent_failed")
            self.assertEqual(counted["log_group_name"], f"${{aws_cloudwatch_log_group.{name}.name}}")
            for word in ('$.fields.message = "request"', "$.fields.status >= 500", '$.fields.method != "GET"'):
                self.assertIn(word, counted["pattern"].replace("\\", ""))
        alarm = alarms()["sent_failed"]
        self.assertEqual((alarm["told"], alarm["watch"]["at_least"], alarm["watch"]["of"]["namespace"]), ("slack", 1, "${local.project}/sent"))

    def test_the_line_it_counts_is_the_shell_s(self):
        shell = aws_stack.PLATFORM / "crates" / "technical" / "service-shell" / "src"
        line = (shell / "request.rs").read_text(encoding="utf-8")
        self.assertIn('%method, route, status = status.as_u16(), ms, code, cause, who, "request")', line)
        self.assertRegex((shell / "run.rs").read_text(encoding="utf-8"), r"tracing_subscriber::fmt\(\)\s*\.json\(\)", "its fields stand under `fields`")


class AServicesErrorLineIsTold(unittest.TestCase):
    # 2026-12-23: a relay set events aside for days, one ERROR line each, and nothing said so.
    def test_every_services_log_group_is_counted_and_one_line_alarms_under_the_services_name(self):
        counted = body("local.logged_errors")
        read = json.loads((aws_stack.PLATFORM / "config" / "reader-log-groups.v1.json").read_text(encoding="utf-8"))
        project = aws_stack.contract()["tags"]["project"]
        services = {name.removeprefix(f"/{project}/") for name in read["log_groups"] if name.startswith(f"/{project}/")}
        # Dagster's lanes tell their own errors; the base's tasks fail the apply that runs them; the restore check's
        # failed run tells the alarm topic itself (restore-validation.tf restore_validation_failed).
        services -= {"dagster", "base", "restore-validation"}
        self.assertEqual(set(counted), services, "a service whose errors nobody is told")
        for name in services:
            self.assertEqual(counted[name], {"group": "${aws_cloudwatch_log_group.%s.name}" % name.replace("-", "_"),
                                             "pattern": "%ERROR|Error:%" if name == "gongzzang" else '"ERROR"'})
        source = ast.parse((aws_stack.PLATFORM / "orchestration" / "foundation_dagster" / "morning.py").read_text(encoding="utf-8"))
        [named] = [node.value for node in source.body if isinstance(node, ast.Assign) and node.targets[0].id == "SERVICES"]
        self.assertEqual(set(ast.literal_eval(named)), services, "a service counted that the morning message does not name")
        filtered = body("aws_cloudwatch_log_metric_filter.logged_errors")
        self.assertEqual((filtered["for_each"], filtered["log_group_name"], filtered["pattern"]),
                         ("${local.logged_errors}", "${each.value.group}", "${each.value.pattern}"))
        alarm = alarms()["logged_errors"]
        self.assertEqual((alarm["for_each"], alarm["watch"]["at_least"], alarm["watch"]["periods"], alarm["watch"]["missing"]),
                         ("${local.logged_errors}", 1, 1, "notBreaching"))
        self.assertIn("each.key", alarm["name"])


class AVisitorsBrokenScreenIsTold(unittest.TestCase):
    # 2026-12-26: the error screen wrote to the visitor's own console, so nobody here ever saw one.
    def test_a_broken_page_or_map_alarms_and_not_on_one_line_anyone_could_send(self):
        declared = aws_stack.contract()["alarms"]["screen_faults"]
        self.assertEqual(declared["kinds"], ["page_broken", "map_layers_missing", "map_failed"])
        self.assertGreater(declared["threshold"], 1)
        filtered = body("aws_cloudwatch_log_metric_filter.screen_broken")
        self.assertEqual(filtered["log_group_name"], "${aws_cloudwatch_log_group.gongzzang.name}")
        self.assertEqual(filtered["pattern"].replace("\\", ""),
                         '{ $.event = "${local.screen_faults.event}" && '
                         '(${join(" || ", [for kind in local.screen_faults.kinds : "$.kind = "${kind}""])}) }')
        watch = alarms()["screen_broken"]["watch"]
        self.assertEqual((watch["at_least"], watch["missing"]), ("${local.screen_faults.threshold}", "notBreaching"))


class BothDatabasesAlarmOnWhatOnlyAPersonRaises(unittest.TestCase):
    # RDS grows the disk alone; CPU, credits and latency wait for a class change, so both databases alarm on one list.
    def test_both_stacks_alarm_on_every_signal_of_the_contract_s_one_list(self):
        load = aws_stack.contract()["alarms"]["database"]["load"]
        self.assertEqual(set(load), {"storage-low", "cpu", "cpu-credits-charged", "read-latency", "write-latency",
                                     "transaction-ids", "load", "disk-io-credits", "disk-throughput-credits"})
        for name, signal in load.items():
            self.assertLessEqual(signal["period_seconds"] * signal["periods"], 7 * 86400, name)
            self.assertIn(signal["operator"], ("GreaterThanThreshold", "LessThanThreshold"), name)
            self.assertIn(signal["missing"], ("missing", "notBreaching"), name)
            # The stacks send a pN as an extended statistic, anything else as a statistic.
            self.assertRegex(signal["statistic"], r"^(Average|Minimum|Maximum|Sum|SampleCount|p\d+)$", name)
        alarm = alarms(aws_stack.BASE)["database_load"]
        self.assertEqual((alarm["for_each"], alarm["act"]), ("${local.contract.alarms.database.load}", "${each.value.then}"))
        self.assertEqual((alarm["watch"]["of"]["metric"], alarm["watch"]["periods"]), ("${each.value.metric}", "${each.value.periods}"))
        # What nobody can take back soon wakes somebody; what only makes it slow does not.
        self.assertEqual({name for name, signal in load.items() if signal.get("told") == "morning"}, {"load"})
        self.assertEqual(alarms(aws_stack.BASE)["database"]["told"], "morning")
        catalog = body("aws_cloudwatch_metric_alarm.database_load", aws_stack.PLATFORM / "infra" / "aws-lakekeeper")
        self.assertEqual(catalog["for_each"], "${local.platform.alarms.database.load}")


class EveryAlarmTakesOneWayToTheChannel(unittest.TestCase):
    # 2026-12-22: an alarm's own action reached the topic in CloudWatch's format and never the channel; custom
    # notifications did (contract alarms.route_reason).
    def test_every_alarm_is_made_by_the_one_part_that_asks_for_its_words(self):
        infra = aws_stack.PLATFORM / "infra"
        made = {path.relative_to(infra).as_posix() for path in infra.glob("*/*.tf")
                if re.search(r'resource "aws_cloudwatch_(metric|composite)_alarm"', path.read_text(encoding="utf-8"))}
        # The catalog's go with its server, and the probe's with the walks that take their place.
        self.assertEqual(made, {"alarm/main.tf", "aws-lakekeeper/alarms.tf", "aws/edge-probe.tf"})
        part = aws_stack.files_of([infra / "alarm" / "main.tf"])
        self.assertEqual({name for name, variable in part["variable"].items() if "default" in variable}, set(), "nothing may be left unsaid")
        for directory in (infra / "alarm", infra / "aws-lakekeeper", aws_stack.STACK):
            for type_, named in aws_stack.stack(directory)["resource"].items():
                if type_ == "aws_cloudwatch_metric_alarm":
                    for name, alarm in named.items():
                        self.assertEqual({"alarm_actions", "ok_actions", "insufficient_data_actions"} & set(alarm), set(), name)

    def test_the_rule_tells_every_alarm_of_the_account_and_its_ok_after_it(self):
        pattern = body("aws_cloudwatch_event_rule.alarm_state")["event_pattern"]
        for word in ('"aws.cloudwatch"', '"CloudWatch Alarm State Change"', '"$or"', '["ALARM"]', '["OK"]', '"anything-but"'):
            self.assertIn(word, pattern)
        # Into ALARM from any state, INSUFFICIENT_DATA too; into OK from ALARM alone. No name or prefix of a stack.
        self.assertEqual(pattern.count("previousState"), 1)
        self.assertNotIn("INSUFFICIENT_DATA", pattern)
        self.assertEqual(references(pattern), ["path.module"], "it names no alarm: a new one is told from the day it is made")
        # An alarm of us-east-1 (CloudFront's) reaches this rule through the bus, whole and under no rule of its own.
        relay, target = body("aws_cloudwatch_event_rule.alarm_state_global"), body("aws_cloudwatch_event_target.alarm_state_global")
        self.assertEqual((relay["region"], target["region"], references(relay["event_pattern"])), ("us-east-1", "us-east-1", []))
        self.assertNotIn("alarmName", relay["event_pattern"])
        self.assertEqual(target["arn"], "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default")
        # Left out: Application Auto Scaling's own, by name, and those whose words say that the morning tells them.
        self.assertEqual(sorted(set(re.findall(r'"([^"]*\*[^"]*)"', pattern))), ["TargetTracking-*"])
        self.assertIn("told.mark", pattern)
        self.assertIn("exists = false", pattern, "one made by hand with no words is told too")

    def test_the_target_publishes_a_custom_notification_through_its_own_role(self):
        target = body("aws_cloudwatch_event_target.alarm_state")
        self.assertEqual(target["arn"], "${aws_sns_topic.alarms.arn}")
        self.assertEqual(target["role_arn"], "${aws_iam_role.alarm_ok.arn}")
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        template, paths = transformer["input_template"], transformer["input_paths"]
        self.assertEqual(set(paths), {"alarm", "words", "was", "state", "time"}, "metadata only on this topic")
        for name in paths:
            self.assertIn(f"<{name}>", template, "a placeholder EventBridge substitutes, not an escaped one")
            template = template.replace(f"<{name}>", name)
        notification = json.loads(template)
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))
        self.assertEqual(notification["content"]["title"], "state: alarm")
        self.assertTrue(notification["content"]["description"].startswith("words"), "what nobody can do comes first")
        publish = aws_stack.statements("data.aws_iam_policy_document.alarm_ok")
        self.assertEqual([statement["actions"] for statement in publish.values()], [["sns:Publish"]])
        # The topic's policy is AWS's default owner statement, kept, and the contract's AWS services on this account's
        # behalf only (alarms.service_publishers: the front door's budget, W123; Cost Anomaly Detection).
        self.assertEqual(body("aws_sns_topic_policy.alarms")["policy"], "${data.aws_iam_policy_document.alarms_topic.json}")
        owner, services = body("data.aws_iam_policy_document.alarms_topic")["statement"]
        self.assertEqual(owner["condition"], [{"test": "StringEquals", "variable": "AWS:SourceOwner",
                                               "values": ["${local.contract.account.id}"]}])
        self.assertEqual((services["actions"], services["principals"]),
                         (["sns:Publish"], [{"type": "Service", "identifiers": "${local.contract.alarms.service_publishers}"}]))
        self.assertEqual(services["condition"], [{"test": "StringEquals", "variable": "aws:SourceAccount",
                                                  "values": ["${local.contract.account.id}"]}])
        self.assertEqual(json.loads((aws_stack.PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
                         ["alarms"]["service_publishers"], ["budgets.amazonaws.com", "costalerts.amazonaws.com"])


class AServiceThatCannotStartIsTold(unittest.TestCase):
    def test_ecs_s_own_events_of_every_service_are_told_and_none_is_named(self):
        rule, target = body("aws_cloudwatch_event_rule.service_cannot_start"), body("aws_cloudwatch_event_target.service_cannot_start")
        self.assertIn('"ECS Service Action"', rule["event_pattern"])
        self.assertEqual(references(rule["event_pattern"]), [])
        self.assertEqual((target["arn"], target["role_arn"]), ("${aws_sns_topic.alarms.arn}", "${aws_iam_role.alarm_ok.arn}"))
        [transformer] = target["input_transformer"]
        template = transformer["input_template"]
        for name in transformer["input_paths"]:
            self.assertIn(f"<{name}>", template)
        self.assertEqual(json.loads(template)["source"], "custom")


class EveryAlwaysOnServiceIsNamedNearItsLimit(unittest.TestCase):
    # W147 (owner 2026-12-16, structure before rules): one alarm a resource over every ECS service of the account, by a
    # Metrics Insights query grouped by service (a multi time series alarm), so no list of services can leave one out.
    def test_one_alarm_a_resource_queries_every_service_of_the_account(self):
        near = body("local.near_limit")
        self.assertEqual(sorted(near), ["cpu", "memory"])
        self.assertTrue(near["memory"]["query"].startswith("SELECT MAX(MemoryUtilization) "))
        self.assertTrue(near["cpu"]["query"].startswith("SELECT AVG(CPUUtilization) "))
        for resource in near.values():
            query = resource["query"]
            self.assertIn('FROM SCHEMA("AWS/ECS", ClusterName, ServiceName)', query)
            self.assertIn("GROUP BY ClusterName, ServiceName ORDER BY", query, "a contributor per service")
            self.assertNotIn("WHERE", query, "every service of every cluster, none named")
        alarm = alarms()["near_limit"]
        self.assertEqual((alarm["for_each"], alarm["told"]), ("${local.near_limit}", "morning"))
        self.assertEqual(alarm["watch"]["queries"], {"value": {"expression": "${each.value.query}", "period": 300}})
        self.assertEqual(alarm["watch"]["periods"], 3)

    def test_the_thresholds_are_the_contracts(self):
        near = body("local.near_limit")
        self.assertEqual(near["memory"]["percent"], "${local.contract.alarms.near_limit.memory_percent}")
        self.assertEqual(near["cpu"]["percent"], "${local.contract.alarms.near_limit.cpu_percent}")
        declared = aws_stack.contract()["alarms"]["near_limit"]
        self.assertEqual((declared["memory_percent"], declared["cpu_percent"]), (90, 90), "sustained 90 % (W147)")
        self.assertEqual(alarms()["near_limit"]["watch"]["over"], "${each.value.percent}")

if __name__ == "__main__":
    unittest.main()
