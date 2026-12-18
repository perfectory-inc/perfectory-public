# The Basin table each by-PNU bake lane still serves (root ADR-0564 §6-5, 2026-12-10 addendum; coordinator option B,
# W129): probes/basin.py resolves each one's location through Basin's catalog, with the token only this stack's tasks
# hold, and writes them to one SSM parameter. The credential vendor (infra/aws/collect.tf) reads that parameter alone
# and mints a bake lane read-only on its own served table's prefix: no bake lane holds Basin's token, and none reads
# another lane's table.
#
# It runs as the acceptance task does: the release's own image, under the reconciler's execution role (the one role
# that reads the warehouse credential, warehouse.tf), so it adds no reader to that secret. Its task role may write
# the parameter and nothing else. It runs when its definition changes (the lanes or the code): Basin is frozen, so a
# served table's location cannot move. Everything here goes with Basin at A9 (root ADR-0624): while the naming
# contract's r2_data_catalog area is not live or retiring, orchestration/tests/test_basin_served_reads.py fails on it.

locals {
  basin_on     = contains(["live", "retiring"], try(jsondecode(file("${path.module}/../../config/naming.contract.json")).areas.r2_data_catalog.status, "retired"))
  basin_served = local.acceptance && local.basin_on
  # The parameter the vendor reads (infra/aws/collect.tf names it from the catalog's name the same way).
  basin_parameter = "${local.parameter_path}/basin/served_tables"
  # Every by-PNU bake lane by its job id: its served state (the manifest in its by-pnu folder: a kind lane's folder
  # holds it, the gateway contract's by_pnu_lanes rule; a lane with a gateway block of its own writes that folder
  # itself) and the table it bakes now (the lane index's).
  basin_lane_tables = { for lane in jsondecode(file("${path.module}/../../config/by-pnu-lane-index.v1.json")).lanes : lane.lane => lane.gold_tables[0] }
  basin_prefixes = jsondecode(file("${path.module}/../../config/collect-lane-prefixes.v1.json")).lanes
  basin_lanes = { for id, lane in local.platform.collect.lanes : id => {
    manifest = coalesce(one([for prefix in local.basin_prefixes[id].write_prefixes : "${prefix}manifest.json" if endswith(prefix, "/by-pnu/")]), "${local.basin_prefixes[id].write_prefixes[0]}by-pnu/manifest.json")
    table    = local.basin_lane_tables[lane.environment.LANE]
  } if lane.command == "run-by-pnu-bake" }
}

resource "aws_ssm_parameter" "basin_served_tables" {
  name        = local.basin_parameter
  description = "The Basin table each by-PNU bake lane still serves, by lane (probes/basin.py writes it; root ADR-0564 §6-5)."
  type        = "String"
  tier        = "Intelligent-Tiering"
  value       = "{}"
  # The resolver writes the value; the apply makes the parameter only.
  lifecycle {
    enabled        = local.basin_served
    ignore_changes = [value, tier]
  }
}

data "aws_iam_policy_document" "basin_logs" {
  statement {
    sid       = "WriteTheResolversLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.lakekeeper.arn}:log-stream:probe/basin/*"]
  }
  lifecycle {
    enabled = local.basin_served
  }
}

resource "aws_iam_role_policy" "basin_logs" {
  name   = "basin-logs"
  role   = aws_iam_role.reconciler_execution.id
  policy = data.aws_iam_policy_document.basin_logs.json
  lifecycle {
    enabled = local.basin_served
  }
}

resource "aws_iam_role" "basin" {
  name                 = "${local.name}-basin"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
  lifecycle {
    enabled = local.basin_served
  }
}

data "aws_iam_policy_document" "basin" {
  statement {
    sid       = "WriteTheServedTables"
    actions   = ["ssm:PutParameter"]
    resources = [aws_ssm_parameter.basin_served_tables.arn]
  }
  lifecycle {
    enabled = local.basin_served
  }
}

resource "aws_iam_role_policy" "basin" {
  name   = "basin"
  role   = aws_iam_role.basin.id
  policy = data.aws_iam_policy_document.basin.json
  lifecycle {
    enabled = local.basin_served
  }
}

resource "aws_ecs_task_definition" "basin" {
  family                   = "${local.name}-probe-basin"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.platform.ecs.one_off_task_size.cpu
  memory                   = local.platform.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.reconciler_execution.arn
  task_role_arn            = aws_iam_role.basin.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name       = "basin"
    image      = local.release_image
    essential  = true
    entryPoint = ["python", "-I", "-c", local.probe_program["basin.py"]]
    command    = ["served-tables"]
    environment = [for key, value in merge(local.probe_environment, {
      PRINCIPAL       = local.operator
      BASIN_LANES     = jsonencode(local.basin_lanes)
      BASIN_PARAMETER = local.basin_parameter
      REGION          = local.region
    }) : { name = key, value = value }]
    secrets = [
      { name = "R2_CREDENTIAL", valueFrom = aws_secretsmanager_secret.r2_warehouse_credential.arn },
    ]
    readonlyRootFilesystem = true
    logConfiguration       = local.logs["probe"]
  }])
  depends_on = [aws_iam_role_policy.reconciler_execution, aws_iam_role_policy.basin_logs]
  lifecycle {
    enabled = local.basin_served
  }
}

resource "terraform_data" "basin" {
  triggers_replace = {
    definition = aws_ecs_task_definition.basin.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = local.one_off_script
    environment = {
      REGION          = local.region
      CLUSTER         = aws_ecs_cluster.lakekeeper.name
      SUBNETS         = join(",", local.egress_subnets)
      SECURITY_GROUP  = aws_security_group.probe.id
      TASK_DEFINITION = "${aws_ecs_task_definition.basin.family}:${aws_ecs_task_definition.basin.revision}"
      WAIT_MINUTES    = "10"
    }
  }
  depends_on = [aws_iam_role_policy.basin, aws_vpc_security_group_egress_rule.probe]
  lifecycle {
    enabled = local.basin_served
  }
}
