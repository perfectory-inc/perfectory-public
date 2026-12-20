# The production checks (contract checks, reader, ci.check): a worker's read-only check of production runs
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
  # CloudTrail's event history of the account's calls (check ecs-events: RunTask and ECS's refusals); it has no
  # resource of its own.
  statement {
    sid       = "ReadTheCallHistory"
    actions   = ["cloudtrail:LookupEvents"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.contract.region]
    }
  }
  # Cost Explorer has one endpoint (us-east-1) and no resource of its own; its anomaly monitors and subscriptions
  # are read as a list.
  statement {
    sid       = "ReadTheCosts"
    actions   = ["ce:GetAnomalyMonitors", "ce:GetAnomalySubscriptions", "ce:GetCostAndUsage", "ce:GetCostForecast"]
    resources = ["*"]
  }
  # Compute Optimizer's enrollment and its ECS services' recommendations (contract sizing; its user guide's read
  # policy also lists ecs:ListServices and ecs:ListClusters, which DescribeTheServices grants).
  statement {
    sid       = "ReadTheSizeRecommendations"
    actions   = ["compute-optimizer:GetECSServiceRecommendations", "compute-optimizer:GetEnrollmentStatus"]
    resources = ["*"]
    condition {
      test     = "StringEquals"
      variable = "aws:RequestedRegion"
      values   = [local.contract.region]
    }
  }
}

