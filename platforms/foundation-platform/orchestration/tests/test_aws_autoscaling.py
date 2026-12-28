"""Size and count, the standard way (W136, owner approved 2026-12-11).

Compute Optimizer sizes a service's task (contract sizing: the platform stack enrolls the account, prod-check
rightsizing reads its recommendations) and ECS Service Auto Scaling sets how many tasks run (contract scaling).
Count follows the load, size follows what one copy needs: a service with target tracking on CPU gets only a
memory recommendation (Compute Optimizer user guide, Requirements for Amazon ECS services on Fargate), so the size
step never grows a task to absorb traffic the count should take.

- every service whose contract entry has a scaling, and only those, has a scalable target with its bounds and a
  target tracking policy on its average CPU at its target, with the contract's cooldowns;
- one whose load is open connections also tracks its average memory, and alarms when it stays grown for a day;
- a scaled service starts at its minimum and leaves its desired count to Application Auto Scaling;
- the daemon (one per deployment) has no scaling;
- the account's Compute Optimizer enrollment is the contract's.
"""

import unittest

import aws_stack
from aws_stack import body, references

CONTRACT = aws_stack.contract()
SCALED = {process["name"]: process["scaling"] for process in CONTRACT["dagster"]["services"].values() if "scaling" in process}
for block in ("identity", "gongzzang_app", "data_api", "listing_api", "member_api"):
    SCALED[CONTRACT[block]["service"]["name"]] = CONTRACT[block]["service"]["scaling"]


class CountFollowsTheLoad(unittest.TestCase):
    def test_each_scaling_is_bounded_and_aims_below_saturation(self):
        self.assertEqual(sorted(SCALED), ["dagster-webserver", "perfectory-platform-data-api", "perfectory-platform-gongzzang",
                                          "perfectory-platform-identity", "perfectory-platform-listing-api", "perfectory-platform-member-api"])
        for name, scaling in SCALED.items():
            self.assertEqual(set(scaling) - {"memory_target_percent"}, {"min_tasks", "max_tasks", "cpu_target_percent"}, name)
            self.assertLessEqual(1, scaling["min_tasks"], name)
            self.assertLess(scaling["min_tasks"], scaling["max_tasks"], name)
            self.assertLess(0, scaling["cpu_target_percent"], name)
            self.assertLess(scaling["cpu_target_percent"], 100, name)
            # It grows before the near-limit alarm, which would ask for a larger task.
            self.assertLess(scaling.get("memory_target_percent", 0), CONTRACT["alarms"]["near_limit"]["memory_percent"], name)
        self.assertNotIn("scaling", CONTRACT["dagster"]["services"]["daemon"], "a deployment has one daemon")

    def test_the_scaled_services_are_the_contracts(self):
        scaled = body("local.scaled_services")
        self.assertIn("local.dagster.services", references(scaled))
        self.assertIn("local.identity_service.scaling", references(scaled))
        # Gongzzang and the data API (coordinator 2026-12-22) only while they run: no service, no target.
        for service, running in (("gongzzang", "aws_ecs_service.gongzzang"), ("data_api", "local.data_api_running")):
            self.assertIn(f"local.{service}_service.scaling", references(scaled), service)
            self.assertIn(running, references(scaled), service)
        # The listing and the member API always run.
        for service in ("listing_api", "member_api"):
            self.assertIn(f"local.{service}_service.scaling", references(scaled), service)
        target = body("aws_appautoscaling_target.service")
        self.assertEqual(target["for_each"], "${local.scaled_services}")
        self.assertEqual((target["service_namespace"], target["scalable_dimension"]), ("ecs", "ecs:service:DesiredCount"))
        self.assertEqual((target["min_capacity"], target["max_capacity"]), ("${each.value.min_tasks}", "${each.value.max_tasks}"))
        self.assertIn("aws_ecs_cluster.platform.name", references(target["resource_id"]))

    def test_the_policy_tracks_the_services_cpu_at_the_contracts_target(self):
        policy = body("aws_appautoscaling_policy.service_cpu")
        self.assertEqual(policy["for_each"], "${local.scaled_services}")
        self.assertEqual(policy["policy_type"], "TargetTrackingScaling")
        [tracking] = policy["target_tracking_scaling_policy_configuration"]
        self.assertEqual(tracking["target_value"], "${each.value.cpu_target_percent}")
        self.assertEqual(tracking["scale_out_cooldown"], "${local.contract.scaling.scale_out_cooldown_seconds}")
        self.assertEqual(tracking["scale_in_cooldown"], "${local.contract.scaling.scale_in_cooldown_seconds}")
        self.assertEqual(tracking["predefined_metric_specification"], [{"predefined_metric_type": "ECSServiceAverageCPUUtilization"}])
        self.assertLess(CONTRACT["scaling"]["scale_out_cooldown_seconds"], CONTRACT["scaling"]["scale_in_cooldown_seconds"])

    def test_a_service_whose_connections_fill_its_memory_grows_on_memory_and_tells_when_it_stays_grown(self):
        # Load test 2026-12-27: 500 listening screens filled 82 % of the web's memory at 47 % CPU.
        self.assertEqual([name for name, scaling in SCALED.items() if "memory_target_percent" in scaling],
                         ["perfectory-platform-gongzzang", "perfectory-platform-member-api"])
        self.assertIn("local.scaled_services", references(body("local.memory_scaled_services")))
        policy, cpu = body("aws_appautoscaling_policy.service_memory"), body("aws_appautoscaling_policy.service_cpu")
        self.assertEqual(policy["for_each"], "${local.memory_scaled_services}")
        [tracking], [of_cpu] = (one["target_tracking_scaling_policy_configuration"] for one in (policy, cpu))
        self.assertEqual({**of_cpu, "target_value": "${each.value.memory_target_percent}",
                          "predefined_metric_specification": [{"predefined_metric_type": "ECSServiceAverageMemoryUtilization"}]}, tracking)
        self.assertNotEqual(policy["name"], cpu["name"])
        alarm = body("aws_cloudwatch_metric_alarm.scaled_out")
        self.assertEqual(alarm["for_each"], "${local.memory_scaled_services}")
        self.assertEqual((alarm["statistic"], alarm["period"], alarm["threshold"]), ("SampleCount", 3600, "${60 * each.value.min_tasks + 30}"))
        hours = "${local.contract.alarms.scaled_out.hours}"
        self.assertEqual((alarm["evaluation_periods"], alarm["datapoints_to_alarm"]), (hours, hours))

    def test_a_scaled_service_leaves_its_count_to_application_auto_scaling(self):
        identity = body("aws_ecs_service.identity")
        self.assertEqual(identity["desired_count"], "${local.identity_service.scaling.min_tasks}")
        for address, start in (("aws_ecs_service.gongzzang", "${local.gongzzang_service.scaling.min_tasks}"),
                               ("aws_ecs_service.data_api", "${local.data_api_service.scaling.min_tasks}"),
                               ("aws_ecs_service.listing_api", "${local.listing_api_service.scaling.min_tasks}"),
                               ("aws_ecs_service.member_api", "${local.member_api_service.scaling.min_tasks}")):
            self.assertEqual(body(address)["desired_count"], start, address)
        self.assertEqual(body("aws_ecs_service.data_api")["lifecycle"][0]["enabled"], "${local.data_api_running}")
        self.assertEqual(body("local.data_api_running"), "${local.data_api_service.scaling.min_tasks > 0}")
        self.assertEqual(body("local.gongzzang_running"), "${local.gongzzang_service.scaling.min_tasks > 0}")
        for address in ("aws_ecs_service.identity", "aws_ecs_service.dagster", "aws_ecs_service.gongzzang", "aws_ecs_service.data_api",
                        "aws_ecs_service.listing_api", "aws_ecs_service.member_api"):
            [lifecycle] = body(address)["lifecycle"]
            self.assertEqual(lifecycle["ignore_changes"], ["${desired_count}"], address)


