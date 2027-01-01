# What a person says to production (contract says): each word's state machine, which infra/say writes, with the role that
# does its steps and the task, where the word has one. Who may start a machine is in infra/aws-ci-root said.tf, with the
# records' bucket. A new word is a line of says.words and its task, or its steps, here.

locals {
  says = local.contract.says
  # A word's task: its definition, the two roles it is handed, and what its command reads of what the word takes.
  say_tasks = { for word, task in {
    back = {
      definition = aws_ecs_task_definition.say_back.arn
      family     = aws_ecs_task_definition.say_back.family
      roles      = [aws_iam_role.say_back.arn, aws_iam_role.say_execution.arn]
      container  = { Name = "back", Command = "{% [$states.input.to] %}" }
    }
    sign_out = local.identity_runs ? {
      definition = aws_ecs_task_definition.say_sign_out.arn
      family     = aws_ecs_task_definition.say_sign_out.family
      roles      = [aws_iam_role.identity_execution["sign_out"].arn]
      container  = { Name = "sign-out", Command = "{% [$states.input.who] %}" }
    } : null
  } : word => task if task != null }
  # close and open: one key of the front's store, which infra/cdn makes and no stack writes (contract closing). Its
  # version is asked again each time, since a write names the one it changes. Its name finds it, so neither stack waits
  # for the other's apply.
  say_store  = jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json")).closing.store
  say_stores = "arn:aws:cloudfront::${local.contract.account.id}:key-value-store/"
  say_closed = "{% '${local.say_stores}' & $store.KeyValueStore.Id %}"
  say_keys = {
    close = { name = "CloseIt", does = "putKey", may = "PutKey", key = {
      Key   = "{% $states.input.what %}"
      Value = "{% $string({'why': $states.input.told, 'until': $states.input.until}) %}"
    } }
    open = { name = "OpenIt", does = "deleteKey", may = "DeleteKey", key = { Key = "{% $states.input.what %}" } }
  }
  # stop and start: how many tasks the service has, which no apply sets (dagster.tf ignore_changes).
  say_counts      = { stop = 0, start = 1 }
  say_asked_again = [{ ErrorEquals = ["States.TaskFailed"], IntervalSeconds = 1, BackoffRate = 2, MaxAttempts = 3 }]
  # A word's steps, as infra/say takes them.
  say_steps = merge(
    { for word, task in local.say_tasks : word => [{
      name     = "DoIt"
      resource = "arn:aws:states:::ecs:runTask.sync"
      retry    = local.task_start_retry
      keep     = null
      # On demand: a word is said when something is wrong, and a reclaimed task would be half of it.
      arguments = {
        Cluster                  = aws_ecs_cluster.platform.arn
        TaskDefinition           = task.definition
        CapacityProviderStrategy = [for each in local.contract.ecs.long_run_capacity_provider_strategy : { CapacityProvider = each.capacityProvider, Weight = each.weight }]
        NetworkConfiguration = {
          AwsvpcConfiguration = {
            Subnets        = local.egress_subnets
            SecurityGroups = [data.aws_security_group.tasks.id]
            AssignPublicIp = "DISABLED"
          }
        }
        Overrides = { ContainerOverrides = [task.container] }
      }
    }] },
    { for word, key in local.say_keys : word => [
      {
        name      = "FindTheStore"
        resource  = "arn:aws:states:::aws-sdk:cloudfront:describeKeyValueStore"
        arguments = { Name = local.say_store }
        retry     = local.say_asked_again
        keep      = "store"
      },
      {
        name      = "AskItsVersion"
        resource  = "arn:aws:states:::aws-sdk:cloudfrontkeyvaluestore:describeKeyValueStore"
        arguments = { KvsARN = local.say_closed }
        retry     = local.say_asked_again
        keep      = "version"
      },
      {
        name      = key.name
        resource  = "arn:aws:states:::aws-sdk:cloudfrontkeyvaluestore:${key.does}"
        arguments = merge(key.key, { KvsARN = local.say_closed, IfMatch = "{% $version.ETag %}" })
        retry     = []
        keep      = null
      },
    ] },
    { for word, count in local.say_counts : word => [{
      name      = "SetTheCount"
      resource  = "arn:aws:states:::aws-sdk:ecs:updateService"
      arguments = { Cluster = aws_ecs_cluster.platform.arn, Service = aws_ecs_service.dagster["daemon"].name, DesiredCount = count }
      retry     = local.say_asked_again
      keep      = null
    }] },
  )
  # The words that can be said: those whose steps are there.
  say_words = { for word, each in local.says.words : word => each if contains(keys(local.say_steps), word) }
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
  for_each = local.say_words
  name     = each.key
  word     = each.value
  records  = { bucket = local.says.bucket, prefix = local.says.prefix }
  steps    = local.say_steps[each.key]
}

