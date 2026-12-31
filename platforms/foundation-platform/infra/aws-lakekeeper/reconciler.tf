# The reconciler (P8, A4, A6): the publisher's reconcile-lakehouse-catalog, run as the
# operator, makes what the contract declares and checks that nothing else is there: it bootstraps Lakekeeper once,
# makes the warehouse (handing it the R2 credential, warehouse.tf), the namespaces, the declared tables (from their
# table contracts) and the lanes' grants, and fails (prod) or reports (dev, where probes make tables of their own)
# on drift. Lakekeeper's /management/v1 is called from here and nowhere else of the lanes.
#
# It is the release's own code-location image by digest (var.code_location_image), so it exists only when an apply
# gives one; the apply then runs it once per new definition, the way the migrations run, and a failed run fails the
# apply. It injects the warehouse credential, so until the owner puts that value the task cannot start: prod gets
# its image only after the owner's paste.
#
# It runs the current release's image, whatever the canary's inputs: the declaration it checks is the current release's,
# and so must be the table contracts and naming registry it resolves that declaration against, which are compiled into
# the image (W129, 2026-12-04: an image held back to the last canary-input change refused #2021's new contract name
# gold.industrial_complex_profile, and every apply failed). Only the upgrade canary, the expensive part, runs when its
# own inputs change (canary-inputs.tf, aws-apply).
locals {
  release_image = var.code_location_image
  reconciler    = local.env.reconciler
  # What the catalog holds: prod's is generated from the pipeline graph (scripts/catalog/declared_definitions.py),
  # never a hand list; dev's contract declares its own (none: its probes make theirs).
  # (One text either way, so both arms have one type: the generated file, or the contract's own lists.)
  declared = jsondecode(try(
    file("${path.module}/../../${local.reconciler.declaration}"),
    jsonencode({ tables = local.reconciler.tables, lanes = local.reconciler.lanes }),
  ))
  # Lakekeeper names an OIDC principal oidc~<subject>, and a Cognito machine token's subject is its client id.
  user_id = { for name, client in aws_cognito_user_pool_client.principal : name => "oidc~${client.id}" }
  # A role is the subject of its own token: its ARN (identity.tf roles).
  role_ids = { for name, roles in local.roles : name => [for role in roles : "aws~${role}"] }
  # What each principal may do, the same as its client and as each of its roles.
  grants = merge(
    local.declared.lanes,
    # The maintenance principal writes every declared table: compaction, expiry and orphan removal are commits and
    # deletes in the table's own location.
    { for name in keys(local.maintenance_principals) : name => { write = local.declared.tables } },
    # The masked-lot training reads every table its export pins and writes none.
    { for name in keys(local.matching_principals) : name => { select = local.declared.tables } },
    # A reader selects every declared table and writes none (identity.tf readers).
    { for name in keys(local.readers) : name => { select = local.declared.tables } },
  )
  reconciler_declaration = {
    warehouse = local.env.warehouse
    tables    = local.declared.tables
    lanes     = merge([for name, grants in local.grants : { for id in concat([local.user_id[name]], local.role_ids[name]) : id => grants }]...)
    operator  = local.user_id[local.operator]
    # Its task's role, by which it does not enter yet: an operator beside its client.
    other_operator = one(local.role_ids[local.operator])
    drift          = local.reconciler.drift
    # {table: id}: a declared table not made under its id is made again, empty, for its lane to load;
    # dev declares none.
    rebuild = try(local.reconciler.rebuild, {})
    # {table: {old: new}}: the columns it renames, their field ids kept.
    renamed = try(local.reconciler.renamed, {})
    # The namespaces whose declared tables Lakekeeper protects from a drop (W142b).
    protected_namespaces = try(local.reconciler.protected_namespaces, [])
    # The tables no longer declared that it drops with their files.
    retired = try(local.reconciler.retired, [])
  }
}

resource "aws_security_group" "reconciler" {
  name        = "${local.name}-reconciler"
  description = "${local.env.title} reconciler: no inbound"
  vpc_id      = data.aws_vpc.platform.id
}

# Out: the token endpoint and image pulls over TLS, the catalog's port.
resource "aws_vpc_security_group_egress_rule" "reconciler" {
  for_each = {
    https   = { port = 443, cidr = "0.0.0.0/0", group = null }
    catalog = { port = local.catalog.port, cidr = null, group = aws_security_group.catalog.id }
  }
  security_group_id            = aws_security_group.reconciler.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  cidr_ipv4                    = each.value.cidr
  referenced_security_group_id = each.value.group
}

