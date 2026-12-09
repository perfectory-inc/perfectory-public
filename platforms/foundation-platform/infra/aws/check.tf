# The production checks (root ADR-0648; contract checks, reader, ci.check): a worker's read-only check of production runs
# here as one ECS task, never from a laptop's SSO session. The role main of the private repository perfectory-ops
# assumes (infra/aws-ci-root check.tf) starts only the launcher below and reads its runs and the check's log.
#
# The launcher is Step Functions' ECS RunTask integration (runTask.sync), so no caller ever calls RunTask: RunTask's
# caller may override a container's command, environment and roles, and IAM has no condition on an override. Its
# definition fixes the task definition, the private subnets, the check's security group, no public IP and the capacity;
# it admits a declared check alone (contract checks.names) and puts into the task nothing but that check's name and its
# arguments, at that check's size. The task's entry point is the check runner (checks.entry_point), which RunTask
# cannot override and which checks the name and the arguments again.
#
# What a check may read is its task role's: the platform's one read-only reader policy (contract reader), which a later
# reader (the Dawneer server) attaches as well, copying nothing.

# The reader: explicit allows only, never ReadOnlyAccess, so no state, secret value or object is in it.
data "aws_iam_policy_document" "reader" {
  statement {
    sid       = "ReadThePlatformsLogs"
    actions   = ["logs:DescribeLogStreams", "logs:FilterLogEvents", "logs:GetLogEvents", "logs:StartQuery"]
    resources = flatten([for group in local.contract.reader.log_groups : ["arn:aws:logs:${local.contract.region}:${local.contract.account.id}:log-group:${group}", "arn:aws:logs:${local.contract.region}:${local.contract.account.id}:log-group:${group}:*"]])
  }
  # A query's results and its stop are by query id, and the groups' list is the Region's: no resource narrows them.
  statement {
    sid       = "FollowItsQueries"
    actions   = ["logs:DescribeLogGroups", "logs:DescribeQueries", "logs:GetQueryResults", "logs:StopQuery"]
    resources = ["*"]
  }
  statement {
    sid       = "DescribeTheServices"
    actions   = ["cloudwatch:DescribeAlarms", "cloudwatch:GetMetricData", "cloudwatch:ListMetrics", "ecs:Describe*", "ecs:List*"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.contract.region]
    }
  }
  # Cost Explorer has one endpoint (us-east-1) and no resource of its own.
  statement {
    sid       = "ReadTheCosts"
    actions   = ["ce:GetCostAndUsage", "ce:GetCostForecast"]
    resources = ["*"]
  }
}

resource "aws_iam_policy" "reader" {
  name        = local.contract.reader.policy
  description = "What a read-only reader of the platform may read (root ADR-0648): its logs, its control plane's descriptions, its alarms and metrics, its costs."
  policy      = data.aws_iam_policy_document.reader.json
}

resource "aws_cloudwatch_log_group" "check" {
  name              = local.contract.ci.check.task.log_group
  retention_in_days = local.contract.checks.log_retention_days
}

resource "aws_iam_role" "check" {
  name                 = local.contract.ci.check.task.role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

# The check task's own catalog identity (root ADR-0648 decision 6): its reader principal's client and the catalog's
# address. The key's policy lets this role decrypt that one client secret, through SSM only (infra/aws-lakekeeper
# parameters.tf secret_readers), so no kms grant is here.
data "aws_iam_policy_document" "check_catalog" {
  statement {
    sid       = "ReadItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = concat([for field in ["client_id", "client_secret"] : "${local.lakekeeper_parameters}/principal/${local.contract.checks.catalog_principal}/${field}"], local.lakekeeper_catalog)
  }
}

resource "aws_iam_role_policy" "check_catalog" {
  name   = "catalog-client"
  role   = aws_iam_role.check.id
  policy = data.aws_iam_policy_document.check_catalog.json
}

resource "aws_iam_role_policy_attachment" "check_reader" {
  role       = aws_iam_role.check.name
  policy_arn = aws_iam_policy.reader.arn
}

# It injects nothing: it writes the check's log.
resource "aws_iam_role" "check_execution" {
  name                 = local.contract.ci.check.task.execution_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "check_execution" {
  statement {
    sid       = "WriteTheChecksLog"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.check.arn}:log-stream:*"]
  }
}

resource "aws_iam_role_policy" "check_execution" {
  name   = "check-execution"
  role   = aws_iam_role.check_execution.id
  policy = data.aws_iam_policy_document.check_execution.json
}

# Out: AWS's APIs over TLS (through the NAT), and the Dagster webserver's GraphQL. Nothing comes in.
resource "aws_security_group" "check" {
  name        = local.contract.ci.check.task.security_group
  description = "Production checks: no inbound"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "check_https" {
  security_group_id = aws_security_group.check.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_egress_rule" "check_webserver" {
  security_group_id            = aws_security_group.check.id
  ip_protocol                  = "tcp"
  from_port                    = local.contract.checks.webserver_port
  to_port                      = local.contract.checks.webserver_port
  referenced_security_group_id = aws_security_group.tasks.id
}

# The webserver's port from the checks alone; every other task of the group still takes nothing in.
resource "aws_vpc_security_group_ingress_rule" "webserver_from_checks" {
  security_group_id            = aws_security_group.tasks.id
  ip_protocol                  = "tcp"
  from_port                    = local.contract.checks.webserver_port
  to_port                      = local.contract.checks.webserver_port
  referenced_security_group_id = aws_security_group.check.id
}

resource "aws_ecs_task_definition" "check" {
  family                   = local.contract.ci.check.task.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = min([for check in local.contract.checks.names : check.cpu]...)
  memory                   = min([for check in local.contract.checks.names : check.memory]...)
  task_role_arn            = aws_iam_role.check.arn
  execution_role_arn       = aws_iam_role.check_execution.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name       = local.contract.checks.container
    image      = var.dagster_image
    essential  = true
    entryPoint = local.contract.checks.entry_point
    environment = [
      { name = "AWS_REGION", value = local.contract.region },
      { name = "CHECK_CLUSTER", value = aws_ecs_cluster.platform.name },
      { name = "CHECK_WEBSERVER_SERVICE", value = local.dagster.services.webserver.name },
      { name = "CHECK_WEBSERVER_PORT", value = tostring(local.contract.checks.webserver_port) },
    ]
    logConfiguration = {
      logDriver = "awslogs"
      options = {
        awslogs-group         = aws_cloudwatch_log_group.check.name
        awslogs-region        = local.contract.region
        awslogs-stream-prefix = "check"
      }
    }
  }])
}