resource "aws_iam_policy" "reader" {
  name        = local.contract.reader.policy
  description = "What a read-only reader of the platform may read (root ADR-0648): its logs, its control plane's descriptions, its alarms and metrics, its costs and their anomaly monitors, its size recommendations."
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

# The check task's own catalog identity: its reader principal's client and the catalog's
# address. The key's policy lets this role decrypt that one client secret, through SSM only (infra/aws-lakekeeper
# parameters.tf secret_readers), so no kms grant is here.
locals {
  check_catalog_client = concat([for field in ["client_id", "client_secret"] : "${local.lakekeeper_parameters}/principal/${local.contract.checks.catalog_principal}/${field}"], local.lakekeeper_catalog)
}

data "aws_iam_policy_document" "check_catalog" {
  statement {
    sid       = "ReadItsCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = local.check_catalog_client
  }
}

resource "aws_iam_role_policy" "check_catalog" {
  name   = "catalog-client"
  role   = aws_iam_role.check.id
  policy = data.aws_iam_policy_document.check_catalog.json
}

# r2-list (contract checks.r2_list): the vendor's one read-only alias for the checks, which mints object-read-only on
# its areas alone; no other role invokes it.
data "aws_iam_policy_document" "check_r2_list" {
  statement {
    sid       = "AskTheVendorForTheListedAreasReader"
    actions   = ["lambda:InvokeFunction"]
    resources = [aws_lambda_alias.check_r2_list.arn]
  }
}

resource "aws_iam_role_policy" "check_r2_list" {
  name   = "r2-list"
  role   = aws_iam_role.check.id
  policy = data.aws_iam_policy_document.check_r2_list.json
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

# The load test (contract checks.load, config/load-test.contract.json): its own task family, the check
# task's image and entry point with a task role that may only put its run's files into the results bucket, out to
# HTTPS alone from a public address in the public subnets (network.egress.exceptions), so the production loads' NAT
# carries none of it; a scenario whose egress is nat (the login's, small answers) goes out through the NAT's fixed
# address instead, which the issuer's rate limit can exempt (aws-platform identity.rate_limit_reason).
locals {
  load           = local.contract.checks.load
  load_scenarios = jsondecode(file("${path.module}/../../config/load-test.contract.json")).scenarios
  load_instances = { for name, scenario in local.load_scenarios : name => scenario.instances }
  load_via_nat   = sort([for name, scenario in local.load_scenarios : name if lookup(scenario, "egress", "public") == "nat"])
}

# What a load test leaves beside its log lines (checks.load.results): kept expire_days, then gone. No bucket policy (the
# CI makes none): the load task's role puts and perfectory-ops' check role reads, each by its IAM policy.
resource "aws_s3_bucket" "load_results" {
  bucket = local.load.results.bucket
}

resource "aws_s3_bucket_ownership_controls" "load_results" {
  bucket = aws_s3_bucket.load_results.id
  rule {
    object_ownership = "BucketOwnerEnforced"
  }
}

resource "aws_s3_bucket_public_access_block" "load_results" {
  bucket                  = aws_s3_bucket.load_results.id
  block_public_acls       = true
  block_public_policy     = true
  ignore_public_acls      = true
  restrict_public_buckets = true
}

resource "aws_s3_bucket_server_side_encryption_configuration" "load_results" {
  bucket = aws_s3_bucket.load_results.id
  rule {
    apply_server_side_encryption_by_default {
      sse_algorithm = "AES256"
    }
  }
}

resource "aws_s3_bucket_lifecycle_configuration" "load_results" {
  bucket = aws_s3_bucket.load_results.id
  rule {
    id     = "expire"
    status = "Enabled"
    filter {}
    expiration {
      days = local.load.results.expire_days
    }
    abort_incomplete_multipart_upload {
      days_after_initiation = 1
    }
  }
}

# The load task's role: it puts its run's files under the results prefix, reads the Workers' load-test tokens
# (checks.load.load_tokens, W139b) and, for round 2's catalog flow, the checks' reader client (as check_catalog; the
# key's policy lets it decrypt that one secret through SSM, infra/aws-lakekeeper parameters.tf), nothing else.
resource "aws_iam_role" "load" {
  name                 = local.contract.checks.load.task_role
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "load" {
  statement {
    sid       = "PutItsRunsFiles"
    actions   = ["s3:PutObject", "s3:AbortMultipartUpload"]
    resources = ["${aws_s3_bucket.load_results.arn}/${local.load.results.prefix}*"]
  }
  statement {
    sid       = "ReadTheWorkersLoadTokens"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [for name in values(local.load.load_tokens) : aws_secretsmanager_secret.source[name].arn]
  }
  statement {
    sid       = "ReadTheLoadClients"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.identity_load_clients.arn]
  }
  statement {
    sid       = "ReadTheChecksCatalogClient"
    actions   = ["ssm:GetParameters"]
    resources = local.check_catalog_client
  }
}

resource "aws_iam_role_policy" "load" {
  name   = "load-results"
  role   = aws_iam_role.load.id
  policy = data.aws_iam_policy_document.load.json
}

resource "aws_security_group" "load" {
  name        = local.contract.checks.load.security_group
  description = "Load test instances: out to HTTPS, no inbound"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "load_https" {
  security_group_id = aws_security_group.load.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_ecs_task_definition" "load" {
  family                   = local.contract.checks.load.family
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.checks.names[local.contract.checks.load.name].cpu
  memory                   = local.contract.checks.names[local.contract.checks.load.name].memory
  execution_role_arn       = aws_iam_role.check_execution.arn
  task_role_arn            = aws_iam_role.load.arn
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
    ]
    # The time between ECS's SIGTERM and its SIGKILL: k6 stops gracefully and writes its summary in it.
    stopTimeout = local.contract.checks.load.stop_timeout_seconds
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
    resources = [for family in [local.contract.ci.check.task.family, local.contract.checks.load.family] : "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${family}:*"]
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
    resources = [aws_iam_role.check.arn, aws_iam_role.check_execution.arn, aws_iam_role.load.arn]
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
# A start ECS refuses (Fargate's "Capacity is unavailable at this time") is asked again by the contract's rule
# (ecs.task_start): a check's own failure is States.TaskFailed, not this, and is not asked again.
locals {
  task_start_retry = [{
    ErrorEquals     = ["ECS.AmazonECSException"]
    IntervalSeconds = local.contract.ecs.task_start.backoff.first_seconds
    BackoffRate     = local.contract.ecs.task_start.backoff.rate
    MaxDelaySeconds = local.contract.ecs.task_start.backoff.max_seconds
    MaxAttempts     = local.contract.ecs.task_start.backoff.attempts
  }]
}

resource "aws_sfn_state_machine" "check" {
  name     = local.contract.ci.check.launcher
  role_arn = aws_iam_role.check_launcher.arn
  type     = "STANDARD"
  definition = jsonencode({
    Comment       = "Runs one declared production check."
    QueryLanguage = "JSONata"
    StartAt       = "OnlyADeclaredCheck"
    States = {
      OnlyADeclaredCheck = {
        Type = "Choice"
        Choices = [{
          Condition = "{% $states.input.check = '${local.contract.checks.load.name}' and $type($states.input.args) = 'string' and $parse($states.input.args).scenario in ${jsonencode(keys(local.load_instances))} %}"
          Next      = "LoadFromEveryInstance"
          }, {
          Condition = "{% $type($states.input.check) = 'string' and $states.input.check in ${jsonencode(keys(local.contract.checks.names))} and $states.input.check != '${local.contract.checks.load.name}' and $type($states.input.args) = 'string' %}"
          Next      = "RunTheCheck"
        }]
        Default = "NotADeclaredCheck"
      }
      NotADeclaredCheck = {
        Type  = "Fail"
        Error = "NotADeclaredCheck"
        Cause = "A check is one of the contract's checks.names, with its arguments as one string (a load test's naming one of config/load-test.contract.json's scenarios)."
      }
      # One task per instance of the scenario, all at once, each told its segment and the moment to start;
      # an instance that fails leaves the others running, and the collect reads every one.
      LoadFromEveryInstance = {
        Type           = "Map"
        Items          = "{% [0..($lookup(${jsonencode(local.load_instances)}, $parse($states.input.args).scenario) - 1)] %}"
        MaxConcurrency = 0
        ItemSelector = {
          args      = "{% $states.input.args %}"
          instance  = "{% $states.context.Map.Item.Value %}"
          instances = "{% $lookup(${jsonencode(local.load_instances)}, $parse($states.input.args).scenario) %}"
          start_at  = "{% $toMillis($states.context.Execution.StartTime) + ${local.contract.checks.load.start_delay_seconds * 1000} %}"
          run       = "{% $states.context.Execution.Name %}"
        }
        ItemProcessor = {
          ProcessorConfig = { Mode = "INLINE" }
          StartAt         = "RunALoadInstance"
          States = {
            RunALoadInstance = {
              Type     = "Task"
              Resource = "arn:aws:states:::ecs:runTask.sync"
              Arguments = {
                Cluster                  = aws_ecs_cluster.platform.arn
                TaskDefinition           = aws_ecs_task_definition.load.arn
                CapacityProviderStrategy = [for each in local.contract.ecs.long_run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
                NetworkConfiguration = {
                  AwsvpcConfiguration = {
                    Subnets        = "{% $parse($states.input.args).scenario in ${jsonencode(local.load_via_nat)} ? ${jsonencode(local.egress_subnets)} : ${jsonencode([for subnet in aws_subnet.public : subnet.id])} %}"
                    SecurityGroups = [aws_security_group.load.id]
                    AssignPublicIp = "{% $parse($states.input.args).scenario in ${jsonencode(local.load_via_nat)} ? 'DISABLED' : 'ENABLED' %}"
                  }
                }
                Overrides = {
                  ContainerOverrides = [{
                    Name    = local.contract.checks.container
                    Command = "{% ['${local.contract.checks.load.name}', $string($merge([$parse($states.input.args), {'instance': $states.input.instance, 'instances': $states.input.instances, 'start_at': $states.input.start_at, 'run': $states.input.run}]))] %}"
                  }]
                }
              }
              # An inline Map stops every instance when one fails (a tolerated failure share is the distributed Map's alone):
              # an instance's failure is its result instead, its error and the stopped task in the cause, and the
              # others run to their end.
              Retry = local.task_start_retry
              Catch = [{ ErrorEquals = ["States.ALL"], Output = "{% $states.errorOutput %}", Next = "AnInstanceThatFailed" }]
              End   = true
            }
            AnInstanceThatFailed = {
              Type = "Pass"
              End  = true
            }
          }
        }
        End = true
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
              Subnets        = local.egress_subnets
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
        Retry = local.task_start_retry
        End   = true
      }
    }
  })
  depends_on = [aws_iam_role_policy.check_launcher]
}

output "check_launcher" {
  value = aws_sfn_state_machine.check.arn
}
