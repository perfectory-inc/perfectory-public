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

import json
import re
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

    def test_the_daemon_alone_keeps_connections_as_many_as_the_budget_counts_for_it(self):
        # foundation_dagster/daemon_storage.py: who has the setting keeps them, and a run reads the same dagster.yaml.
        name = "DAGSTER_DAEMON_PG_CONNECTIONS"
        self.assertEqual([address for address, value in aws_stack.blocks() if name in str(value)], ["local.dagster_processes"])
        self.assertEqual({process: each["environment"] for process, each in self.processes.items()}, {
            "webserver": [],
            "daemon": [{"name": name, "value": "${tostring(local.contract.database.connection_budget.clients.dagster_daemon.per_task)}"}]})
        self.assertIn("local.dagster_processes[each.key].environment", body("aws_ecs_task_definition.dagster")["container_definitions"])
        self.assertNotIn(name, aws_stack.INSTANCE.read_text(encoding="utf-8"), "the launcher hands it to no run")
        self.assertIn(f'os.environ.get("{name}")', (aws_stack.PLATFORM / "orchestration" / "foundation_dagster" / "daemon_storage.py").read_text(encoding="utf-8"))

    def test_a_new_dagster_brings_the_database_to_its_tables_before_any_service_of_it_starts(self):
        # What the step does: test_dagster_aws_daemon_storage.py.
        step = body("terraform_data.dagster_migrate")
        self.assertEqual(step["triggers_replace"], "${var.dagster_service_image}")
        [run] = step["provisioner"]["local-exec"]
        self.assertIn("pre-deploy.sh", run["command"])
        self.assertIn('command = ["python", "-c", file("${path.module}/dagster-migrate.py")]', run["environment"])
        self.assertIn('aws_ecs_task_definition.dagster["webserver"].revision', run["environment"])
        for service in ("aws_ecs_service.dagster", "aws_ecs_service.code_server"):
            self.assertIn("${terraform_data.dagster_migrate}", body(service)["depends_on"], service)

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
        self.assertEqual(references(alarm["metric_name"]),
                         ["aws_cloudwatch_log_metric_filter.sensor_tick_failed.metric_transformation[0].name"])
        self.assertEqual(declared["window_minutes"] % 5, 0, "whole 5-minute periods")
        self.assertGreaterEqual(declared["window_minutes"], 15, "longer than a code server's restart in a deploy")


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
        filtered = body("aws_cloudwatch_log_metric_filter.logged_errors")
        self.assertEqual((filtered["for_each"], filtered["log_group_name"], filtered["pattern"]),
                         ("${local.logged_errors}", "${each.value.group}", "${each.value.pattern}"))
        alarm = body("aws_cloudwatch_metric_alarm.logged_errors")
        self.assertEqual((alarm["for_each"], alarm["statistic"], alarm["evaluation_periods"], alarm["threshold"],
                          alarm["comparison_operator"], alarm["treat_missing_data"]),
                         ("${local.logged_errors}", "Sum", 1, 1, "GreaterThanOrEqualToThreshold", "notBreaching"))
        self.assertIn("each.key", alarm["alarm_name"], "the channel shows the name alone")


class AVisitorsBrokenScreenIsTold(unittest.TestCase):
    # 2026-12-26: the error screen wrote to the visitor's own console, so nobody here ever saw one.
    def test_the_page_and_the_map_alarm_apart_and_not_on_one_line_anyone_could_send(self):
        declared = aws_stack.contract()["alarms"]["screen_faults"]
        self.assertEqual(declared["alarms"], {"page_broken": ["page_broken"], "map_broken": ["map_layers_missing", "map_failed"]})
        self.assertGreater(declared["threshold"], 1)
        filtered = body("aws_cloudwatch_log_metric_filter.screen_faults")
        self.assertEqual((filtered["for_each"], filtered["log_group_name"]),
                         ("${local.screen_faults.alarms}", "${aws_cloudwatch_log_group.gongzzang.name}"))
        self.assertEqual(filtered["pattern"].replace("\\", ""),
                         '{ $.event = "${local.screen_faults.event}" && '
                         '(${join(" || ", [for kind in each.value : "$.kind = "${kind}""])}) }')
        alarm = body("aws_cloudwatch_metric_alarm.screen_faults")
        self.assertEqual((alarm["for_each"], alarm["statistic"], alarm["threshold"], alarm["comparison_operator"],
                          alarm["treat_missing_data"]),
                         ("${local.screen_faults.alarms}", "Sum", "${local.screen_faults.threshold}",
                          "GreaterThanOrEqualToThreshold", "notBreaching"))
        self.assertIn("each.key", alarm["alarm_name"], "the channel shows the name alone")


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
        for directory, contract in ((aws_stack.BASE, "local.contract"),
                                    (aws_stack.PLATFORM / "infra" / "aws-lakekeeper", "local.platform")):
            alarm = body("aws_cloudwatch_metric_alarm.database_load", directory)
            self.assertEqual(alarm["for_each"], "${%s.alarms.database.load}" % contract, directory)
            self.assertEqual((alarm["metric_name"], alarm["threshold"], alarm["evaluation_periods"]),
                             ("${each.value.metric}", "${each.value.threshold}", "${each.value.periods}"))


