"""Size and count, the standard way (W136, owner approved 2026-12-11; root ADR-0574's 2026-12-11 addendum).

Compute Optimizer sizes a service's task (contract sizing: the platform stack enrolls the account, prod-check
rightsizing reads its recommendations) and ECS Service Auto Scaling sets how many tasks run (contract scaling).
Count follows the load, size follows what one copy needs: a service with target tracking on CPU gets only a
memory recommendation (Compute Optimizer user guide, Requirements for Amazon ECS services on Fargate), so the size
step never grows a task to absorb traffic the count should take.

- every service whose contract entry has a scaling, and only those, has a scalable target with its bounds and a
  target tracking policy on its average CPU at its target, with the contract's cooldowns;
- a scaled service starts at its minimum and leaves its desired count to Application Auto Scaling;
- the daemon (one per deployment) has no scaling; identity, the members' sign-in, keeps one copy until launch and two
  from launch, one in each of two zones (contract at_launch, owner 2026-12-11): the launch values must exist and still
  differ from the current ones, so at_launch stays the list of what launch still changes;
- the account's Compute Optimizer enrollment is the contract's.
"""

import unittest

import aws_stack
from aws_stack import body, references

CONTRACT = aws_stack.contract()
SCALED = {process["name"]: process["scaling"] for process in CONTRACT["dagster"]["services"].values() if "scaling" in process}
SCALED[CONTRACT["identity"]["service"]["name"]] = CONTRACT["identity"]["service"]["scaling"]


class CountFollowsTheLoad(unittest.TestCase):
    def test_each_scaling_is_bounded_and_aims_below_saturation(self):
        self.assertEqual(sorted(SCALED), ["dagster-webserver", "perfectory-platform-identity"])
        for name, scaling in SCALED.items():
            self.assertEqual(set(scaling), {"min_tasks", "max_tasks", "cpu_target_percent"}, name)
            self.assertLessEqual(1, scaling["min_tasks"], name)
            self.assertLess(scaling["min_tasks"], scaling["max_tasks"], name)
            self.assertLess(0, scaling["cpu_target_percent"], name)
            self.assertLess(scaling["cpu_target_percent"], 100, name)
        self.assertNotIn("scaling", CONTRACT["dagster"]["services"]["daemon"], "a deployment has one daemon")

    def test_the_launch_checklist_names_only_what_launch_still_changes(self):
        launch = {path: wanted for path, wanted in CONTRACT["at_launch"].items() if path != "reason"}
        self.assertEqual(launch, {"identity.service.scaling.min_tasks": 2, "database.multi_az": True},
                         "the sign-in survives a task or a zone from launch; the database fails over")
        for path, wanted in launch.items():
            current = CONTRACT
            for part in path.split("."):
                current = current[part]
            self.assertNotEqual(current, wanted, f"{path} is already its launch value: take it out of at_launch")
        self.assertLessEqual(launch["identity.service.scaling.min_tasks"], SCALED["perfectory-platform-identity"]["max_tasks"])

    def test_the_scaled_services_are_the_contracts(self):
        scaled = body("local.scaled_services")
        self.assertIn("local.dagster.services", references(scaled))
        self.assertIn("local.identity_service.scaling", references(scaled))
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

    def test_a_scaled_service_leaves_its_count_to_application_auto_scaling(self):
        identity = body("aws_ecs_service.identity")
        self.assertEqual(identity["desired_count"], "${local.identity_service.scaling.min_tasks}")
        for address in ("aws_ecs_service.identity", "aws_ecs_service.dagster"):
            [lifecycle] = body(address)["lifecycle"]
            self.assertEqual(lifecycle["ignore_changes"], ["${desired_count}"], address)

    def test_the_staff_task_runs_on_its_schedule_alone(self):
        # One task while staff work, none otherwise: two scheduled actions, no policy.
        schedule = CONTRACT["staff"]["service"]["schedule"]
        self.assertEqual(set(schedule), {"timezone", "open", "close"})
        for key in ("open", "close"):
            self.assertRegex(schedule[key], r"^cron\(.+\)$")
        target = body("aws_appautoscaling_target.staff")
        self.assertEqual((target["min_capacity"], target["max_capacity"]), (0, 1))
        self.assertEqual(target["lifecycle"][0]["enabled"], "${local.staff_runs}")
        action = body("aws_appautoscaling_scheduled_action.staff")
        self.assertEqual(action["for_each"], "${local.staff_runs ? { open = 1, close = 0 } : {}}")
        self.assertEqual(action["schedule"], "${local.staff_service.schedule[each.key]}")
        self.assertEqual(action["timezone"], "${local.staff_service.schedule.timezone}")
        self.assertEqual(action["scalable_target_action"], [{"min_capacity": "${each.value}", "max_capacity": "${each.value}"}])
        self.assertEqual(target["resource_id"], action["resource_id"])
        [lifecycle] = body("aws_ecs_service.staff")["lifecycle"]
        self.assertEqual(lifecycle["ignore_changes"], ["${desired_count}"])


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


class SizeFollowsWhatOneCopyNeeds(unittest.TestCase):
    def test_the_account_is_enrolled_as_the_contract_says(self):
        self.assertEqual(CONTRACT["sizing"]["compute_optimizer"], "Active")
        self.assertEqual(body("aws_computeoptimizer_enrollment_status.account")["status"], "${local.contract.sizing.compute_optimizer}")


if __name__ == "__main__":
    unittest.main()