resource "aws_iam_role" "reconciler_execution" {
  name                 = "${local.name}-reconciler-execution"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "reconciler_execution" {
  statement {
    sid       = "WriteItsLogs"
    actions   = ["logs:CreateLogStream", "logs:PutLogEvents"]
    resources = ["${aws_cloudwatch_log_group.lakekeeper.arn}:log-stream:reconciler/*"]
  }
  statement {
    sid       = "InjectTheWarehouseCredential"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [aws_secretsmanager_secret.r2_warehouse_credential.arn]
  }
  # The operator's client; the key's policy lets this role decrypt the operator's secret alone (parameters.tf).
  statement {
    sid       = "InjectTheOperator"
    actions   = ["ssm:GetParameters"]
    resources = [aws_ssm_parameter.client_id[local.operator].arn, aws_ssm_parameter.client_secret[local.operator].arn]
  }
}

resource "aws_iam_role_policy" "reconciler_execution" {
  name   = "reconciler"
  role   = aws_iam_role.reconciler_execution.id
  policy = data.aws_iam_policy_document.reconciler_execution.json
}

# The task's own role: a token for this catalog, and nothing more.
resource "aws_iam_role" "reconciler" {
  name                 = "${local.name}-reconciler"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "reconciler" {
  statement {
    sid       = "AskForItsOwnTokenForTheCatalog"
    actions   = ["sts:GetWebIdentityToken"]
    resources = ["*"]
    condition {
      test     = "ForAllValues:StringEquals"
      variable = "sts:IdentityTokenAudience"
      values   = [local.name]
    }
    condition {
      test     = "Null"
      variable = "sts:IdentityTokenAudience"
      values   = ["false"]
    }
  }
}

resource "aws_iam_role_policy" "reconciler" {
  name   = "catalog"
  role   = aws_iam_role.reconciler.id
  policy = data.aws_iam_policy_document.reconciler.json
}

# The publisher's own posture on AWS: its code-location runs keep a writable root file system (infra/aws).
resource "aws_ecs_task_definition" "reconciler" {
  family                   = "${local.name}-reconciler"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.platform.ecs.one_off_task_size.cpu
  memory                   = local.platform.ecs.one_off_task_size.memory
  execution_role_arn       = aws_iam_role.reconciler_execution.arn
  task_role_arn            = aws_iam_role.reconciler.arn
  runtime_platform {
    cpu_architecture        = "ARM64"
    operating_system_family = "LINUX"
  }
  container_definitions = jsonencode([{
    name       = "reconciler"
    image      = local.release_image
    essential  = true
    entryPoint = ["/opt/foundation-platform/release/foundation-outbox-publisher"]
    command    = ["reconcile-lakehouse-catalog"]
    environment = [for key, value in {
      LAKEHOUSE_RECONCILE_CATALOG_URL = local.catalog_url
      LAKEHOUSE_RECONCILE_TOKEN_URI   = local.token_url
      LAKEHOUSE_RECONCILE_SCOPE       = local.catalog_scope
      # Gzipped: the JSON alone outgrew ECS's 64 KiB container definition (2026-12-17, 79 004 bytes).
      LAKEHOUSE_RECONCILE_DECLARATION = base64gzip(jsonencode(local.reconciler_declaration))
    } : { name = key, value = value }]
    secrets = [
      { name = "LAKEHOUSE_RECONCILE_CLIENT_ID", valueFrom = aws_ssm_parameter.client_id[local.operator].arn },
      { name = "LAKEHOUSE_RECONCILE_CLIENT_SECRET", valueFrom = aws_ssm_parameter.client_secret[local.operator].arn },
      { name = "LAKEHOUSE_RECONCILE_R2_CREDENTIAL", valueFrom = aws_secretsmanager_secret.r2_warehouse_credential.arn },
    ]
    readonlyRootFilesystem = false
    logConfiguration       = local.logs["reconciler"]
  }])
  # Its roles may do what they do before a task of it runs (the reconcile run in the same apply).
  depends_on = [aws_iam_role_policy.reconciler_execution, aws_iam_role_policy.reconciler]
  lifecycle {
    enabled = var.code_location_image != null
  }
}

# Runs when its definition changes: a new image, or a new declaration; and on every dispatched apply (rebuild_request is
# its run id). A failed run (drift in
# fail mode, a refused call) fails the apply and stays tainted, so the next apply runs it again.
resource "terraform_data" "reconcile" {
  triggers_replace = {
    definition = aws_ecs_task_definition.reconciler.revision
    rebuild    = var.rebuild_request
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = local.one_off_script
    environment = {
      REGION          = local.region
      CLUSTER         = aws_ecs_cluster.lakekeeper.name
      SUBNETS         = join(",", local.egress_subnets)
      SECURITY_GROUP  = aws_security_group.reconciler.id
      TASK_DEFINITION = "${aws_ecs_task_definition.reconciler.family}:${aws_ecs_task_definition.reconciler.revision}"
      WAIT_MINUTES    = "15"
    }
  }
  depends_on = [aws_ecs_service.catalog, aws_vpc_security_group_egress_rule.reconciler, aws_vpc_security_group_ingress_rule.catalog]
  lifecycle {
    enabled = var.code_location_image != null
  }
}
