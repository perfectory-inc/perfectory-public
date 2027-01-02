# One always-on service of ours: its log group, its two roles, its security group, its task (the program and the tunnel
# to it), its ECS service, its door on the load balancer and the alarms of what the public meets there. The program is one
# of the service shell's, or a Next server (var.next). What differs from one service to the next is its folder's
# service.json; what only the stack knows (a secret's ARN, a queue's URL) its caller passes. Every name is the folder's.
#
# A change here is a change of every service made of it: read in the plan how many tasks would start again.

variable "name" {
  type = string
}

variable "service" {
  description = "Its service.json, whole: {port, door: the front it answers at, none is a service with no door, size, scaling (the platform's autoscaling reads the rest of it), command: none is the image's own, database: none is a service that asks none, and *_reason}."
  type        = any # an object type would drop a key it does not know without a word, and the plan would go on without it

  validation {
    condition = alltrue(flatten([for key, value in var.service : [
      contains(local.known, key), [for inner in try(keys(value), []) : contains(local.known, "${key}.${inner}")]
    ]]))
    error_message = "This service.json has a key no one reads. The keys are ${join(", ", local.known)}."
  }
}

variable "group_description" {
  description = "Of its security group, which AWS makes anew when this changes."
  type        = string
}

variable "image" {
  type = string
}

variable "next" {
  description = "Whether it is a Next server: it reads its port, its database and whom it calls by other names, and its tunnel alone asks it, on the loopback."
  type        = bool
  default     = false
}

variable "health" {
  description = "The program's health check command."
  type        = list(string)
}

variable "database" {
  description = "Its login's URL, without a password, and where the password is."
  type        = object({ url = string, password = string })
  default     = null
}

variable "beside" {
  description = "The containers its program waits for, the volume they share with it, where the program mounts that and which of them it waits for."
  type        = object({ volume = string, containers = any, mount = any, after = any })
  default     = null
}

variable "calls" {
  description = "{a service of ours it calls: its URL inside the VPC}."
  type        = map(string)
}

variable "environment" {
  description = "What it reads beside its port, its database and whom it calls."
  type        = map(string)
}

variable "secrets" {
  description = "{an environment variable: where its value is}, which its execution role alone reads for it."
  type        = map(string)
}

variable "execution_statements" {
  description = "Rights its execution role needs beside its secrets'."
  type        = list(object({ sid = string, actions = list(string), resources = list(string) }))
  default     = []
}

variable "policy" {
  description = "What the program itself may do, {json: a policy document}; none: nothing. An object, so that a plan knows there is one while its text waits for a resource that changes."
  type        = object({ json = string })
  default     = null
}

variable "tunnel" {
  description = "The connector's image and where its token is."
  type        = object({ image = string, token = string })
}

variable "door" {
  description = "Where the public reaches it: the front whose load balancer it stands behind and its path patterns there (../doors), null for a service that has none."
  type        = object({ front = string, paths = list(string) })
  default     = null
}

variable "registry" {
  description = "Its private name's Cloud Map service; none: no service of ours calls it."
  type        = string
  default     = null
}

variable "restart_on" {
  description = "Values it starts again for, beside its task's own change."
  type        = map(string)
  default     = null
}

variable "after" {
  description = "What is made before its first task starts."
  type        = any
  default     = []
}

variable "platform" {
  description = "What every service shares."
  type = object({
    project          = string
    region           = string
    cluster          = string
    vpc              = string
    subnets          = list(string)
    tasks_group      = string
    boundary         = string
    trust            = string
    retention_days   = number
    health_check     = map(number)
    circuit_breaker  = object({ enable = bool, rollback = bool })
    tunnel_port      = number
    tunnel_metrics   = string
    tunnel_variables = list(object({ name = string, value = string }))
    answers          = object({ good_percent = number, fast_percent = number, write_ms = number, page_ms = number })
    door = object({
      balancer       = string
      listener       = string
      security_group = string
      hostnames      = map(string)
      drain_seconds  = number
      variables      = map(string)
      health_check   = object({ path = string, interval = number, timeout = number, healthy_threshold = number, unhealthy_threshold = number })
    })
  })
}

