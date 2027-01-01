"""The platform's way out (W128 L3; infra/aws-base nat.tf, contract network.egress): one NAT instance, fck-nat's official
module, with one Elastic IP.

- the module is pinned to one exact version, as every module of a stack CI applies (a range would let a new release
  of someone else's code reach an apply unreviewed); a module copied into the stack (a local source) has no registry
  pin, so its directory's upstream.json names the upstream and the exact release it was copied from (fck-nat since
  #2491, W147);
- its role carries the workload boundary and is named within the managed names (its role, policy and instance profile
  take the module's name), it has no SSM policy and no SSH (no shell into it), and it replaces a failed instance itself;
- it routes the private subnets' route table, and its address is the Elastic IP the stack makes;
- the contract names every lane or check that keeps a public IP of its own, each with its reason (the load test alone), and the address-filtering providers it knows.
"""

from __future__ import annotations

import json
import re
import unittest

import aws_stack
from aws_stack import body

PLATFORM = aws_stack.PLATFORM
STACK = PLATFORM / "infra" / "aws"
BASE = PLATFORM / "infra" / "aws-base"


EXACT = r"^\d+\.\d+\.\d+$"


def pinned(stack_dir, module) -> tuple[str, str]:
    """(source, exact version) of a module: the registry's pin, or a local copy's upstream.json."""
    if module["source"].startswith("./"):
        upstream = json.loads((stack_dir / module["source"] / "upstream.json").read_text(encoding="utf-8"))
        return upstream["source"], upstream["version"]
    return module["source"], module.get("version", "")


class TheNatInstance(unittest.TestCase):
    def test_every_module_of_a_ci_stack_is_pinned_to_one_version(self) -> None:
        for name, stack in aws_stack.contract()["ci"]["stacks"].items():
            stack_dir = PLATFORM / stack["dir"]
            for address, module in aws_stack.stack(stack_dir)["module"].items():
                if module["source"].startswith("../"):
                    continue  # our own, shared by the stacks: it moves with them
                with self.subTest(f"{name}: module.{address}"):
                    if module["source"].startswith("./"):
                        self.assertNotIn("version", module, "a local copy takes no registry version")
                    self.assertRegex(pinned(stack_dir, module)[1], EXACT)

    def test_the_module_its_role_and_its_route(self) -> None:
        nat = aws_stack.stack(BASE)["module"]["nat"]
        self.assertEqual(pinned(BASE, nat), ("RaJiska/fck-nat/aws", "1.6.1"))
        self.assertEqual(nat["name"], "${local.project}-nat")
        self.assertIn(f"{aws_stack.contract()['tags']['project']}", aws_stack.contract()["ci"]["managed_names"])
        self.assertEqual(nat["permissions_boundary_arn"], "${local.workload_boundary}")
        self.assertEqual((nat["attach_ssm_policy"], nat["use_ssh"], nat["ha_mode"]), (False, False, True))
        self.assertEqual(nat["eip_allocation_ids"], ["${aws_eip.nat.allocation_id}"])
        self.assertTrue(nat["update_route_tables"])
        self.assertEqual(nat["route_tables_ids"], {"private": "${aws_route_table.private.id}"})
        self.assertEqual((nat["subnet_id"], nat["instance_type"]),
                         ("${aws_subnet.public[local.egress.nat.zone].id}", "${local.egress.nat.instance_type}"))
        # W147: a new type or zone rolls the instance at the apply, by the module's instance refresh.
        self.assertIs(nat["auto_rollout"], True)
        # One image by its exact name: the module's own default is the newest the publisher has.
        self.assertEqual(nat["ami_id"], "${data.aws_ami.nat.id}")
        self.assertEqual(body("data.aws_ami.nat", BASE)["filter"], [{"name": "name", "values": ["${local.egress.nat.image}"]}])
        self.assertRegex(aws_stack.contract()["network"]["egress"]["nat"]["image"], r"^fck-nat-al2023-hvm-[\d.]+-\d{8}-arm64-ebs$")
        # The private route table has no route of its own: the module's is the one way out.
        self.assertNotIn("route", body("aws_route_table.private", BASE))
        self.assertEqual(aws_stack.stack(BASE)["output"]["nat_public_ip"]["value"], "${aws_eip.nat.public_ip}")

    def test_a_saturated_way_out_alarms_at_a_share_of_its_type_s_own_baseline(self) -> None:
        # coordinator 2026-12-08: the first size sat at its baseline for an hour before a load failed, unseen.
        alarm = body("aws_cloudwatch_metric_alarm.nat_saturated", BASE)
        self.assertEqual((alarm["namespace"], alarm["metric_name"], alarm["statistic"], alarm["period"]),
                         ("AWS/EC2", "NetworkOut", "Sum", 300))
        # By the group: the module's group is named by the module (ha_mode), so a replaced instance keeps the alarm.
        self.assertEqual(alarm["dimensions"], {"AutoScalingGroupName": "${module.nat.name}"})
        self.assertEqual(alarm["threshold"], "${local.nat_baseline_bytes_per_period * local.nat_saturated.percent / 100}")
        self.assertEqual(body("data.aws_ec2_instance_type.nat", BASE)["instance_type"], "${local.egress.nat.instance_type}")
        saturated = aws_stack.contract()["alarms"]["nat_saturated"]
        self.assertEqual(saturated["window_minutes"] % 5, 0, "whole 5-minute periods")
        self.assertTrue(0 < saturated["percent"] < 100)


