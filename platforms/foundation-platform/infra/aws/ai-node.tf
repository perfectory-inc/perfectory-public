# The AI node (ai-server) as AWS manages it (root ADR-0643, contract ai_node): its registration, the one association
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
  description        = "Registers ai-server as the AI node, once (root ADR-0643)."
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
  description = "The AI node's one activation, piped with scripts/ops/register-ai-node.sh (root ADR-0643)."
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
  retention_in_days = local.ai_node.log_retention_days
}

# Armed once the node reports (contract ai_node.registered). Their OK goes out only after an ALARM, as every alarm's
# of this stack (dagster.tf local.alarm_name_prefix). Silent: the agent's memory metric has had no sample for
# silent_minutes, whatever stopped it (the node, its agent, its network, its credentials).
resource "aws_cloudwatch_metric_alarm" "ai_node_silent" {
  alarm_name          = "${local.project}-ai-node-silent"
  alarm_description   = "The AI node (${local.ai_node.host}) has sent no metric for ${local.ai_node.alarms.silent_minutes} minutes (root ADR-0643)."
  namespace           = "CWAgent"
  metric_name         = "mem_used_percent"
  dimensions          = { host = local.ai_node.host }
  statistic           = "SampleCount"
  period              = 60
  evaluation_periods  = local.ai_node.alarms.silent_minutes
  datapoints_to_alarm = local.ai_node.alarms.silent_minutes
  threshold           = 1
  comparison_operator = "LessThanThreshold"
  treat_missing_data  = "breaching"
  alarm_actions       = [aws_sns_topic.alarms.arn]

  lifecycle {
    enabled = local.ai_node.registered
  }
}

resource "aws_cloudwatch_metric_alarm" "ai_node_root_disk" {
  alarm_name          = "${local.project}-ai-node-root-disk"
  alarm_description   = "The AI node's root file system is over ${local.ai_node.alarms.root_disk_percent} % full (root ADR-0643)."
  namespace           = "CWAgent"
  metric_name         = "disk_used_percent"
  dimensions          = { host = local.ai_node.host, path = "/", fstype = "ext4" }
  statistic           = "Maximum"
  period              = 300
  evaluation_periods  = 2
  threshold           = local.ai_node.alarms.root_disk_percent
  comparison_operator = "GreaterThanThreshold"
  treat_missing_data  = "missing"
  alarm_actions       = [aws_sns_topic.alarms.arn]

  lifecycle {
    enabled = local.ai_node.registered
  }
}