class EveryAlarmTakesOneWayToTheChannel(unittest.TestCase):
    # 2026-12-22: an alarm's own action reached the topic in CloudWatch's format and never the channel; custom
    # notifications did (contract alarms.route_reason).
    def test_no_alarm_of_either_stack_has_an_action_of_its_own(self):
        for directory in (aws_stack.BASE, aws_stack.STACK, aws_stack.PLATFORM / "infra" / "aws-lakekeeper", aws_stack.PLATFORM / "infra" / "cdn"):
            alarms = [(address, value) for address, value in aws_stack.blocks(directory)
                      if address.startswith(("aws_cloudwatch_metric_alarm.", "aws_cloudwatch_composite_alarm."))]
            self.assertTrue(alarms, directory)
            for address, value in alarms:
                self.assertEqual({"alarm_actions", "ok_actions", "insufficient_data_actions"} & set(value), set(), address)

    def test_the_rule_tells_every_alarm_of_the_account_and_its_ok_after_it(self):
        pattern = body("aws_cloudwatch_event_rule.alarm_state")["event_pattern"]
        for word in ('"aws.cloudwatch"', '"CloudWatch Alarm State Change"', '"$or"', '["ALARM"]', '["OK"]', '"anything-but"'):
            self.assertIn(word, pattern)
        # Into ALARM from any state, INSUFFICIENT_DATA too; into OK from ALARM alone. No name or prefix of a stack.
        self.assertEqual(pattern.count("previousState"), 1)
        self.assertNotIn("INSUFFICIENT_DATA", pattern)
        self.assertEqual(references(pattern), [], "it names no alarm: a new one is told from the day it is made")
        # An alarm of us-east-1 (CloudFront's) reaches this rule through the bus, whole and under no rule of its own.
        relay, target = body("aws_cloudwatch_event_rule.alarm_state_global"), body("aws_cloudwatch_event_target.alarm_state_global")
        self.assertEqual((relay["region"], target["region"], references(relay["event_pattern"])), ("us-east-1", "us-east-1", []))
        self.assertNotIn("alarmName", relay["event_pattern"])
        self.assertEqual(target["arn"], "arn:aws:events:${local.contract.region}:${local.contract.account.id}:event-bus/default")
        # Left out by name: Application Auto Scaling's own, and going into ALARM the near-limit ones (told by service).
        self.assertEqual(sorted(set(re.findall(r'"([^"]*\*[^"]*)"', pattern))), ["*-near-limit", "TargetTracking-*"])
        for address, value in aws_stack.blocks():
            if address.startswith("aws_cloudwatch_metric_alarm."):
                self.assertEqual(value["alarm_name"].endswith("-near-limit"), address.endswith(".near_limit"), address)

    def test_the_target_publishes_a_custom_notification_through_its_own_role(self):
        target = body("aws_cloudwatch_event_target.alarm_state")
        self.assertEqual(target["arn"], "${aws_sns_topic.alarms.arn}")
        self.assertEqual(target["role_arn"], "${aws_iam_role.alarm_ok.arn}")
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        template, paths = transformer["input_template"], transformer["input_paths"]
        self.assertEqual(set(paths), {"alarm", "was", "state", "time"}, "metadata only on this topic")
        for name in paths:
            self.assertIn(f"<{name}>", template, "a placeholder EventBridge substitutes, not an escaped one")
            template = template.replace(f"<{name}>", name)
        notification = json.loads(template)
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))
        self.assertEqual(notification["content"]["title"], "state: alarm")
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
        alarm = body("aws_cloudwatch_metric_alarm.near_limit")
        self.assertEqual(alarm["for_each"], "${local.near_limit}")
        [query] = alarm["metric_query"]
        self.assertEqual((query["expression"], query["period"], query["return_data"]), ("${each.value.query}", 300, True))
        self.assertEqual(alarm["evaluation_periods"], 3)
        for address, _ in aws_stack.blocks(aws_stack.PLATFORM / "infra" / "aws-lakekeeper"):
            self.assertFalse(address.startswith("aws_cloudwatch_metric_alarm.near_limit"), "one alarm, not one a stack")

    def test_each_service_that_crosses_is_named_in_the_channel(self):
        rule = body("aws_cloudwatch_event_rule.near_limit_contributor")
        pattern = rule["event_pattern"]
        for word in ('"aws.cloudwatch"', '"CloudWatch Alarm Contributor State Change"', '["ALARM"]'):
            self.assertIn(word, pattern)
        self.assertIn("aws_cloudwatch_metric_alarm.near_limit", references(pattern))
        target = body("aws_cloudwatch_event_target.near_limit_contributor")
        self.assertEqual((target["arn"], target["role_arn"]), ("${aws_sns_topic.alarms.arn}", "${aws_iam_role.alarm_ok.arn}"))
        transformer = target["input_transformer"][0] if isinstance(target["input_transformer"], list) else target["input_transformer"]
        self.assertEqual(transformer["input_paths"]["service"], "$.detail.alarmContributor.attributes.ServiceName")
        notification = json.loads(transformer["input_template"].replace("<service>", "s").replace("<cluster>", "c")
                                  .replace("<alarm>", "a").replace("<time>", "t"))
        self.assertEqual((notification["version"], notification["source"]), ("1.0", "custom"))

    def test_the_thresholds_are_the_contracts(self):
        near = body("local.near_limit")
        self.assertEqual(near["memory"]["percent"], "${local.contract.alarms.near_limit.memory_percent}")
        self.assertEqual(near["cpu"]["percent"], "${local.contract.alarms.near_limit.cpu_percent}")
        declared = aws_stack.contract()["alarms"]["near_limit"]
        self.assertEqual((declared["memory_percent"], declared["cpu_percent"]), (90, 90), "sustained 90 % (W147)")
        self.assertEqual(body("aws_cloudwatch_metric_alarm.near_limit")["threshold"], "${each.value.percent}")

if __name__ == "__main__":
    unittest.main()