class EachServiceNamesItsCapacity(unittest.TestCase):
    """Staff-only services on Fargate Spot, the sign-in and the daemon on demand (contract ecs.service_capacity_reason)."""

    def test_the_contract_names_each_always_on_service_s_provider(self):
        services = CONTRACT["dagster"]["services"]
        providers = {
            "webserver": services["webserver"]["capacity_provider"],
            "daemon": services["daemon"]["capacity_provider"],
            "code": CONTRACT["dagster"]["code_locations"]["foundation-aws"]["capacity_provider"],
            "identity": CONTRACT["identity"]["service"]["capacity_provider"],
        }
        self.assertEqual(providers, {"webserver": "FARGATE_SPOT", "daemon": "FARGATE", "code": "FARGATE_SPOT", "identity": "FARGATE"})
        self.assertIn("service_capacity_reason", CONTRACT["ecs"])

    def test_a_service_runs_on_its_provider_and_a_new_one_replaces_it(self):
        for address, provider, trigger in (
                ("aws_ecs_service.dagster", "each.value.capacity_provider", "terraform_data.service_capacity"),
                ("aws_ecs_service.code_server", "each.value.capacity_provider", "terraform_data.code_server_capacity"),
                ("aws_ecs_service.identity", "local.identity_service.capacity_provider", None)):
            service = body(address)
            self.assertEqual(service["launch_type"], f'${{{provider} == "FARGATE" ? "FARGATE" : null}}', address)
            self.assertIn(provider, references(service["dynamic"]), address)
            if trigger:
                [lifecycle] = service["lifecycle"]
                self.assertIn(trigger, references(lifecycle["replace_triggered_by"]), address)
        self.assertIn("local.service_capacity_providers", references(body("aws_ecs_cluster_capacity_providers.platform")["capacity_providers"]))


class EveryDeployRollsBack(unittest.TestCase):
    """Owner-approved 2026-12-21, after a deploy hung every sign-in: every service's deploy stops and goes back to the
    last healthy one when its new tasks never turn healthy, set in one place (local.deployment_circuit_breaker)."""

    def test_every_service_takes_the_one_circuit_breaker(self):
        self.assertEqual(body("local.deployment_circuit_breaker"), {"enable": True, "rollback": True})
        services = [address for address, _ in aws_stack.blocks() if address.startswith("aws_ecs_service.")]
        self.assertGreaterEqual(len(services), 8)
        for address in services:
            [breaker] = body(address)["deployment_circuit_breaker"]
            self.assertEqual(references(breaker), ["local.deployment_circuit_breaker.enable", "local.deployment_circuit_breaker.rollback"], address)


class SizeFollowsWhatOneCopyNeeds(unittest.TestCase):
    def test_the_account_is_enrolled_as_the_contract_says(self):
        self.assertEqual(CONTRACT["sizing"]["compute_optimizer"], "Active")
        self.assertEqual(body("aws_computeoptimizer_enrollment_status.account")["status"], "${local.contract.sizing.compute_optimizer}")


if __name__ == "__main__":
    unittest.main()