resource "aws_sfn_state_machine" "say" {
  for_each   = local.say_words
  name       = "${local.says.launcher}-${each.key}"
  role_arn   = aws_iam_role.say_launcher[each.key].arn
  type       = "STANDARD"
  definition = jsonencode(module.say[each.key].definition)
  depends_on = [aws_iam_role_policy.say_launcher]
}

resource "aws_iam_role" "say_launcher" {
  for_each             = local.say_words
  name                 = "${local.says.launcher}-${each.key}-launcher"
  assume_role_policy   = data.aws_iam_policy_document.states_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "say_launcher" {
  for_each                = local.say_words
  source_policy_documents = [merge(data.aws_iam_policy_document.say_runs, data.aws_iam_policy_document.say_writes, data.aws_iam_policy_document.say_counts)[each.key].json]
  # Added to, never read or written over: the bucket takes a name once.
  statement {
    sid       = "WriteItDown"
    actions   = ["s3:PutObject"]
    resources = ["arn:aws:s3:::${local.says.bucket}/${local.says.prefix}*"]
  }
}

data "aws_iam_policy_document" "say_runs" {
  for_each = local.say_tasks
  statement {
    sid       = "RunTheWordsTask"
    actions   = ["ecs:RunTask"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:task-definition/${each.value.family}:*"]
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
    resources = each.value.roles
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

data "aws_iam_policy_document" "say_writes" {
  for_each = local.say_keys
  # CloudFront tells its stores apart by an id it gives one when it is made, not by name.
  statement {
    sid       = "WriteTheFrontsStore"
    actions   = ["cloudfront:DescribeKeyValueStore", "cloudfront-keyvaluestore:DescribeKeyValueStore", "cloudfront-keyvaluestore:${each.value.may}"]
    resources = ["${local.say_stores}*"]
  }
}

data "aws_iam_policy_document" "say_counts" {
  for_each = local.say_counts
  statement {
    sid       = "SetTheDaemonsCount"
    actions   = ["ecs:UpdateService"]
    resources = ["arn:aws:ecs:${local.contract.region}:${local.contract.account.id}:service/${aws_ecs_cluster.platform.name}/${aws_ecs_service.dagster["daemon"].name}"]
  }
}

resource "aws_iam_role_policy" "say_launcher" {
  for_each = local.say_words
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

# sign_out: everyone of an organization at once (orchestration/foundation_dagster/sign_out.py), beside a Zitadel of its
# own, since nothing else in the VPC reaches the service's port (privacy.tf).
resource "aws_ecs_task_definition" "say_sign_out" {
  family                   = "${local.says.launcher}-sign-out"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.one_off_size.cpu
  memory                   = local.identity_service.one_off_size.memory
  execution_role_arn       = aws_iam_role.identity_execution["sign_out"].arn
  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([
    merge(module.database_trust.container, { logConfiguration = local.identity_logs }),
    local.zitadel_beside,
    {
      name       = "sign-out"
      image      = var.dagster_image
      essential  = true
      entryPoint = ["python", "orchestration/foundation_dagster/sign_out.py"]
      # A task told to stop goes on until the organization is on again; ECS stops its Zitadel after it (dependsOn).
      stopTimeout = 120
      environment = [
        { name = "ZITADEL_URL", value = "http://localhost:${local.identity_service.zitadel_port}" },
        { name = "ISSUER_HOST", value = local.identity_issuer.host },
      ]
      secrets          = [{ name = "ADMIN_TOKEN", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" }]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      logConfiguration = local.identity_logs
    },
  ])

  lifecycle {
    enabled = local.identity_runs
  }
}