locals {
  known = ["command", "port", "door", "size", "size.cpu", "size.memory", "size_reason", "scaling", "scaling.min_tasks", "scaling.max_tasks",
  "scaling.cpu_target_percent", "scaling.memory_target_percent", "scaling_reason", "database", "database.connections"]
  full_name = "${var.platform.project}-${var.name}"
  container = var.next ? "web" : "api"
  prefix    = var.next ? "FOUNDATION_PLATFORM_" : "FOUNDATION_PLATFORM_${upper(replace(var.name, "-", "_"))}_"
  # A failed health check of a new task counts after this, and it is given up only when its retries fail too: the load
  # balancer waits for it as long.
  starts_within = var.next ? 30 : 15
  environment = merge(
    var.environment,
    var.door == null ? {} : var.platform.door.variables,
    { for called, url in var.calls : "${local.prefix}${upper(replace(called, "-", "_"))}_URL" => url },
    var.next ? tomap({ HOSTNAME = "127.0.0.1", PORT = tostring(var.service.port) }) : tomap({ "${local.prefix}LISTEN" = "0.0.0.0:${var.service.port}" }),
    { for database in var.database[*] : (var.next ? "DATABASE_URL" : "${local.prefix}DATABASE_URL") => database.url },
    { for database in lookup(var.service, "database", null)[*] : (var.next ? "DB_POOL_MAX" : "${local.prefix}DB_MAX_CONNECTIONS") => tostring(database.connections) },
  )
  # The password reaches sqlx and pg as PGPASSWORD: the URL names none.
  secrets = merge(var.secrets, { for database in var.database[*] : "PGPASSWORD" => database.password })
  beside  = [for container in try(var.beside.containers, []) : merge(container, { logConfiguration = local.logs })]
  # A secret's ARN is seven parts, and what follows them names a key inside it.
  injected = distinct([for from in concat(flatten([for container in local.beside : [for secret in try(container.secrets, []) : secret.valueFrom]]), values(local.secrets), [var.tunnel.token]) : join(":", slice(split(":", from), 0, 7)) if startswith(from, "arn:aws:secretsmanager:")])
  logs = {
    logDriver = "awslogs"
    options = {
      awslogs-group         = aws_cloudwatch_log_group.this.name
      awslogs-region        = var.platform.region
      awslogs-stream-prefix = var.name
    }
  }
}

resource "aws_cloudwatch_log_group" "this" {
  name              = "/${var.platform.project}/${var.name}"
  retention_in_days = var.platform.retention_days
}

# Pulls the image, writes the log and injects the secrets.
resource "aws_iam_role" "execution" {
  name                 = "${local.full_name}-execution"
  assume_role_policy   = var.platform.trust
  permissions_boundary = var.platform.boundary
}

resource "aws_iam_role_policy_attachment" "execution" {
  role       = aws_iam_role.execution.name
  policy_arn = "arn:aws:iam::aws:policy/service-role/AmazonECSTaskExecutionRolePolicy"
}

data "aws_iam_policy_document" "execution" {
  statement {
    sid       = "InjectItsSecrets"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = local.injected
  }
  dynamic "statement" {
    for_each = var.execution_statements
    content {
      sid       = statement.value.sid
      actions   = statement.value.actions
      resources = statement.value.resources
    }
  }
}

resource "aws_iam_role_policy" "execution" {
  name   = "${var.name}-execution"
  role   = aws_iam_role.execution.id
  policy = data.aws_iam_policy_document.execution.json
}

# The program's own.
resource "aws_iam_role" "task" {
  name                 = local.full_name
  assume_role_policy   = var.platform.trust
  permissions_boundary = var.platform.boundary
}

resource "aws_iam_role_policy" "task" {
  count  = var.policy == null ? 0 : 1
  name   = var.name
  role   = aws_iam_role.task.id
  policy = var.policy.json
}

# In, its callers' (internal-apis.tf) and the load balancer's alone; out, the tunnel's port. The tasks' group gives it HTTPS out, the catalog's
# port and the database's.
resource "aws_security_group" "this" {
  name        = local.full_name
  description = var.group_description
  vpc_id      = var.platform.vpc
}

resource "aws_vpc_security_group_egress_rule" "tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.this.id
  ip_protocol       = each.key
  from_port         = var.platform.tunnel_port
  to_port           = var.platform.tunnel_port
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_vpc_security_group_ingress_rule" "door" {
  count                        = var.door == null ? 0 : 1
  security_group_id            = aws_security_group.this.id
  ip_protocol                  = "tcp"
  from_port                    = var.service.port
  to_port                      = var.service.port
  referenced_security_group_id = var.platform.door.security_group
}

resource "aws_vpc_security_group_egress_rule" "door" {
  count                        = var.door == null ? 0 : 1
  security_group_id            = var.platform.door.security_group
  ip_protocol                  = "tcp"
  from_port                    = var.service.port
  to_port                      = var.service.port
  referenced_security_group_id = aws_security_group.this.id
}

# Requests go round the servers in turn, AWS's default: counting those in flight would send every new one to a new server
# until it held as many open conversation streams as the others.
resource "aws_lb_target_group" "this" {
  count                = var.door == null ? 0 : 1
  name                 = local.full_name
  target_type          = "ip"
  port                 = var.service.port
  protocol             = "HTTP"
  vpc_id               = var.platform.vpc
  deregistration_delay = var.platform.door.drain_seconds
  health_check {
    path                = var.platform.door.health_check.path
    interval            = var.platform.door.health_check.interval
    timeout             = var.platform.door.health_check.timeout
    healthy_threshold   = var.platform.door.health_check.healthy_threshold
    unhealthy_threshold = var.platform.door.health_check.unhealthy_threshold
  }
}

