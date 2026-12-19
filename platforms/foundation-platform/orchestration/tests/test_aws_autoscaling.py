"""Size and count, the standard way (W136, owner approved 2026-12-11; root ADR-0574's 2026-12-11 addendum).

Compute Optimizer sizes a service's task (contract sizing: the platform stack enrolls the account, prod-check
rightsizing reads its recommendations) and ECS Service Auto Scaling sets how many tasks run (contract scaling).
Count follows the load, size follows what one copy needs: a service with target tracking on CPU gets only a
memory recommendation (Compute Optimizer user guide, Requirements for Amazon ECS services on Fargate), so the size
step never grows a task to absorb traffic the count should take.

- every service whose contract entry has a scaling, and only those, has a scalable target with its bounds and a
  target tracking policy on its average CPU at its target, with the contract's cooldowns;
- a scaled service starts at its minimum and leaves its desired count to Application Auto Scaling;
- the daemon (one per deployment) has no scaling; launch is one copy of everything in one zone (owner 2026-12-19), so
  identity starts at one task and the database stays Single-AZ, and no launch checklist remains;
- the account's Compute Optimizer enrollment is the contract's.
"""

import unittest

import aws_stack
from aws_stack import body, references

CONTRACT = aws_stack.contract()
SCALED = {process["name"]: process["scaling"] for process in CONTRACT["dagster"]["services"].values() if "scaling" in process}
SCALED[CONTRACT["identity"]["service"]["name"]] = CONTRACT["identity"]["service"]["scaling"]
SCALED[CONTRACT["listing_api"]["service"]["name"]] = CONTRACT["listing_api"]["service"]["scaling"]


class CountFollowsTheLoad(unittest.TestCase):
    def test_each_scaling_is_bounded_and_aims_below_saturation(self):
        self.assertEqual(sorted(SCALED), ["dagster-webserver", "perfectory-platform-identity", "perfectory-platform-listing-api"])
        for name, scaling in SCALED.items():
            # Bounds only; the target is the contract's one, overridden only with a measured reason.
            self.assertIn(set(scaling), ({"min_tasks", "max_tasks"}, {"min_tasks", "max_tasks", "cpu_target_percent", "cpu_target_reason"}), name)
            self.assertLessEqual(1, scaling["min_tasks"], name)
            self.assertLess(scaling["min_tasks"], scaling["max_tasks"], name)
        target = CONTRACT["scaling"]["cpu_target_percent"]
        self.assertLess(0, target)
        self.assertLess(target, 100)
        # Until the load test measures each service's break point, the one value says it is temporary.
        self.assertIn("임시, 부하 시험 전", CONTRACT["scaling"]["cpu_target_reason"])
        self.assertNotIn("scaling", CONTRACT["dagster"]["services"]["daemon"], "a deployment has one daemon")
        # The index lane writes the one engine its Cloud Map name finds: a second data API task would serve a stale index.
        self.assertNotIn("scaling", CONTRACT["data_api"]["service"])

    def test_launch_is_one_copy_in_one_zone(self):
        self.assertNotIn("at_launch", CONTRACT)
        self.assertEqual(CONTRACT["identity"]["service"]["scaling"]["min_tasks"], 1)
        self.assertFalse(CONTRACT["database"]["multi_az"])

    def test_the_scaled_services_are_the_contracts(self):
        scaled = body("local.scaled_services")
        self.assertIn("local.dagster.services", references(scaled))
        self.assertIn("local.identity_service.scaling", references(scaled))
        self.assertIn("local.listing_api_service.scaling", references(scaled))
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
        self.assertEqual(tracking["target_value"], '${lookup(each.value, "cpu_target_percent", local.contract.scaling.cpu_target_percent)}')
        self.assertEqual(tracking["scale_out_cooldown"], "${local.contract.scaling.scale_out_cooldown_seconds}")
        self.assertEqual(tracking["scale_in_cooldown"], "${local.contract.scaling.scale_in_cooldown_seconds}")
        self.assertEqual(tracking["predefined_metric_specification"], [{"predefined_metric_type": "ECSServiceAverageCPUUtilization"}])
        self.assertLess(CONTRACT["scaling"]["scale_out_cooldown_seconds"], CONTRACT["scaling"]["scale_in_cooldown_seconds"])

    def test_a_scaled_service_leaves_its_count_to_application_auto_scaling(self):
        identity = body("aws_ecs_service.identity")
        self.assertEqual(identity["desired_count"], "${local.identity_service.scaling.min_tasks}")
        self.assertEqual(body("aws_ecs_service.listing_api")["desired_count"], "${local.listing_api_service.scaling.min_tasks}")
        for address in ("aws_ecs_service.identity", "aws_ecs_service.dagster", "aws_ecs_service.listing_api"):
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


class SizeFollowsWhatOneCopyNeeds(unittest.TestCase):
    def test_the_account_is_enrolled_as_the_contract_says(self):
        self.assertEqual(CONTRACT["sizing"]["compute_optimizer"], "Active")
        self.assertEqual(body("aws_computeoptimizer_enrollment_status.account")["status"], "${local.contract.sizing.compute_optimizer}")


if __name__ == "__main__":
    unittest.main()
