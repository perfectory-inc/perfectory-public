# The AI node (ai-server) as AWS manages it (contract ai_node): its registration, the one association
# that keeps it at the node's files of the release, its log groups and its alarms. Its role and the association's document are
# the fixed layer's (infra/aws-ci-root ai-node.tf, contract ci.ai_node); the apply role may make only this
# (infra/aws-ci node.tf), and no CI role may run a command or open a session on the node.

variable "ai_node_commit" {
  description = "The newest commit of the release that changed the node's files (scripts/deploy/aws-stack.py): the node runs its playbook."
  type        = string
  validation {
    condition     = can(regex("^[0-9a-f]{40}$", var.ai_node_commit))
    error_message = "ai_node_commit is a 40-character lowercase commit id."
  }
}

locals {
  ai_node        = local.contract.ai_node
  ai_node_fixed  = local.contract.ci.ai_node
  ai_node_target = "tag:${local.ai_node.tag.key}"
  # Registration is open while its window lies ahead; the plan after it, or after the contract closes it, deletes
  # the activation and its parameter.
  ai_node_registering = local.ai_node.registration_open_until != null ? timecmp(plantimestamp(), local.ai_node.registration_open_until) < 0 : false
}

resource "aws_ssm_activation" "ai_node" {
  name               = local.ai_node_fixed.role
  description        = "Registers ai-server as the AI node, once."
  iam_role           = "${trim(local.ai_node_fixed.path, "/")}/${local.ai_node_fixed.role}"
  registration_limit = 1
  expiration_date    = local.ai_node.registration_open_until
  # The node takes the activation's tags; the association targets this one.
  tags = { (local.ai_node.tag.key) = local.ai_node.tag.value }

  lifecycle {
    enabled = local.ai_node_registering
  }
}

# The activation's id and code as NAME=value lines, for the laptop to pipe, unseen, with scripts/ops/register-ai-node.sh.
resource "aws_ssm_parameter" "ai_node_activation" {
  name        = "/${local.ai_node_fixed.parameters}/${local.ai_node.activation_parameter}"
  description = "The AI node's one activation, piped with scripts/ops/register-ai-node.sh."
  type        = "SecureString"
  value       = "FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_ID=${aws_ssm_activation.ai_node.id}\nFOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE=${aws_ssm_activation.ai_node.activation_code}\n"

  lifecycle {
    enabled = local.ai_node_registering
  }
}

# The node's files of the release, once when they change and then daily: the playbook converges the node to them. A
# release that leaves them alone leaves the association alone (every release was a new version and a new run).
resource "aws_ssm_association" "ai_node" {
  name                = local.ai_node_fixed.document
  association_name    = local.ai_node_fixed.document
  schedule_expression = local.ai_node.schedule
  max_concurrency     = "1"
  max_errors          = "0"
  parameters          = { commit = var.ai_node_commit }
  targets {
    key    = local.ai_node_target
    values = [local.ai_node.tag.value]
  }
}

resource "aws_cloudwatch_log_group" "ai_node" {
  for_each          = toset(local.ai_node.log_groups)
  name              = "${local.ai_node_fixed.log_group_prefix}/${each.key}"
  retention_in_days = local.contract.logs.retention_days
}

# Armed once the node reports (contract ai_node.registered). Silent: the agent's memory metric has had no sample for
# silent_minutes, whatever stopped it (the node, its agent, its network, its credentials).
module "ai_node_silent" {
  source = "../alarm"
  name   = "${local.project}-ai-node-silent"
  broken = "AI 노드(${local.ai_node.host})가 ${local.ai_node.alarms.silent_minutes}분째 아무 수도 안 보냄"
  look   = "노드가 켜져 있는지, 그다음 CloudWatch 에이전트"
  act    = "노드나 에이전트를 다시 켬"
  told   = "morning"
  watch = {
    of      = { namespace = "CWAgent", metric = "mem_used_percent", dimensions = { host = local.ai_node.host }, statistic = "SampleCount", period = 60 }
    under   = 1
    periods = local.ai_node.alarms.silent_minutes
    missing = "breaching"
  }

  lifecycle {
    enabled = local.ai_node.registered
  }
}

# One per file system the agent measures (the node's contract monitoring.disks): the root, and /data that holds the
# containers and models (12-16: a dockerd log burst filled it with no alarm). Armed once the node reports, like the rest.
module "ai_node_disk" {
  source   = "../alarm"
  for_each = local.ai_node.registered ? local.ai_node.alarms.disk_percent : {}
  name     = "${local.project}-ai-node-${each.key == "/" ? "root" : trimprefix(each.key, "/")}-disk"
  broken   = "AI 노드의 디스크 ${each.key} 가 ${each.value}% 넘게 참"
  look     = "그 디스크에서 큰 폴더"
  act      = "안 쓰는 모델과 이미지를 지움"
  told     = "morning"
  watch = {
    of = {
      namespace = "CWAgent", metric = "disk_used_percent", dimensions = { host = local.ai_node.host, path = each.key, fstype = "ext4" }
      statistic = "Maximum", period = 300
    }
    over    = each.value
    periods = 2
    missing = "missing"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.ai_node_silent
  to   = module.ai_node_silent.aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.ai_node_disk["/"]
  to   = module.ai_node_disk["/"].aws_cloudwatch_metric_alarm.this
}

moved {
  from = aws_cloudwatch_metric_alarm.ai_node_disk["/data"]
  to   = module.ai_node_disk["/data"].aws_cloudwatch_metric_alarm.this
}
