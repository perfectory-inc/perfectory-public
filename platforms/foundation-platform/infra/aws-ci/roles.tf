# What the CI's roles may do: the roles themselves, their trust and their boundary (the
# ceiling) are the fixed layer's (infra/aws-ci-root roles.tf); this stack holds their policies, which the IAM pipeline
# role applies, by each role's name.

# Their permissions are managed policies of this stack, under the CI path, which the apply role may not touch
# (NeverTheCiIdentity), split by concern: IAM holds a role's inline policies to 10,240 characters all told, and the
# apply role's one inline policy outgrew it (10,835 with W128 L2's grants, 2026-12-04: its SSO apply was refused); a
# managed policy holds 6,144, and a role takes 10 (IAM quotas). What the plan and apply roles read is the fixed layer's
# (infra/aws-ci-root reads.tf: AWS's ReadOnlyAccess under a floor that refuses a workload's data), so the plan role holds
# nothing here.
# Every plan holds every rendered policy under its limit with a margin (scripts/deploy/aws-stack.py oversized).
locals {
  ci_policies = {
    services = { document = data.aws_iam_policy_document.apply_services.json, purpose = "the services the stacks run on" }
    storage  = { document = data.aws_iam_policy_document.apply_storage.json, purpose = "the stacks' states, buckets and backups" }
    keys     = { document = data.aws_iam_policy_document.apply_keys.json, purpose = "the stacks' SSM parameters and customer managed keys" }
    nat      = { document = data.aws_iam_policy_document.apply_nat.json, purpose = "the NAT instance, held to the project's tag" }
    identity = { document = data.aws_iam_policy_document.apply_identity.json, purpose = "the stacks' roles and policies, under the boundary" }
    guards   = { document = data.aws_iam_policy_document.apply_guards.json, purpose = "what an apply may never do" }
    node     = { document = data.aws_iam_policy_document.apply_node.json, purpose = "the AI node's activation and association" }
    watch    = { document = data.aws_iam_policy_document.apply_watch.json, purpose = "the alarm channel, the budget, Cost Anomaly Detection and Access Analyzer" }
  }
  # Each role's policies: the apply role applies.
  ci_attachments = {
    apply-services = { role = local.ci.apply.role, policy = "services" }
    apply-storage  = { role = local.ci.apply.role, policy = "storage" }
    apply-keys     = { role = local.ci.apply.role, policy = "keys" }
    apply-nat      = { role = local.ci.apply.role, policy = "nat" }
    apply-identity = { role = local.ci.apply.role, policy = "identity" }
    apply-guards   = { role = local.ci.apply.role, policy = "guards" }
    apply-node     = { role = local.ci.apply.role, policy = "node" }
    apply-watch    = { role = local.ci.apply.role, policy = "watch" }
  }
}

resource "aws_iam_policy" "ci" {
  for_each    = local.ci_policies
  name        = "${trim(local.ci.path, "/")}-${each.key}"
  path        = local.ci.path
  description = "The CI roles' ${each.value.purpose} (root ADR-0627)."
  policy      = each.value.document
}

# The by-PNU shadow's policy's slot is the storage policy's (2026-12-20): one attachment replaced in place, detached before
# it is attached again, so the apply role never holds an eleventh policy, which IAM would refuse.
moved {
  from = aws_iam_role_policy_attachment.ci["apply-serving"]
  to   = aws_iam_role_policy_attachment.ci["apply-storage"]
}

resource "aws_iam_role_policy_attachment" "ci" {
  for_each   = local.ci_attachments
  role       = each.value.role
  policy_arn = aws_iam_policy.ci[each.value.policy].arn
}