class TheWayOutOverIpv6(unittest.TestCase):
    """infra/aws-base ipv6.tf: what has an IPv6 address is reached past the NAT, and nothing comes in."""

    LAKEKEEPER = PLATFORM / "infra" / "aws-lakekeeper"

    def test_the_private_subnets_go_out_and_nothing_comes_in(self) -> None:
        self.assertIs(body("aws_vpc.platform", BASE)["assign_generated_ipv6_cidr_block"], True)
        route = body("aws_route.private_ipv6", BASE)
        self.assertEqual((route["route_table_id"], route["destination_ipv6_cidr_block"], route["egress_only_gateway_id"]),
                         ("${aws_route_table.private.id}", "::/0", "${aws_egress_only_internet_gateway.platform.id}"))
        self.assertNotIn("ipv6_cidr_block", body("aws_subnet.public", BASE))
        for stack in (STACK, self.LAKEKEEPER):
            for name, rule in aws_stack.stack(stack)["resource"]["aws_vpc_security_group_ingress_rule"].items():
                self.assertNotIn("cidr_ipv6", rule, name)

    def test_an_address_is_given_only_once_its_way_out_stands(self) -> None:
        # A client tries an IPv6 address first, and a group with no IPv6 rule drops the attempt without an answer.
        subnet = body("aws_subnet.private", BASE)
        self.assertIs(subnet["assign_ipv6_address_on_creation"], True)
        # The groups' rules are the next stack's: a base with no service yet has no client to try one.
        self.assertEqual(subnet["depends_on"], ["${aws_route.private_ipv6}"])

    def test_every_group_with_a_way_out_over_ipv4_has_it_over_ipv6(self) -> None:
        def group(rule: dict) -> str:
            return re.search(r"aws_security_group\.(\w+)", rule["security_group_id"]).group(1)
        rules = aws_stack.stack()["resource"]["aws_vpc_security_group_egress_rule"]
        internet = {(group(rule), str(rule["from_port"])) for rule in rules.values() if rule.get("cidr_ipv4") == "0.0.0.0/0"}
        # Named in ipv6-rules.tf: SES's SMTP endpoint has no IPv6 address.
        internet -= {("identity_mail", "${local.contract.identity.smtp.port}")}
        text = (STACK / "ipv6-rules.tf").read_text(encoding="utf-8")
        https, tunnels = text.split("ipv6_https = {", 1)[1].split("ipv6_tunnels = ", 1)
        named = {(name, "443") for name in re.findall(r"aws_security_group\.(\w+)\.id", https)}
        named |= {(name, "${local.tunnel_edge_port}") for name in re.findall(r"aws_security_group\.(\w+)\.id", tunnels.split("resource ", 1)[0])}
        self.assertEqual(internet, named)
        catalog = aws_stack.stack(self.LAKEKEEPER)["resource"]["aws_vpc_security_group_egress_rule"]
        internet = {group(rule) for rule in catalog.values() if isinstance(rule.get("for_each"), (dict, str)) and "0.0.0.0/0" in str(rule["for_each"])}
        text = (self.LAKEKEEPER / "ipv6.tf").read_text(encoding="utf-8")
        self.assertEqual(internet, set(re.findall(r"aws_security_group\.(\w+)\.id", text)))


