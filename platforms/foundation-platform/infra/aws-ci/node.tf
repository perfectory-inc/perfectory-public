# What the apply role may do to the AI node (root ADR-0643, contract ci.ai_node): register it (an activation, which
# hands the fixed layer's node role to Systems Manager) and associate the fixed layer's one document with it, with a
# commit of main as its parameter. Never run a command or open a session (the ceiling's NoShellAndNoDocumentWrites),
# never another document (AnAssociationRunsOnlyTheAiNodesDocument); the node role goes nowhere but Systems Manager.

locals {
  ai_node          = local.ci.ai_node
  ai_node_role     = "arn:aws:iam::${local.account}:role${local.ai_node.path}${local.ai_node.role}"
  ai_node_document = "arn:aws:ssm:${local.region}:${local.account}:document/${local.ai_node.document}"
}

data "aws_iam_policy_document" "apply_node" {
  statement {
    sid       = "AssociateOnlyTheAiNodesDocument"
    actions   = ["ssm:CreateAssociation", "ssm:DeleteAssociation", "ssm:UpdateAssociation"]
    resources = [local.ai_node_document, "arn:aws:ssm:${local.region}:${local.account}:managed-instance/*", "arn:aws:ssm:${local.region}:${local.account}:association/*"]
  }
  # An activation names no resource of its own until it exists (Service Authorization Reference, Systems Manager).
  statement {
    sid       = "RegisterTheAiNode"
    actions   = ["ssm:CreateActivation", "ssm:DeleteActivation"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = local.regional
    }
  }
  # The provider's default tags on both (Service Authorization Reference: CreateActivation and CreateAssociation call
  # ssm:AddTagsToResource). An activation has no ARN to name, so a tagging request carries the project's tag.
  statement {
    sid       = "TagTheAiNodesActivationAndAssociation"
    actions   = ["ssm:AddTagsToResource"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestTag/project"
      values   = [local.contract.tags.project]
    }
  }
  statement {
    sid       = "UntagTheAiNodesAssociation"
    actions   = ["ssm:RemoveTagsFromResource"]
    resources = ["arn:aws:ssm:${local.region}:${local.account}:association/*"]
  }
  statement {
    sid       = "HandTheNodeRoleToSystemsManager"
    actions   = ["iam:PassRole"]
    resources = [local.ai_node_role]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ssm.amazonaws.com"]
    }
  }
}
