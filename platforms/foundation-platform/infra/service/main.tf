# One always-on service of ours: its log group, its two roles, its security group, its task (the program and the tunnel
# to it), its ECS service and its door on the load balancer. What differs from one service to the next is its folder's service.json; what only the stack
# knows (a secret's ARN, a queue's URL) its caller passes. Every name is the folder's.
#
# A change here is a change of every service made of it: read in the plan how many tasks would start again.

variable "name" {
  type = string
}

variable "service" {
  description = "Its service.json."
  type = object({
    command  = list(string)
    port     = number
    size     = object({ cpu = number, memory = number })
    scaling  = object({ min_tasks = number })
    database = object({ connections = number })
  })
}

variable "group_description" {
  description = "Of its security group, which AWS makes anew when this changes."
  type        = string
}

variable "image" {
  type = string
}

variable "health" {
  description = "The program's health check command."
  type        = list(string)
}

variable "database" {
  description = "Its login's URL, without a password, and where the password is."
  type        = object({ url = string, password = string })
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
  description = "What the program itself may do, as a policy document."
  type        = string
}

variable "tunnel" {
  description = "The connector's image and where its token is, for a service Cloudflare still reaches by a tunnel."
  type        = object({ image = string, token = string })
  default     = null
}

variable "door" {
  description = "Where the public reaches it: the front whose load balancer it stands behind and its path patterns there (../doors), null for a service that has none."
  type        = object({ front = string, paths = list(string) })
  default     = null
}

variable "registry" {
  description = "Its private name's Cloud Map service."
  type        = string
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
    door = object({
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
  full_name = "${var.platform.project}-${var.name}"
  prefix    = "FOUNDATION_PLATFORM_${upper(replace(var.name, "-", "_"))}_"
  # A failed health check of a new task counts after this, and it is given up only when its retries fail too: the load
  # balancer waits for it as long.
  starts_within = 15
  environment = merge(
    var.environment,
    var.door == null ? {} : var.platform.door.variables,
    { for called, url in var.calls : "${local.prefix}${upper(replace(called, "-", "_"))}_URL" => url },
    {
      "${local.prefix}LISTEN"             = "0.0.0.0:${var.service.port}"
      "${local.prefix}DATABASE_URL"       = var.database.url
      "${local.prefix}DB_MAX_CONNECTIONS" = tostring(var.service.database.connections)
    },
  )
  # The password reaches sqlx as PGPASSWORD: the URL names none.
  secrets = merge(var.secrets, { PGPASSWORD = var.database.password })
  # A secret's ARN is seven parts, and what follows them names a key inside it.
  injected = distinct([for from in concat(values(local.secrets), var.tunnel == null ? [] : [var.tunnel.token]) : join(":", slice(split(":", from), 0, 7)) if startswith(from, "arn:aws:secretsmanager:")])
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
  name   = var.name
  role   = aws_iam_role.task.id
  policy = var.policy
}

# In, its callers' (internal-apis.tf) and the load balancer's alone; out, the tunnel's port. The tasks' group gives it HTTPS out, the catalog's
# port and the database's.
resource "aws_security_group" "this" {
  name        = local.full_name
  description = var.group_description
  vpc_id      = var.platform.vpc
}

resource "aws_vpc_security_group_egress_rule" "tunnel" {
  for_each          = toset(var.tunnel == null ? [] : ["tcp", "udp"])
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
  container_definitions = jsonencode(concat([
    {
      name             = "api"
      image            = var.image
      essential        = true
      command          = var.service.command
      environment      = [for name, value in local.environment : { name = name, value = value }]
      secrets          = [for name, from in local.secrets : { name = name, valueFrom = from }]
      healthCheck      = merge(var.platform.health_check, { command = var.health, startPeriod = local.starts_within })
      stopTimeout      = var.platform.door.drain_seconds
      logConfiguration = local.logs
    },
    ], var.tunnel == null ? [] : [
    {
      name        = "cloudflared"
      image       = var.tunnel.image
      essential   = true
      command     = ["tunnel", "--no-autoupdate", "run"]
      environment = var.platform.tunnel_variables
      secrets     = [{ name = "TUNNEL_TOKEN", valueFrom = var.tunnel.token }]
      dependsOn   = [{ containerName = "api", condition = "HEALTHY" }]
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
  service_registries {
    registry_arn = var.registry
  }
  dynamic "load_balancer" {
    for_each = aws_lb_target_group.this
    content {
      target_group_arn = load_balancer.value.arn
      container_name   = "api"
      container_port   = var.service.port
    }
  }
  health_check_grace_period_seconds = var.door == null ? null : local.starts_within + var.platform.health_check.interval * var.platform.health_check.retries
  wait_for_steady_state             = true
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

output "security_group" {
  value = aws_security_group.this.id
}

output "log_group" {
  value = aws_cloudwatch_log_group.this.name
}