class NoTaskHoldsAPublicAddress(unittest.TestCase):
    """Every task of the stacks sits in the private subnets with no public IPv4 address and goes out through the NAT
    instance: the services, the one-off tasks (pre-deploy.sh, probe.sh) and so the runs, which take the daemon's network
    (dagster.yaml use_current_ecs_task_config) and give it to their Pipes tasks (collect_lane.child_task_kwargs). A
    lane or check that must keep its own address is an exception the contract names (network.egress.exceptions): the load
    test's instances alone, which the launcher starts in the public subnets with their own group, but for
    a scenario whose egress is nat (the login's), which it starts in the NAT's private subnet."""

    STACKS = (BASE, STACK, PLATFORM / "infra" / "aws-lakekeeper")

    def test_no_service_and_no_one_off_task_asks_for_a_public_address(self) -> None:
        contract = aws_stack.contract()
        self.assertEqual(list(contract["network"]["egress"]["exceptions"]), [contract["checks"]["load"]["name"]])
        # The one public address: the launcher's load branch, in check.tf alone.
        for directory in self.STACKS:
            for path in sorted(directory.glob("*.tf")):
                text = path.read_text(encoding="utf-8")
                expected = 1 if path == STACK / "check.tf" else 0
                self.assertEqual(text.count("? 'DISABLED' : 'ENABLED' %}"), expected, path.name)
                self.assertEqual(text.count('AssignPublicIp = "ENABLED"'), 0, path.name)
                self.assertEqual(text.count("aws_subnet.public : subnet.id"), expected, path.name)
        for directory in self.STACKS:
            for path in sorted(directory.glob("*.tf")):
                text = path.read_text(encoding="utf-8")
                self.assertNotRegex(text, r"assign_public_ip\s*=\s*true", path.name)
                self.assertNotRegex(text, r"SUBNETS\s*=.*aws_subnet\.public", path.name)
                self.assertNotIn("aws_subnets.public", text, path.name)
            for path in sorted(directory.glob("*.sh")):
                text = path.read_text(encoding="utf-8")
                self.assertNotIn("assignPublicIp=ENABLED", text, path.name)
                self.assertNotIn("tag:tier,Values=public", text, path.name)

    def test_every_service_sits_in_the_private_subnets(self) -> None:
        for directory in self.STACKS:
            for name, service in aws_stack.stack(directory)["resource"].get("aws_ecs_service", {}).items():
                [network] = service["network_configuration"]
                self.assertIs(network["assign_public_ip"], False, f"{directory.name}: {name}")
                self.assertIn(network["subnets"], ("${[for subnet in data.aws_subnet.private : subnet.id]}", "${local.subnets}",
                                                   "${local.dagster_processes[each.key].subnets}",
                                                   # Identity: two zones from two copies, else the NAT's.
                                                   "${local.identity_service.scaling.min_tasks > 1 ? [for subnet in data.aws_subnet.private : subnet.id] : local.egress_subnets}",
                                                   # The data API: as identity.
                                                   "${local.data_api_service.scaling.min_tasks > 1 ? [for subnet in data.aws_subnet.private : subnet.id] : local.egress_subnets}",
                                                   # A service of one task: in the NAT's zone (W136).
                                                   "${local.egress_subnets}",
                                                   # Lakekeeper's catalog and authz: their database's zone or zones.
                                                   "${local.service_subnets}"), name)

    def test_the_runs_and_the_one_copy_services_sit_in_the_nat_s_zone(self) -> None:
        # W136 (2026-12-11): every run sat in the daemon's zone, 2c, and the NAT in 2a; 2,438 GB crossed zones on 12-10.
        egress = aws_stack.contract()["network"]["egress"]
        self.assertIn("NAT's zone", egress["runs_zone_reason"])
        processes = aws_stack.stack(STACK)["locals"]["dagster_processes"]
        self.assertEqual(processes["daemon"]["subnets"], "${local.egress_subnets}")
        self.assertEqual(processes["webserver"]["subnets"], "${local.egress_subnets}")
        for name in ("code_server", "staff"):
            [network] = aws_stack.stack(STACK)["resource"]["aws_ecs_service"][name]["network_configuration"]
            self.assertEqual(network["subnets"], "${local.egress_subnets}", name)
        self.assertIn(egress["nat"]["zone"], aws_stack.contract()["network"]["private_subnets"])
        # Both Single-AZ databases are pinned to that zone too.
        platform = aws_stack.stack(BASE)["resource"]["aws_db_instance"]["platform"]
        self.assertEqual(platform["availability_zone"], "${local.database.multi_az ? null : local.contract.network.egress.nat.zone}")
        catalog = aws_stack.stack(PLATFORM / "infra" / "aws-lakekeeper")["resource"]["aws_db_instance"]["catalog"]
        self.assertEqual(catalog["availability_zone"], "${local.own.multi_az ? null : local.platform.network.egress.nat.zone}")
        self.assertEqual(aws_stack.stack(PLATFORM / "infra" / "aws-lakekeeper")["locals"]["subnets"], "${sort(data.aws_subnets.private.ids)}")

    def test_lakekeeper_s_services_sit_in_their_single_az_database_s_zone(self) -> None:
        # Coordinator 2026-12-18: one catalog task and one authz task, placed in either zone, put every run's catalog
        # call and their own database queries and R2 reads across a zone while the database is Single-AZ in the NAT's.
        lakekeeper = aws_stack.stack(PLATFORM / "infra" / "aws-lakekeeper")
        self.assertEqual(lakekeeper["locals"]["service_subnets"],
                         "${local.databases.instance.multi_az ? local.subnets : local.egress_subnets}")
        for name in ("catalog", "authz"):
            [network] = lakekeeper["resource"]["aws_ecs_service"][name]["network_configuration"]
            self.assertEqual(network["subnets"], "${local.service_subnets}", name)


    def test_every_task_that_is_no_service_goes_out_in_the_nat_s_zone(self) -> None:
        # W136 (2026-12-17): the checks and the rollout's one-off tasks sat in every private subnet, so half of them read
        # R2 through the NAT across a zone (CloudTrail RunTask 12-15: 119 checks, 61 of them in ap-northeast-2a, the NAT in
        # 2c; Cost Explorer APN2-DataTransfer-Regional-Bytes 0.4 USD a day on 12-12..14, 4.8 on 12-15).
        self.assertEqual(aws_stack.stack(STACK)["locals"]["egress_subnets"],
                         ["${data.aws_subnet.private[local.contract.network.egress.nat.zone].id}"])
        lakekeeper = PLATFORM / "infra" / "aws-lakekeeper"
        self.assertEqual(aws_stack.stack(lakekeeper)["locals"]["egress_subnets"], "${sort(data.aws_subnets.egress.ids)}")
        for directory in self.STACKS:
            for path in sorted(directory.glob("*.tf")):
                for value in re.findall(r"SUBNETS\s*=\s*(.+)", path.read_text(encoding="utf-8")):
                    self.assertEqual(value.strip(), 'join(",", local.egress_subnets)', path.name)
        self.assertIn("Subnets        = local.egress_subnets", (STACK / "check.tf").read_text(encoding="utf-8"))
        self.assertIn("Name=availability-zone,Values=$zone", (lakekeeper / "probe.sh").read_text(encoding="utf-8"))


class TheContractNamesTheExceptions(unittest.TestCase):
    def test_each_exception_and_each_filtering_provider_has_its_reason(self) -> None:
        egress = aws_stack.contract()["network"]["egress"]
        self.assertIn(egress["nat"]["zone"], aws_stack.contract()["network"]["public_subnets"])
        # Written from the stack's output nat_public_ip once the NAT exists (2026-12-04): the tasks go out from it.
        self.assertRegex(egress["address"], r"^\d+\.\d+\.\d+\.\d+$")
        named = set(aws_stack.contract()["collect"]["lanes"]) | set(aws_stack.contract()["checks"]["names"])
        for lane, reason in egress["exceptions"].items():
            self.assertIn(lane, named)
            self.assertTrue(reason.strip(), lane)
        self.assertEqual(sorted(egress["filtering_providers"]), ["ca.kapanet.or.kr"])
        for provider, reason in egress["filtering_providers"].items():
            self.assertTrue(reason.strip(), provider)


if __name__ == "__main__":
    unittest.main()
