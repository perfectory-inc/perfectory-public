"""The webserver and the daemon on AWS are each their own always-on service, sized in the contract (root
ADR-0616 §1, coordinator 2026-11-27).

Read from the stack and the contract as their parsers read them (aws_stack.py). Until 2026-11-27 (W101b) both
were the two essential containers of one task of 0.5 vCPU and 2 GB: neither could be sized or deployed alone, a
webserver that died stopped the daemon with it, and every deploy, which stops the one daemon first, took the UI
down too. Dagster 1.13 (deploying-dagster-as-a-service): a deployment may run several webservers and a single
daemon.

Every always-on service is named before it outgrows its task (root ADR-0574 §5, contract alarms.near_limit):
on ai-server foundation-api sat at its memory cap for two weeks and was killed 69 times (root ADR-0573), and the
daemon stood at 379 of its 384 MiB on 2026-11-19. On AWS the sizes are Fargate's smallest, and the daemon's
CPU grows with every lane's sensors.

The channel hears an alarm and its end, not a deploy or a new alarm (contract alarms.not_running, alarms.ok_reason):
on 2026-11-27 the applies of #1770 and #1771 sent ALARM and OK to Slack for services that were running. The new
services had no sample yet (missing counts as breaching for not-running), and every new alarm's own OK action
fired as it left INSUFFICIENT_DATA. So not-running waits a window longer than a deploy's stop, and an OK is sent
only by one EventBridge rule, after ALARM.
"""

import json
import unittest

import aws_stack
from aws_stack import body, references

PER_SERVICE = ("aws_ecs_task_definition.dagster", "aws_ecs_service.dagster", "aws_cloudwatch_metric_alarm.dagster_not_running")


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

    def test_each_service_has_its_not_running_alarm(self):
        alarm = body("aws_cloudwatch_metric_alarm.dagster_not_running")
        self.assertIn("aws_ecs_service.dagster", references(alarm["dimensions"]))
        self.assertIn("each.key", references(alarm["alarm_name"]))
        self.assertEqual(alarm["alarm_actions"], ["${aws_sns_topic.alarms.arn}"])

    def test_not_running_waits_the_contracts_window_of_one_minute_periods_all_breaching(self):
        alarm = body("aws_cloudwatch_metric_alarm.dagster_not_running")
        window = "${local.contract.alarms.not_running.window_minutes}"
        self.assertEqual(alarm["period"], 60)
        self.assertEqual((alarm["evaluation_periods"], alarm["datapoints_to_alarm"]), (window, window))
        self.assertEqual(alarm["treat_missing_data"], "breaching")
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
        alarm = body("aws_cloudwatch_metric_alarm.sensor_ticks_failing")
        self.assertEqual((alarm["statistic"], alarm["period"], alarm["threshold"], alarm["comparison_operator"]),
                         ("Sum", 300, 1, "GreaterThanOrEqualToThreshold"))
        self.assertEqual(alarm["evaluation_periods"], "${local.contract.alarms.sensor_ticks_failing.window_minutes / 5}")
        self.assertEqual(alarm["datapoints_to_alarm"], alarm["evaluation_periods"])
        self.assertEqual(alarm["alarm_actions"], ["${aws_sns_topic.alarms.arn}"])
        self.assertEqual(references(alarm["metric_name"]),
                         ["aws_cloudwatch_log_metric_filter.sensor_tick_failed.metric_transformation[0].name"])
        self.assertEqual(declared["window_minutes"] % 5, 0, "whole 5-minute periods")
        self.assertGreaterEqual(declared["window_minutes"], 15, "longer than a code server's restart in a deploy")