# The launcher's own role: it runs the check task with the task's two roles, follows it, and keeps the rule Step
# Functions uses to hear that an ECS task stopped (the runTask.sync integration's IAM, Step Functions developer guide).
data "aws_iam_policy_document" "states_assume" {
  statement {
    actions = ["sts:AssumeRole"]
    principals {
      type        = "Service"
      identifiers = ["states.amazonaws.com"]
    }
    condition {
      test     = "StringEquals"
      variable = "aws:SourceAccount"
      values   = [local.contract.account.id]
    }
  }
}

resource "aws_iam_role" "check_launcher" {
  name                 = "${local.contract.ci.check.launcher}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "check_launcher" {
  statement {
    sid       = "RunTheCheckTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.contract.ci.check.task.family}:*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "FollowIt"
    actions   = ["ecs:DescribeTasks", "ecs:StopTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task/${aws_ecs_cluster.platform.name}/*"]
  }
  statement {
    sid       = "HandItItsRoles"
    actions   = ["iam:PassRole"]
    resources = [aws_iam_role.check.arn, aws_iam_role.check_execution.arn]
    condition {
      test     = "StringEquals"
      variable = "iam:PassedToService"
      values   = ["ecs-tasks.amazonaws.com"]
    }
  }
  statement {
    sid       = "HearThatItStopped"
    actions   = ["events:DescribeRule", "events:PutRule", "events:PutTargets"]
    resources = ["arn:aws:events:${local.contract.region}:${local.contract.account.id}:rule/StepFunctionsGetEventsForECSTaskRule"]
  }
}

resource "aws_iam_role_policy" "check_launcher" {
  name   = "check-launcher"
  role   = aws_iam_role.check_launcher.id
  policy = data.aws_iam_policy_document.check_launcher.json
}

# JSONata (Step Functions' query language since 2024-11): the check's name must be one of the contract's and its
# arguments a string; the task gets that name and those arguments as its command, at the check's size, and nothing else.
resource "aws_sfn_state_machine" "check" {
  name     = local.contract.ci.check.launcher
  role_arn = aws_iam_role.check_launcher.arn
  type     = "STANDARD"
  definition = jsonencode({
    Comment       = "Runs one declared production check (root ADR-0648)."
    QueryLanguage = "JSONata"
    StartAt       = "OnlyADeclaredCheck"
    States = {
      OnlyADeclaredCheck = {
        Type = "Choice"
        Choices = [{
          Condition = "{% $type($states.input.check) = 'string' and $states.input.check in ${jsonencode(keys(local.contract.checks.names))} and $type($states.input.args) = 'string' %}"
          Next      = "RunTheCheck"
        }]
        Default = "NotADeclaredCheck"
      }
      NotADeclaredCheck = {
        Type  = "Fail"
        Error = "NotADeclaredCheck"
        Cause = "A check is one of the contract's checks.names, with its arguments as one string."
      }
      RunTheCheck = {
        Type     = "Task"
        Resource = "arn:aws:states:::ecs:runTask.sync"
        Arguments = {
          Cluster                  = aws_ecs_cluster.platform.arn
          TaskDefinition           = aws_ecs_task_definition.check.arn
          CapacityProviderStrategy = [for each in local.contract.ecs.run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
          NetworkConfiguration = {
            AwsvpcConfiguration = {
              Subnets        = [for subnet in aws_subnet.private : subnet.id]
              SecurityGroups = [aws_security_group.check.id]
              AssignPublicIp = "DISABLED"
            }
          }
          Overrides = {
            Cpu    = "{% $string($lookup(${jsonencode({ for name, check in local.contract.checks.names : name => check.cpu })}, $states.input.check)) %}"
            Memory = "{% $string($lookup(${jsonencode({ for name, check in local.contract.checks.names : name => check.memory })}, $states.input.check)) %}"
            ContainerOverrides = [{
              Name    = local.contract.checks.container
              Command = "{% [$states.input.check, $states.input.args] %}"
            }]
          }
        }
        End = true
      }
    }
  })
  depends_on = [aws_iam_role_policy.check_launcher]
}

output "check_launcher" {
  value = aws_sfn_state_machine.check.arn
}
