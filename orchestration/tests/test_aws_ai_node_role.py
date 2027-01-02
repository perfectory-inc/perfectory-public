"""The AI node in infra/aws-ci (node.tf), under the fixed layer's role, document and guard (infra/aws-ci-root ai-node.tf,
whose own test holds what they decide)."""

from __future__ import annotations

import unittest

from aws_stack import body, statements
from test_aws_ci_identity import CI_STACK, ROOT_STACK


class TheAiNode(unittest.TestCase):
    """the AI node's role and its one document are the fixed layer's; CI may only register the node and
    associate that document with a commit of main, never run a command or open a session on it."""

    def test_both_layers_name_the_role_and_the_document_alike(self) -> None:
        for name in ("local.ai_node", "local.ai_node_role", "local.ai_node_document"):
            self.assertEqual(body(name, ROOT_STACK), body(name, CI_STACK), name)

    def test_no_stack_reads_a_parameter_by_its_path(self) -> None:
        # The guard refuses it, and no branch plans the edge stacks, so such a stack fails first on main's apply
        # (2026-12-22, identity-edge).
        for source in sorted(CI_STACK.parent.glob("*/*.tf")):
            if source.parent != ROOT_STACK:
                self.assertNotRegex(source.read_text(encoding="utf-8"), "aws_ssm_parameters_by_path|ssm:GetParametersByPath", str(source))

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