class AnOkIsSentOnlyAfterAnAlarm(unittest.TestCase):
    ALARMS = ("aws_cloudwatch_metric_alarm.dagster_not_running", "aws_cloudwatch_metric_alarm.near_limit",
              "aws_cloudwatch_metric_alarm.database_storage_low", "aws_cloudwatch_metric_alarm.database",
              "aws_cloudwatch_metric_alarm.nat_saturated", "aws_cloudwatch_metric_alarm.ai_node_silent",
              "aws_cloudwatch_metric_alarm.ai_node_root_disk", "aws_cloudwatch_metric_alarm.sensor_ticks_failing")

    def test_no_alarm_has_ok_actions(self):
        for address, value in aws_stack.blocks():
            if address.startswith("aws_cloudwatch_metric_alarm."):
                self.assertNotIn("ok_actions", value, address)
                self.assertNotIn("insufficient_data_actions", value, address)

    def test_the_rule_matches_alarm_to_ok_of_every_alarm_of_the_stack(self):
        alarms = {address for address, _ in aws_stack.blocks() if address.startswith("aws_cloudwatch_metric_alarm.")}
        self.assertEqual(alarms, set(self.ALARMS), "a new alarm joins local.alarm_arns")
        named = references(body("local.alarm_arns"))
        for address in self.ALARMS:
            self.assertTrue(any(reference.startswith(address) for reference in named), address)
        rule = body("aws_cloudwatch_event_rule.alarm_ok_after_alarm")
        self.assertIn("local.alarm_arns", references(rule["event_pattern"]))
        pattern = rule["event_pattern"]
        for word in ('"aws.cloudwatch"', '"CloudWatch Alarm State Change"', "previousState", '["ALARM"]', '["OK"]'):
            self.assertIn(word, pattern)

    def test_the_target_publishes_a_custom_notification_through_its_own_role(self):
        target = body("aws_cloudwatch_event_target.alarm_ok_after_alarm")
        self.assertEqual(target["arn"], "${aws_sns_topic.alarms.arn}")
        self.assertEqual(target["role_arn"], "${aws_iam_role.alarm_ok.arn}")
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        template = transformer["input_template"]
        self.assertIn("<alarm>", template, "a placeholder EventBridge substitutes, not an escaped one")
        notification = json.loads(template.replace("<alarm>", "a").replace("<time>", "t"))
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))
        self.assertEqual(set(transformer["input_paths"]), {"alarm", "time"}, "metadata only on this topic")
        publish = aws_stack.statements("data.aws_iam_policy_document.alarm_ok")
        self.assertEqual([statement["actions"] for statement in publish.values()], [["sns:Publish"]])
        # The topic's policy is AWS's default owner statement, kept, and the contract's AWS services on this account's
        # behalf only (alarms.service_publishers: the front door's budget, W123).
        self.assertEqual(body("aws_sns_topic_policy.alarms")["policy"], "${data.aws_iam_policy_document.alarms_topic.json}")
        owner, services = body("data.aws_iam_policy_document.alarms_topic")["statement"]
        self.assertEqual(owner["condition"], [{"test": "StringEquals", "variable": "AWS:SourceOwner",
                                               "values": ["${local.contract.account.id}"]}])
        self.assertEqual((services["actions"], services["principals"]),
                         (["sns:Publish"], [{"type": "Service", "identifiers": "${local.contract.alarms.service_publishers}"}]))
        self.assertEqual(services["condition"], [{"test": "StringEquals", "variable": "aws:SourceAccount",
                                                  "values": ["${local.contract.account.id}"]}])
        self.assertEqual(json.loads((aws_stack.PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
                         ["alarms"]["service_publishers"], ["budgets.amazonaws.com"])


class EveryAlwaysOnServiceIsNamedNearItsLimit(unittest.TestCase):
    def test_every_always_on_service_has_a_memory_and_a_cpu_alarm(self):
        services = references(body("local.always_on_services"))
        self.assertIn("aws_ecs_service.dagster", services)
        self.assertIn("aws_ecs_service.code_server", services)
        self.assertIn("local.dagster.services", services)
        self.assertIn("local.code_locations", services)
        near = body("local.near_limit")
        self.assertEqual(sorted(near), ["cpu", "memory"])
        self.assertEqual((near["memory"]["metric"], near["memory"]["statistic"]), ("MemoryUtilization", "Maximum"))
        self.assertEqual((near["cpu"]["metric"], near["cpu"]["statistic"]), ("CPUUtilization", "Average"))
        alarm = body("aws_cloudwatch_metric_alarm.near_limit")
        self.assertIn("local.always_on_services", references(alarm["for_each"]))
        self.assertIn("local.near_limit", references(alarm["for_each"]))
        self.assertEqual(alarm["alarm_actions"], ["${aws_sns_topic.alarms.arn}"])

    def test_the_thresholds_are_the_contracts(self):
        near = body("local.near_limit")
        self.assertEqual(near["memory"]["percent"], "${local.contract.alarms.near_limit.memory_percent}")
        self.assertEqual(near["cpu"]["percent"], "${local.contract.alarms.near_limit.cpu_percent}")
        declared = aws_stack.contract()["alarms"]["near_limit"]
        for key in ("memory_percent", "cpu_percent"):
            self.assertTrue(0 < declared[key] < 100, key)
        self.assertIn("local.near_limit", references(body("aws_cloudwatch_metric_alarm.near_limit")["threshold"]))

    def test_no_service_of_either_stack_is_left_out(self):
        # W147 (coordinator 2026-12-16): one alarm pair per always-on service, generated from the stack's services; a new
        # service joins its stack's always_on_services, or this fails. Both stacks share the contract's shares.
        lakekeeper = aws_stack.PLATFORM / "infra" / "aws-lakekeeper"
        for directory in (aws_stack.STACK, lakekeeper):
            services = {address for address, _ in aws_stack.blocks(directory) if address.startswith("aws_ecs_service.")}
            named = references(body("local.always_on_services", directory))
            for address in services:
                self.assertTrue(any(reference.startswith(address) for reference in named), f"{directory.name}: {address}")
        near = body("local.near_limit", lakekeeper)
        self.assertEqual(near["memory"]["percent"], "${local.platform.alarms.near_limit.memory_percent}")
        self.assertEqual(near["cpu"]["percent"], "${local.platform.alarms.near_limit.cpu_percent}")
        alarm = body("aws_cloudwatch_metric_alarm.near_limit", lakekeeper)
        self.assertEqual(alarm["alarm_actions"], ["${data.aws_sns_topic.alarms[0].arn}"])
        declared = aws_stack.contract()["alarms"]["near_limit"]
        self.assertEqual((declared["memory_percent"], declared["cpu_percent"]), (90, 90), "sustained 90 % (W147)")


if __name__ == "__main__":
    unittest.main()
