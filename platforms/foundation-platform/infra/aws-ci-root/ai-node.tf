# The AI node (ai-server) as a Systems Manager hybrid node (contract ci.ai_node): its service role and
# the one Command document that may run on it. Both are this fixed layer's, applied by SSO only, so a merged change
# can neither widen what the node may do nor change what runs on it. The node's role takes no command or session and
# reads no other document, whoever sends it (below), so the one thing that runs on the node is an association of that
# document. infra/aws makes the activations and the association (the apply role may only do that, infra/aws-ci); the
# guard below also refuses every other document, every shell (SendCommand, StartSession, automation) and every
# document write to every CI role.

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

# What the node may do: the SSM agent's association path, its command channel and heartbeat, then the CloudWatch
# agent's metrics and logs and the node's own parameters (2026-12-09 addendum, corrected 2026-12-19):
# - An association's run comes to the agent as a Run Command invocation over a message channel: Systems Manager's
#   "Command documents" arrive over ssmmessages (Message Gateway Service) when it is allowed, else over ec2messages
#   (Message Delivery Service) (docs systems-manager-setting-up-messageAPIs). With both refused, every run of the
#   association waited as Delayed and the node never converged (2026-12-18, mi-0d36e4d60e40576c7). The role takes its
#   commands over ec2messages and refuses ssmmessages, which Session Manager (shells and port forwarding) needs too.
# - Who may send a command is held on the sender's side: every workload role's boundary refuses ssm:SendCommand and
#   ssm:StartSession (boundaries.tf NoSystemsManagerShellOrNodeChange) and the guard every CI role's. The node's side
#   no longer holds it against an account administrator.
# - An association of any other document is refused its document (ssm:GetDocument): AWS-owned documents too (Patch
#   Manager's AWS-RunPatchBaseline, inventory, Distributor, agent updates): patching is the playbook's.
# The parameters' key lets the node decrypt them through SSM by its own policy (infra/aws), not here.
data "aws_iam_policy_document" "ai_node" {
  statement {
    sid = "RunItsAssociations"
    actions = [
      "ssm:DescribeAssociation",
      "ssm:ListAssociations",
      "ssm:ListInstanceAssociations",
      "ssm:PutComplianceItems",
      "ssm:UpdateAssociationStatus",
      "ssm:UpdateInstanceAssociationStatus",
      "ssm:UpdateInstanceInformation",
    ]
    resources = ["*"]
  }
  # By name only: IAM checks GetParametersByPath against the path asked for, not each parameter it returns, so a
  # recursive read of the node's own path would return the gateway keys past NeverReadTheGatewayKeys (W137's review of
  # main, 2026-12-09). No role reads parameters by path (the CI roles' guard: NoParametersByPath).
  statement {
    sid       = "ReadItsDocument"
    actions   = ["ssm:DescribeDocument", "ssm:GetDocument"]
    resources = [local.ai_node_document]
  }
  statement {
    sid = "TakeItsCommands"
    actions = [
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
    sid       = "NoSessionChannel"
    effect    = "Deny"
    actions   = ["ssmmessages:*"]
    resources = ["*"]
  }
  statement {
    sid           = "NoOtherDocument"
    effect        = "Deny"
    actions       = ["ssm:GetDocument"]
    not_resources = [local.ai_node_document]
  }
  statement {
    sid       = "ReadItsOwnParameters"
    actions   = ["ssm:GetParameter", "ssm:GetParameters"]
    resources = ["${local.ai_node_params}/*"]
  }
  statement {
    sid       = "NoParametersByPath"
    effect    = "Deny"
    actions   = ["ssm:GetParametersByPath"]
    resources = ["*"]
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
}

resource "aws_iam_role" "ai_node" {
  name                 = local.ai_node.role
  path                 = local.ai_node.path
  description          = "The AI node (ai-server) as a Systems Manager hybrid node: its agents' calls and its own parameters."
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

# What no CI role may do to the AI node, held by this layer. Not in the ceiling: a boundary is one
# managed policy of at most 6,144 characters, and the ceiling was at 5,426 (2026-12-09). So this layer attaches it to
# every CI role itself, and the IAM pipeline role, the one role that changes their attachments, may never detach a
# policy of this layer (iam.tf NeverDetachTheFixedLayersPolicies); every other CI role touches no CI role
# (the ceiling's NeverTheCiRolesThemselves) and no policy of this layer (NeverTheRoot).
data "aws_iam_policy_document" "ai_node_guard" {
  # What no merged change deletes for good (keep.tf).
  source_policy_documents = [data.aws_iam_policy_document.keep.json]
  # The account's trail and its bucket (trail.tf): no CI role stops, changes or deletes the trail, or writes or deletes
  # in its bucket or its settings; CloudTrail writes the log files as itself. Here and not in a guard of its own: the
  # apply role holds IAM's 10 managed policies (2026-12-15). The policy's description keeps its first words: IAM makes a
  # new policy for a new description, and one of the same name cannot be made beside it.
  statement {
    sid       = "NeverTheTrail"
    effect    = "Deny"
    actions   = ["cloudtrail:Delete*", "cloudtrail:Put*", "cloudtrail:Remove*", "cloudtrail:Stop*", "cloudtrail:Update*", "s3:Delete*", "s3:Put*", "s3:Replicate*", "s3:Restore*"]
    resources = [local.trail_arn, local.trail_bucket, "${local.trail_bucket}/*"]
  }
  # The database backups (infra/aws-base backup.tf): no CI role deletes one, shortens its life or lifts the vault's governance
  # lock, whatever a merged change of a CI stack grants it. A person's administrator SSO session may.
  statement {
    sid       = "NeverTheBackups"
    effect    = "Deny"
    actions   = ["backup:DeleteBackupVaultLockConfiguration", "backup:DeleteRecoveryPoint", "backup:DisassociateRecoveryPoint*", "backup:UpdateRecoveryPointLifecycle"]
    resources = ["*"]
  }
  # The production checks' runner (check-runner.tf): no CI role makes, changes, starts or deletes a build project, a
  # webhook or a connection, or takes the connection's token (none of the stacks CI applies uses CodeBuild; reads stay,
  # for the fixed layer's plan), and none writes the runner's log group.
  statement {
    sid       = "NeverTheCheckRunner"
    effect    = "Deny"
    actions   = local.check_runner_writes
    resources = ["*"]
  }
  statement {
    sid       = "NeverTheCheckRunnersLog"
    effect    = "Deny"
    actions   = local.check_runner_log_writes
    resources = [local.runner_log, "${local.runner_log}:*"]
  }
  # A function opens to CloudFront alone, whose distribution signs for it (origin access control); its address is the
  # ceiling's (FunctionUrlsAskForIam). IAM has no key for whose distribution, so
  # orchestration/tests/test_aws_ci_identity.py holds that. True on a missing key: a permission that names no one is refused.
  statement {
    sid       = "FunctionsOpenToCloudFrontAlone"
    effect    = "Deny"
    actions   = ["lambda:AddPermission"]
    resources = ["*"]
    condition {
      test     = "StringNotEquals"
      variable = "lambda:Principal"
      values   = ["cloudfront.amazonaws.com"]
    }
  }
  # Its role goes to Systems Manager alone (an activation), never to a service a CI role could make run something;
  # IamWritesOnlyOnTheManagedNames already keeps its writes off.
  statement {
    sid       = "TheAiNodeRoleGoesOnlyToSystemsManager"
    effect    = "Deny"
    actions   = ["iam:PassRole"]
    resources = [local.ai_node_role]
    condition {
      test     = "StringNotEquals"
      variable = "iam:PassedToService"
      values   = ["ssm.amazonaws.com"]
    }
  }
  # And Systems Manager gets no other role: an activation registers a machine with the role it is handed, so a role a
  # CI role could make (under the managed names, any trust) never becomes a node's.
  statement {
    sid           = "SystemsManagerGetsOnlyTheAiNodeRole"
    effect        = "Deny"
    actions       = ["iam:PassRole"]
    not_resources = [local.ai_node_role]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ssm.amazonaws.com"]
    }
  }
  # The gateway's caller keys, which the node writes (ai-node.tf WriteTheGatewayKeys): no CI role reads, writes or
  # deletes one. They sit under a managed name (perfectory-platform/ai-node/keys/), whose parameters a plan reads.
  # The callers' task roles (the workload boundary, not this ceiling) read their own.
  statement {
    sid       = "NeverTheGatewayKeys"
    effect    = "Deny"
    actions   = ["ssm:DeleteParameter", "ssm:DeleteParameters", "ssm:GetParameter", "ssm:GetParameterHistory", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:LabelParameterVersion", "ssm:PutParameter"]
    resources = ["${local.ai_node_params}/keys", "${local.ai_node_params}/keys/*"]
  }
  # No CI role reads parameters by path: a recursive read is authorized on the path asked for, not on each parameter
  # it returns, so it would step around NeverTheGatewayKeys from an ancestor. No stack reads by path (a refresh
  # reads each parameter by name).
  statement {
    sid       = "NoParametersByPath"
    effect    = "Deny"
    actions   = ["ssm:GetParametersByPath"]
    resources = ["*"]
  }
  # No shell on any node or task by Systems Manager, and no document written: what runs on the AI node is the fixed
  # document alone, with a commit of main.
  statement {
    sid    = "NoShellAndNoDocumentWrites"
    effect = "Deny"
    actions = [
      "ssm:CreateDocument",
      "ssm:CreateMaintenanceWindow",
      "ssm:DeleteDocument",
      "ssm:ModifyDocumentPermission",
      "ssm:RegisterTargetWithMaintenanceWindow",
      "ssm:RegisterTaskWithMaintenanceWindow",
      "ssm:ResumeSession",
      "ssm:SendCommand",
      "ssm:StartAutomationExecution",
      "ssm:StartChangeRequestExecution",
      "ssm:StartSession",
      "ssm:UpdateDocument",
      "ssm:UpdateDocumentDefaultVersion",
      "ssm:UpdateDocumentMetadata",
      "ssm:UpdateMaintenanceWindow",
      "ssm:UpdateMaintenanceWindowTarget",
      "ssm:UpdateMaintenanceWindowTask",
    ]
    resources = ["*"]
  }
  statement {
    sid           = "AnAssociationRunsOnlyTheAiNodesDocument"
    effect        = "Deny"
    actions       = ["ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation"]
    not_resources = [local.ai_node_document, "arn:aws:ssm:${local.region}:${local.account}:managed-instance/*", "arn:aws:ssm:${local.region}:${local.account}:association/*"]
  }
}

resource "aws_iam_policy" "ai_node_guard" {
  name        = "${trim(local.ci.root.path, "/")}-ai-node-guard"
  path        = local.ci.root.path
  description = "What no CI role may do to the AI node: no shell, no other document, its role to Systems Manager alone, never its gateway keys (root ADR-0643)."
  policy      = data.aws_iam_policy_document.ai_node_guard.json
}

resource "aws_iam_role_policy_attachment" "ai_node_guard" {
  for_each   = { plan = aws_iam_role.plan.name, apply = aws_iam_role.apply.name, canary = aws_iam_role.canary.name, cloudflare = aws_iam_role.cloudflare.name, alarm = aws_iam_role.alarm.name, audit = aws_iam_role.audit.name, check = aws_iam_role.check.name, images = aws_iam_role.images.name, iam = aws_iam_role.iam.name, base = aws_iam_role.deployer["base"].name, members = aws_iam_role.deployer["members"].name }
  role       = each.value
  policy_arn = aws_iam_policy.ai_node_guard.arn
}

output "ai_node_role_arn" {
  value = aws_iam_role.ai_node.arn
}