# One rule a pattern, by its pattern: a new path adds a rule and moves no other.
resource "aws_lb_listener_rule" "this" {
  for_each     = toset(try(var.door.paths, []))
  listener_arn = var.platform.door.listener
  condition {
    host_header {
      values = [var.platform.door.hostnames[var.door.front]]
    }
  }
  condition {
    path_pattern {
      values = [each.key]
    }
  }
  action {
    type             = "forward"
    target_group_arn = aws_lb_target_group.this[0].arn
  }
}

# What the public meets of it (config/promises.contract.json answers), counted by the load balancer: a service behind it
# has the three from the day it has a door. A front's own alarm sees all services in one number, where the failures of a
# quiet one drown. An answer the load balancer gives itself, for want of a server, is in no service's count: that is the third.
locals {
  counted = { LoadBalancer = var.platform.door.balancer, TargetGroup = one(aws_lb_target_group.this[*].arn_suffix) }
  # Ten times the failures the promise allows, in five minutes.
  failed_percent = 10 * (100 - var.platform.answers.good_percent)
  # The load balancer cannot tell a read from a write: an API is held to the longer.
  slow_ms = var.next ? var.platform.answers.page_ms : var.platform.answers.write_ms
}

module "failing" {
  source = "../alarm"
  count  = var.door == null ? 0 : 1
  name   = "${local.full_name}-failing"
  broken = "손님이 ${var.name} 에 물은 것의 ${local.failed_percent}% 넘게가 5분 동안 실패함"
  look   = "${aws_cloudwatch_log_group.this.name} 의 ERROR 줄"
  act    = "배포 뒤에 시작됐으면 앞 릴리스로 되돌림"
  told   = "slack"
  watch = {
    # One failure among a few requests is a large share and says little: a second makes it one.
    queries = merge({ value = { expression = "IF(failed >= 2, 100 * failed / requests, 0)" } }, {
      for id, metric in { failed = "HTTPCode_Target_5XX_Count", requests = "RequestCount" } :
      id => { of = { namespace = "AWS/ApplicationELB", metric = metric, dimensions = local.counted, statistic = "Sum", period = 300 } }
    })
    over    = local.failed_percent
    periods = 1
    missing = "notBreaching"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.failing[0]
  to   = module.failing[0].aws_cloudwatch_metric_alarm.this
}

# A percentile of a few requests is the slowest of them (a paper being read takes seconds), so CloudWatch leaves the state
# as it is until there are enough to say it, 200 for a 95th; until then the edge probe's walks tell of a slow service.
module "slow" {
  source = "../alarm"
  count  = var.door == null ? 0 : 1
  name   = "${local.full_name}-slow"
  broken = "손님이 ${var.name} 에 물은 것의 ${100 - var.platform.answers.fast_percent}% 넘게가 ${local.slow_ms}ms 보다 오래 기다림, 15분째"
  look   = "그 시각 DB 가 한꺼번에 하던 일과 서비스의 CPU"
  act    = "느린 물음을 찾아 고치거나 service.json 의 대수를 올림"
  told   = "slack"
  watch = {
    of = {
      namespace = "AWS/ApplicationELB", metric = "TargetResponseTime", dimensions = local.counted
      statistic = "p${var.platform.answers.fast_percent}", period = 300
    }
    over        = local.slow_ms / 1000
    periods     = 3
    missing     = "notBreaching"
    few_samples = "ignore"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.slow[0]
  to   = module.slow[0].aws_cloudwatch_metric_alarm.this
}

# The count is reported only while a server is registered, so none is no number: that breaches too. A deployment starts the
# new server before it takes the old one away, and ECS puts a dead one's successor up within the three minutes.
module "down" {
  source = "../alarm"
  count  = var.door == null ? 0 : 1
  name   = "${local.full_name}-down"
  broken = "손님이 ${var.name} 의 답을 하나도 못 받음: 산 서버가 3분째 0대"
  look   = "ECS 의 그 서비스 사건, 그다음 ${aws_cloudwatch_log_group.this.name} 의 마지막 줄"
  act    = "배포 뒤에 시작됐으면 앞 릴리스로 되돌림"
  told   = "slack"
  watch = {
    of      = { namespace = "AWS/ApplicationELB", metric = "HealthyHostCount", dimensions = local.counted, statistic = "Maximum", period = 60 }
    under   = 1
    periods = 3
    missing = "breaching"
  }
  # Made once its first server answers, or it would ring at its making.
  depends_on = [aws_ecs_service.this]
}

# What someone sent and we failed: no share is waited for, since they may never send it again. Every service's count is one
# number, which infra/aws alarms.tf watches. A Next server has no line of the shell's.
resource "aws_cloudwatch_log_metric_filter" "sent_failed" {
  count          = var.next ? 0 : 1
  name           = "${local.full_name}-sent-failed"
  log_group_name = aws_cloudwatch_log_group.this.name
  pattern        = "{ $.fields.message = \"request\" && $.fields.status >= 500 && $.fields.method != \"GET\" && $.fields.method != \"HEAD\" }"
  metric_transformation {
    namespace = "${var.platform.project}/sent"
    name      = "failed"
    value     = "1"
  }
}

# Taken as they are, not made anew: one deploy later these go.
moved {
  from = aws_cloudwatch_metric_alarm.down[0]
  to   = module.down[0].aws_cloudwatch_metric_alarm.this
}

resource "aws_ecs_task_definition" "this" {
  family                   = local.full_name
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = var.service.size.cpu
  memory                   = var.service.size.memory
  execution_role_arn       = aws_iam_role.execution.arn
  task_role_arn            = aws_iam_role.task.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  dynamic "volume" {
    for_each = var.beside[*]
    content {
      name = volume.value.volume
    }
  }
  container_definitions = jsonencode(concat(local.beside, [
    merge({
      name             = local.container
      image            = var.image
      essential        = true
      command          = lookup(var.service, "command", null)
      environment      = [for name, value in local.environment : { name = name, value = value }]
      secrets          = [for name, from in local.secrets : { name = name, valueFrom = from }]
      healthCheck      = merge(var.platform.health_check, { command = var.health, startPeriod = local.starts_within })
      stopTimeout      = var.platform.door.drain_seconds
      logConfiguration = local.logs
    }, [for beside in var.beside[*] : { dependsOn = [beside.after], mountPoints = [beside.mount] }]...),
    {
      name        = "cloudflared"
      image       = var.tunnel.image
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = var.platform.tunnel_variables
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = var.tunnel.token }]
      dependsOn   = [{ containerName = local.container, condition = "HEALTHY" }]
      # Healthy only while the tunnel holds a connection to the edge.
      healthCheck      = merge(var.platform.health_check, { command = ["CMD", "/usr/local/bin/cloudflared", "tunnel", "--metrics", var.platform.tunnel_metrics, "ready"], startPeriod = 30 })
      logConfiguration = local.logs
    },
  ]))
}

