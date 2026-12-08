# The AI node (ai-server) as a Systems Manager hybrid node (root ADR-0643, contract ci.ai_node): its service role and
# the one Command document that may run on it. Both are this fixed layer's, applied by SSO only, so a merged change
# can neither widen what the node may do nor change what runs on it. infra/aws makes the activations and the
# association (the apply role may only do that, infra/aws-ci); the ceiling (boundaries.tf) refuses every other
# document, every shell (SendCommand, StartSession, automation) and every document write to every CI role.

locals {
  ai_node          = local.ci.ai_node
  ai_node_role     = "arn:aws:iam::${local.account}:role${local.ai_node.path}${local.ai_node.role}"
  ai_node_document = "arn:aws:ssm:${local.region}:${local.account}:document/${local.ai_node.document}"
  ai_node_params   = "arn:aws:ssm:${local.region}:${local.account}:parameter/${local.ai_node.parameters}"
}

# The hybrid service role's trust as Systems Manager's user guide gives it ("Create the IAM service role required for
# Systems Manager in hybrid and multicloud environments"): the service, for this account's activations only.
data "aws_iam_policy_document" "ai_node_trust" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["ssm.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.account]
    }
    condition {
      test     = "ArnEquals"
      variable = "aws:SourceArn"
      values   = ["arn:aws:ssm:${local.region}:${local.account}:*"]
    }
  }
}

# What the node may do. AmazonSSMManagedInstanceCore (v2, read 2026-12-09) but its ssm:GetParameter(s) on every
# parameter: the node reads its own parameters only. Then the CloudWatch agent's metrics and logs, and the agent's
# and Patch Manager's AWS-owned buckets (user guide, "SSM Agent communications with AWS managed S3 buckets"). The
# parameters' key lets the node decrypt them through SSM by its own policy (infra/aws), not here.
data "aws_iam_policy_document" "ai_node" {
  statement {
    sid = "BeAManagedNode"
    actions = [
      "ssm:DescribeAssociation",
      "ssm:DescribeDocument",
      "ssm:GetDeployablePatchSnapshotForInstance",
      "ssm:GetDocument",
      "ssm:GetManifest",
      "ssm:ListAssociations",
      "ssm:ListInstanceAssociations",
      "ssm:PutComplianceItems",
      "ssm:PutConfigurePackageResult",
      "ssm:PutInventory",
      "ssm:UpdateAssociationStatus",
      "ssm:UpdateInstanceAssociationStatus",
      "ssm:UpdateInstanceInformation",
      "ssmmessages:CreateControlChannel",
      "ssmmessages:CreateDataChannel",
      "ssmmessages:OpenControlChannel",
      "ssmmessages:OpenDataChannel",
      "ec2messages:AcknowledgeMessage",
      "ec2messages:DeleteMessage",
      "ec2messages:FailMessage",
      "ec2messages:GetEndpoint",
      "ec2messages:GetMessages",
      "ec2messages:SendReply",
    ]
    resources = ["*"]
  }
  statement {
    sid       = "ReadItsOwnParameters"
    actions   = ["ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath"]
    resources = [local.ai_node_params, "${local.ai_node_params}/*"]
  }
  # The gateway's caller keys: the playbook makes them on the node and leaves each value for its caller here. It
  # never reads one back (the gateway holds them), so a machine registered with this role reads none.
  statement {
    sid       = "WriteTheGatewayKeys"
    actions   = ["ssm:PutParameter"]
    resources = ["${local.ai_node_params}/keys/*"]
  }
  statement {
    sid       = "NeverReadTheGatewayKeys"
    effect    = "Deny"
    actions   = ["ssm:GetParameter", "ssm:GetParameterHistory", "ssm:GetParameters", "ssm:GetParametersByPath"]
    resources = ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]
  }
  statement {
    sid       = "PutTheAgentsMetrics"
    actions   = ["cloudwatch:PutMetricData"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "cloudwatch:namespace"
      values   = ["CWAgent"]
    }
  }
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:DescribeLogStreams", "logs:PutLogEvents"]
    resources = ["arn:aws:logs:${local.region}:${local.account}:log-group:${local.ai_node.log_group_prefix}*"]
  }
  statement {
    sid     = "ReadTheAgentsBuckets"
    actions = ["s3:GetObject"]
    resources = [for bucket in ["amazon-ssm", "aws-ssm", "patch-baseline-snapshot", "aws-ssm-document-attachments"] :
    "arn:aws:s3:::${bucket}-${local.region}/*"]
  }
}

resource "aws_iam_role" "ai_node" {
  name                 = local.ai_node.role
  path                 = local.ai_node.path
  description          = "The AI node (ai-server) as a Systems Manager hybrid node: its agents' calls and its own parameters (root ADR-0643)."
  assume_role_policy   = data.aws_iam_policy_document.ai_node_trust.json
  permissions_boundary = aws_iam_policy.workload_boundary.arn
}

resource "aws_iam_policy" "ai_node" {
  name        = local.ai_node.role
  path        = local.ai_node.path
  description = "What the AI node may do (root ADR-0643)."
  policy      = data.aws_iam_policy_document.ai_node.json
}

resource "aws_iam_role_policy_attachment" "ai_node" {
  role       = aws_iam_role.ai_node.name
  policy_arn = aws_iam_policy.ai_node.arn
}

# The one document an association may run on the node: the playbook of a commit of main (ai-node-converge.sh.tftpl).
resource "aws_ssm_document" "ai_node_converge" {
  name            = local.ai_node.document
  document_type   = "Command"
  document_format = "JSON"
  content = jsonencode({
    schemaVersion = "2.2"
    description   = "Runs the AI node's playbook of one commit of main (root ADR-0643)."
    parameters = {
      commit = {
        type           = "String"
        description    = "A commit of main, 40 hex digits."
        allowedPattern = "^[0-9a-f]{40}$"
      }
    }
    mainSteps = [{
      action = "aws:runShellScript"
      name   = "converge"
      precondition = {
        StringEquals = ["platformType", "Linux"]
      }
      inputs = {
        timeoutSeconds = local.ai_node.timeout_seconds
        runCommand = split("\n", templatefile("${path.module}/ai-node-converge.sh.tftpl", {
          repository = local.repository.full_name
          playbook   = local.ai_node.playbook
          sparse     = join(" ", [for p in local.ai_node.sparse : "'/${p}'"])
        }))
      }
    }]
  })
}

output "ai_node_role_arn" {
  value = aws_iam_role.ai_node.arn
}
