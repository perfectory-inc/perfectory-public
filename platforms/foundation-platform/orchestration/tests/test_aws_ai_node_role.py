"""The AI node's role, its one document and the guard every CI role carries (infra/aws-ci-root ai-node.tf,
infra/aws-ci node.tf), as the parser reads them (aws_stack.py)."""

from __future__ import annotations

import fnmatch
import re
import unittest

import test_aws_ci_identity as identity
from aws_stack import body, statements
from test_aws_ci_identity import CI_STACK, ROOT_STACK, ceiling, ci, iam_statements


class TheAiNode(unittest.TestCase):
    """the AI node's role and its one document are the fixed layer's; CI may only register the node and
    associate that document with a commit of main, never run a command or open a session on it."""

    def test_the_role_is_the_hybrid_service_role_outside_every_name_ci_may_write(self) -> None:
        node = ci()["ai_node"]
        role = body("aws_iam_role.ai_node", ROOT_STACK)
        self.assertEqual((role["name"], role["path"]), ("${local.ai_node.role}", "${local.ai_node.path}"))
        for taken in (ci()["path"], ci()["root"]["path"]):
            self.assertFalse(node["path"].startswith(taken), taken)
        for name in ci()["managed_names"]:
            self.assertFalse(node["role"].startswith(f"{name}-"), name)
            self.assertNotEqual(node["path"].strip("/"), name)
        [statement] = statements("data.aws_iam_policy_document.ai_node_trust", ROOT_STACK).values()
        self.assertEqual(statement["principals"], [{"identifiers": ["ssm.amazonaws.com"], "type": "Service"}])
        conditions = {condition["variable"]: (condition["test"], condition["values"]) for condition in statement["condition"]}
        self.assertEqual(conditions, {"aws:SourceAccount": ("StringEquals", ["${local.account}"]),
                                      "aws:SourceArn": ("ArnEquals", ["arn:aws:ssm:${local.region}:${local.account}:*"])})

    def test_the_node_reads_only_its_own_parameters_and_writes_nothing_of_iam(self) -> None:
        granted = statements("data.aws_iam_policy_document.ai_node", ROOT_STACK)
        for sid, statement in granted.items():
            for action in statement["actions"]:
                self.assertFalse(action.startswith(("iam:", "sts:", "kms:")), f"{sid}: {action}")
                if action.startswith("ssm:") and "Parameter" in action and statement.get("effect", "Allow") == "Allow":
                    self.assertNotEqual(statement["resources"], ["*"], f"{sid}: {action} on every parameter")
        self.assertEqual(granted["WriteTheGatewayKeys"]["resources"], ["${local.ai_node_params}/keys/*"])
        # It writes the keys and never reads one back.
        never = granted["NeverReadTheGatewayKeys"]
        self.assertEqual((never["effect"], never["resources"]), ("Deny", ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]))
        self.assertIn("ssm:GetParametersByPath", never["actions"])
        # A by-path read is checked against the path asked for, so a recursive one of its own path would return the
        # keys past that deny: the node reads by name only, and never by path.
        self.assertEqual(granted["ReadItsOwnParameters"]["actions"], ["ssm:GetParameter", "ssm:GetParameters"])
        self.assertEqual(granted["ReadItsOwnParameters"]["resources"], ["${local.ai_node_params}/*"])
        self.assertEqual((granted["NoParametersByPath"]["effect"], granted["NoParametersByPath"]["actions"],
                          granted["NoParametersByPath"]["resources"]), ("Deny", ["ssm:GetParametersByPath"], ["*"]))
        self.assertEqual(granted["PutTheAgentsMetrics"]["condition"],
                         [{"test": "StringEquals", "variable": "cloudwatch:namespace", "values": ["CWAgent"]}])

    def test_the_node_takes_commands_over_ec2messages_and_never_a_session(self) -> None:
        # An association's run is a Run Command invocation over a message channel (2026-12-18: with both refused, every
        # run waited as Delayed). The node takes commands over ec2messages and refuses ssmmessages, which a session needs.
        granted = statements("data.aws_iam_policy_document.ai_node", ROOT_STACK)
        allowed = [action for statement in granted.values() if statement.get("effect", "Allow") == "Allow"
                   for action in statement["actions"]]
        self.assertEqual([action for action in allowed if action.split(":")[0] == "ssmmessages" or "*" in action], [])
        self.assertIn("ec2messages:GetMessages", granted["TakeItsCommands"]["actions"])
        channel = granted["NoSessionChannel"]
        self.assertEqual((channel["effect"], channel["actions"], channel["resources"]), ("Deny", ["ssmmessages:*"], ["*"]))
        other = granted["NoOtherDocument"]
        self.assertEqual((other["effect"], other["actions"], other["not_resources"]),
                         ("Deny", ["ssm:GetDocument"], ["${local.ai_node_document}"]))
        for sid, statement in granted.items():
            if statement.get("effect", "Allow") == "Allow" and any(fnmatch.fnmatchcase("ssm:GetDocument", action) for action in statement["actions"]):
                self.assertEqual(statement["resources"], ["${local.ai_node_document}"], sid)
        # The association path: list, fetch, report, heartbeat.
        self.assertLessEqual({"ssm:ListInstanceAssociations", "ssm:GetDocument", "ssm:UpdateInstanceAssociationStatus",
                              "ssm:UpdateInstanceInformation"}, set(allowed))

    def test_the_document_runs_only_a_commit_of_main(self) -> None:
        document = body("aws_ssm_document.ai_node_converge", ROOT_STACK)
        self.assertEqual((document["name"], document["document_type"]), ("${local.ai_node.document}", "Command"))
        script = (ROOT_STACK / "ai-node-converge.sh.tftpl").read_text(encoding="utf-8")
        self.assertIn("allowedPattern", str(document["content"]))
        self.assertIn("^[0-9a-f]{40}$", str(document["content"]))
        self.assertIn("commit='{{ commit }}'", script)
        self.assertIn("'+refs/heads/main:refs/remotes/origin/main'", script)
        self.assertIn('merge-base --is-ancestor "$commit" refs/remotes/origin/main', script)
        # The one way out of the check is exit 1, before any checkout.
        self.assertLess(script.index("merge-base --is-ancestor"), script.index("checkout -q --force"))
        # Only the template's three names are filled in; the script's own variables are never ${...}.
        self.assertEqual(set(re.findall(r"\$\{(\w+)\}", script)), {"repository", "sparse", "playbook"})

    def test_every_ci_role_carries_the_guard_and_none_can_take_it_off(self) -> None:
        # Not in the ceiling (a boundary is one policy of 6,144 characters, and it is nearly full): this layer attaches
        # the guard to every CI role and to the IAM pipeline role (which reads as the plan role does), and that role,
        # which changes their attachments, never detaches it.
        guard = body("aws_iam_policy.ai_node_guard", ROOT_STACK)
        self.assertEqual((guard["path"], guard["policy"]), ("${local.ci.root.path}", "${data.aws_iam_policy_document.ai_node_guard.json}"))
        attached = body("aws_iam_role_policy_attachment.ai_node_guard", ROOT_STACK)
        self.assertEqual(attached["for_each"], {
            **{role: f"${{aws_iam_role.{role}.name}}" for role in identity.TheFixedLayer.CI_ROLES | {"iam"}},
            **{role: f'${{aws_iam_role.deployer["{role}"].name}}' for role in identity.ci()["deployers"]["roles"]}})
        self.assertEqual(attached["policy_arn"], "${aws_iam_policy.ai_node_guard.arn}")
        detach = iam_statements()["NeverDetachTheFixedLayersPolicies"]
        self.assertEqual((detach["effect"], detach["actions"], detach["resources"]), ("Deny", ["iam:DetachRolePolicy"], ["*"]))
        self.assertEqual(detach["condition"], [{"test": "ArnLike", "variable": "iam:PolicyARN", "values": ["${local.root_policies}"]}])
        for sid in ("NeverTheRoot", "NeverTheCiRolesThemselves"):
            self.assertEqual(ceiling()[sid]["effect"], "Deny", sid)

    def test_the_guard_refuses_every_shell_every_other_document_and_the_role_to_anyone_but_ssm(self) -> None:
        cap = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)
        shell = cap["NoShellAndNoDocumentWrites"]
        self.assertEqual((shell["effect"], shell["resources"]), ("Deny", ["*"]))
        # A maintenance window's task and a change request run commands on a node as well.
        for call in ("ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution", "ssm:UpdateDocument", "ssm:CreateDocument",
                     "ssm:RegisterTaskWithMaintenanceWindow", "ssm:UpdateMaintenanceWindowTask", "ssm:StartChangeRequestExecution"):
            self.assertTrue(any(fnmatch.fnmatchcase(call, refused) for refused in shell["actions"]), call)
        only = cap["AnAssociationRunsOnlyTheAiNodesDocument"]
        self.assertEqual(only["not_resources"][0], "${local.ai_node_document}")
        self.assertEqual({resource.rsplit(":", 1)[1] for resource in only["not_resources"][1:]}, {"managed-instance/*", "association/*"})
        passed = cap["TheAiNodeRoleGoesOnlyToSystemsManager"]
        self.assertEqual((passed["actions"], passed["resources"]), (["iam:PassRole"], ["${local.ai_node_role}"]))
        self.assertEqual(passed["condition"], [{"test": "StringNotEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])
        self.assertEqual((cap["NoParametersByPath"]["actions"], cap["NoParametersByPath"]["resources"]), (["ssm:GetParametersByPath"], ["*"]))
        # No branch plans the edge stacks, so a stack that reads by path fails first on main's apply (2026-12-22, identity-edge).
        for source in sorted(CI_STACK.parent.glob("*/*.tf")):
            if source.parent != ROOT_STACK:
                self.assertNotRegex(source.read_text(encoding="utf-8"), "aws_ssm_parameters_by_path|ssm:GetParametersByPath", str(source))
        keys = cap["NeverTheGatewayKeys"]
        self.assertEqual((keys["effect"], keys["resources"]), ("Deny", ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]))
        for call in ("ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:GetParameterHistory", "ssm:PutParameter"):
            self.assertTrue(any(fnmatch.fnmatchcase(call, refused) for refused in keys["actions"]), call)
        # And the other way round: no other role goes to Systems Manager, so no activation registers a machine with one.
        only_node = cap["SystemsManagerGetsOnlyTheAiNodeRole"]
        self.assertEqual((only_node["effect"], only_node["actions"], only_node["not_resources"]), ("Deny", ["iam:PassRole"], ["${local.ai_node_role}"]))
        self.assertEqual(only_node["condition"], [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])
        # Both layers name the role and the document by the same expression over the contract's ci.ai_node.
        for name in ("local.ai_node", "local.ai_node_role", "local.ai_node_document"):
            self.assertEqual(body(name, ROOT_STACK), body(name, CI_STACK), name)

    def test_no_role_the_stacks_make_steps_around_the_guard(self) -> None:
        # A role the apply makes carries the workload boundary, not the guard: the boundary refuses it the same shell,
        # documents, associations, activations and the node's role.
        boundary = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)
        shell = boundary["NoSystemsManagerShellOrNodeChange"]
        self.assertEqual((shell["effect"], shell["resources"]), ("Deny", ["*"]))
        guard = statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)
        for call in [*guard["NoShellAndNoDocumentWrites"]["actions"], *guard["AnAssociationRunsOnlyTheAiNodesDocument"]["actions"], "ssm:CreateActivation"]:
            self.assertTrue(any(fnmatch.fnmatchcase(call, refused) for refused in shell["actions"]), call)
        # What the node's own role calls as an agent stays open to it.
        for call in statements("data.aws_iam_policy_document.ai_node", ROOT_STACK)["RunItsAssociations"]["actions"]:
            self.assertFalse(any(fnmatch.fnmatchcase(call, refused) for refused in shell["actions"]), call)
        role = boundary["NoAiNodeRole"]
        self.assertEqual((role["effect"], role["actions"], role["resources"]), ("Deny", ["iam:PassRole"], ["${local.ai_node_role}"]))

    def test_the_apply_role_only_registers_the_node_and_associates_its_document(self) -> None:
        node = statements("data.aws_iam_policy_document.apply_node", CI_STACK)
        self.assertEqual(set(node), {"AssociateOnlyTheAiNodesDocument", "RegisterTheAiNode", "HandTheNodeRoleToSystemsManager",
                                     "TagTheAiNodesActivationAndAssociation", "UntagTheAiNodesAssociation"})
        tag = node["TagTheAiNodesActivationAndAssociation"]
        self.assertEqual((tag["actions"], tag["condition"][0]["variable"]), (["ssm:AddTagsToResource"], "aws:RequestTag/project"))
        self.assertEqual(node["AssociateOnlyTheAiNodesDocument"]["resources"][0], "${local.ai_node_document}")
        self.assertEqual(node["HandTheNodeRoleToSystemsManager"]["condition"],
                         [{"test": "StringEquals", "variable": "iam:PassedToService", "values": ["ssm.amazonaws.com"]}])


if __name__ == "__main__":
    unittest.main()