resource "aws_ecs_service" "this" {
  name             = local.full_name
  cluster          = var.platform.cluster
  task_definition  = aws_ecs_task_definition.this.arn
  desired_count    = var.service.scaling.min_tasks
  launch_type      = "FARGATE"
  platform_version = "LATEST"
  propagate_tags   = "SERVICE"
  # A new task may start beside the old: a service of this shape keeps nothing of its own.
  deployment_minimum_healthy_percent = 100
  deployment_maximum_percent         = 200
  deployment_circuit_breaker {
    enable   = var.platform.circuit_breaker.enable
    rollback = var.platform.circuit_breaker.rollback
  }
  network_configuration {
    subnets          = var.platform.subnets
    security_groups  = [var.platform.tasks_group, aws_security_group.this.id]
    assign_public_ip = false
  }
  dynamic "service_registries" {
    for_each = var.registry[*]
    content {
      registry_arn = service_registries.value
    }
  }
  dynamic "load_balancer" {
    for_each = aws_lb_target_group.this
    content {
      target_group_arn = load_balancer.value.arn
      container_name   = local.container
      container_port   = var.service.port
    }
  }
  health_check_grace_period_seconds = var.door == null ? null : local.starts_within + var.platform.health_check.interval * var.platform.health_check.retries
  wait_for_steady_state             = true
  force_new_deployment              = var.restart_on != null ? true : null
  triggers                          = var.restart_on
  # ECS refuses a target group no rule of a load balancer names.
  depends_on = [aws_iam_role_policy.execution, aws_iam_role_policy.task, aws_lb_listener_rule.this, var.after]
  # Application Auto Scaling owns the count (autoscaling.tf).
  lifecycle {
    ignore_changes = [desired_count]
  }
}

output "service" {
  value = aws_ecs_service.this
}

output "role" {
  description = "The program's own."
  value       = { id = aws_iam_role.task.id, arn = aws_iam_role.task.arn }
}

output "execution_role" {
  description = "What injects its secrets."
  value       = { name = aws_iam_role.execution.name, arn = aws_iam_role.execution.arn }
}

output "security_group" {
  value = aws_security_group.this.id
}

output "log_group" {
  value = aws_cloudwatch_log_group.this.name
}
