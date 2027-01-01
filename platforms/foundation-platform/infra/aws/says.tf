# What a person says to production (contract says): each word's state machine, which infra/say writes, with the role that
# starts the word's task and the task itself. Who may start a machine is in infra/aws-ci-root said.tf, with the records'
# bucket. A new word is a line of says.words and its task here.

locals {
  says = local.contract.says
  # A word's task: its definition, the two roles it is handed, and what its command reads of what the word takes.
  say_tasks = {
    back = {
      definition = aws_ecs_task_definition.say_back.arn
      family     = aws_ecs_task_definition.say_back.family
      roles      = [aws_iam_role.say_back.arn, aws_iam_role.say_execution.arn]
      container  = { Name = "back", Command = "{% [$states.input.to] %}" }
    }
  }
  say_logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.dagster.name
      awslogs-region        = local.contract.region
      awslogs-stream-prefix = "say"
    }
  }
  # The services that answer people, and what ECS keeps of their deployments.
  say_services = [for kind in ["service", "service-deployment", "service-revision"] : "arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:${kind}/${aws_ecs_cluster.platform.name}/${local.project}-*"]
}

module "say" {
  source   = "../say"
  for_each = local.says.words
  name     = each.key
  word     = each.value
  records  = { bucket = local.says.bucket, prefix = local.says.prefix }
  retry    = local.task_start_retry
  # On demand: a word is said when something is wrong, and a reclaimed task would be half of it.
  task = {
    Cluster                  = aws_ecs_cluster.platform.arn
    TaskDefinition           = local.say_tasks[each.key].definition
    CapacityProviderStrategy = [for each in local.contract.ecs.long_run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
    NetworkConfiguration = {
      AwsvpcConfiguration = {
        Subnets        = local.egress_subnets
        SecurityGroups = [data.aws_security_group.tasks.id]
        AssignPublicIp = "DISABLED"
      }
    }
    Overrides = { ContainerOverrides = [local.say_tasks[each.key].container] }
  }
}

resource "aws_sfn_state_machine" "say" {
  for_each   = local.says.words
  name       = "${local.says.launcher}-${each.key}"
  role_arn   = aws_iam_role.say_launcher[each.key].arn
  type       = "STANDARD"
  definition = jsonencode(module.say[each.key].definition)
  depends_on = [aws_iam_role_policy.say_launcher]
}

resource "aws_iam_role" "say_launcher" {
  for_each             = local.says.words
  name                 = "${local.says.launcher}-${each.key}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "say_launcher" {
  for_each = local.says.words
  # Added to, never read or written over: the bucket takes a name once.
  statement {
    sid       = "WriteItDown"
    actions   = ["s3:PutObject"]
    resources = ["arn:aws:s3:::${local.says.bucket}/${local.says.prefix}*"]
  }
  statement {
    sid       = "RunTheWordsTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${local.say_tasks[each.key].family}:*"]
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
    resources = local.say_tasks[each.key].roles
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

resource "aws_iam_role_policy" "say_launcher" {
  for_each = local.says.words
  name     = "say"
  role     = aws_iam_role.say_launcher[each.key].id
  policy   = data.aws_iam_policy_document.say_launcher[each.key].json
}

# What ECS needs to start a word's task: its image and its log. A word whose task is given a secret has an execution role of its own.
resource "aws_iam_role" "say_execution" {
  name                 = "${local.says.launcher}-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

resource "aws_iam_role_policy_attachment" "say_execution" {
  role       = aws_iam_role.say_execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

# back: the services that answer people on what they ran under an earlier release
# (orchestration/foundation_dagster/service_back.py).
resource "aws_iam_role" "say_back" {
  name                 = "${local.says.launcher}-back"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "say_back" {
  statement {
    sid       = "ReadWhichReleaseMovedProductionWhen"
    actions   = ["s3:GetObject"]
    resources = ["arn:aws:s3:::${local.says.bucket}/${local.says.moves_prefix}*"]
  }
  statement {
    sid       = "ListThem"
    actions   = ["s3:ListBucket"]
    resources = ["arn:aws:s3:::${local.says.bucket}"]
    condition {
      test     = "StringLike"
      variable = "s3:prefix"
      values   = ["${local.says.moves_prefix}*"]
    }
  }
  statement {
    sid       = "ListTheServices"
    actions   = ["ecs:ListServices"]
    resources = ["*"]
    condition {
      test     = "ArnEquals"
      variable = "ecs:cluster"
      values   = [aws_ecs_cluster.platform.arn]
    }
  }
  statement {
    sid       = "PutTheServicesThatAnswerPeopleBack"
    actions   = ["ecs:DescribeServiceDeployments", "ecs:DescribeServiceRevisions", "ecs:DescribeServices", "ecs:ListServiceDeployments", "ecs:UpdateService"]
    resources = local.say_services
  }
}

resource "aws_iam_role_policy" "say_back" {
  name   = "say-back"
  role   = aws_iam_role.say_back.id
  policy = data.aws_iam_policy_document.say_back.json
}

resource "aws_ecs_task_definition" "say_back" {
  family                   = "${local.says.launcher}-back"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.contract.ecs.one_off_task_size.cpu
  memory                   = local.contract.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.say_execution.arn
  task_role_arn            = aws_iam_role.say_back.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name             = "back"
    image            = var.dagster_image
    essential        = true
    entryPoint       = ["python", "orchestration/foundation_dagster/service_back.py"]
    environment      = [{ name = "AWS_REGION", value = local.contract.region }]
    logConfiguration = local.say_logs
  }])
}
