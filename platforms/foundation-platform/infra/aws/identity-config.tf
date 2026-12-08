# Zitadel's configuration (owner D2, 2026-12-08: the Terraform zitadel provider): infra/identity-zitadel, applied by a
# one-off task in the VPC after the identity service runs, every time the configuration or its inputs change (each
# change is a new revision of the task's definition, which carries them).
#
# Its first container writes the configuration and its lock file from its environment, applies it with the setup
# task's admin token and keeps the output `results`; the second stores that in `identity.secrets.results` (the
# project id identity-api checks as its audience, the consoles' clients, the provisioner's bindings). The state is in
# the database `identity.zitadel.config_database` on the platform instance (the bootstrap task makes it and its login),
# encrypted with the passphrase of `identity.secrets.config` (infra/identity-zitadel/main.tf says why there).
#
# Zitadel's management API is reached on the identity task's private name (Cloud Map), port zitadel_port, from this
# task's own security group only.

locals {
  identity_config_directory = "${path.module}/../identity-zitadel"
  identity_config_name      = "${local.identity_service.discovery_name}.${aws_service_discovery_private_dns_namespace.platform.name}"
}

resource "aws_secretsmanager_secret" "identity_config" {
  name        = local.identity.secrets.config
  description = "The Zitadel configuration's state passphrase and the password of its state database's login (${local.zitadel.config_username})."
}

ephemeral "aws_secretsmanager_random_password" "identity_config" {
  for_each            = toset(["state_passphrase", "database"])
  password_length     = 40
  exclude_punctuation = true
}

# Version 1 for good: a new passphrase cannot read the state the old one wrote.
resource "aws_secretsmanager_secret_version" "identity_config" {
  secret_id = aws_secretsmanager_secret.identity_config.id
  secret_string_wo = jsonencode({
    for key in ["state_passphrase", "database"] : key => ephemeral.aws_secretsmanager_random_password.identity_config[key].random_password
  })
  secret_string_wo_version = 1
}

resource "aws_secretsmanager_secret" "identity_results" {
  name        = local.identity.secrets.results
  description = "The Zitadel configuration's results (project_id, consoles' clients, the workload principals' bindings), written by the identity config task."
}

resource "aws_service_discovery_service" "identity" {
  name = local.identity_service.discovery_name
  dns_config {
    namespace_id   = aws_service_discovery_private_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = 10
    }
  }
}

resource "aws_security_group" "identity" {
  name        = "perfectory-platform-identity"
  description = "The identity task: Zitadel's port from the identity config task only; out to Cloudflare's tunnel edge"
  vpc_id      = aws_vpc.platform.id
}

# cloudflared's connections to Cloudflare's edge (region1/region2.v2.argotunnel.com) are on port 7844, QUIC (UDP) first
# and HTTP/2 (TCP) after (https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnel/tunnel-with-firewall/);
# the tasks' group lets out 443 only, so the first identity task's tunnel never connected (precheck "Allow outbound
# TCP on port 7844", 2026-12-08). The edge's addresses are Cloudflare's to change, so the port is the bound.
resource "aws_vpc_security_group_egress_rule" "identity_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.identity.id
  ip_protocol       = each.key
  from_port         = 7844
  to_port           = 7844
  cidr_ipv4         = "0.0.0.0/0"
}

resource "aws_security_group" "identity_config" {
  name        = "perfectory-platform-identity-config"
  description = "The identity config task: to Zitadel's port"
  vpc_id      = aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "identity_from_config" {
  security_group_id            = aws_security_group.identity.id
  ip_protocol                  = "tcp"
  from_port                    = local.identity_service.zitadel_port
  to_port                      = local.identity_service.zitadel_port
  referenced_security_group_id = aws_security_group.identity_config.id
}

resource "aws_vpc_security_group_egress_rule" "identity_config_to_zitadel" {
  security_group_id            = aws_security_group.identity_config.id
  ip_protocol                  = "tcp"
  from_port                    = local.identity_service.zitadel_port
  to_port                      = local.identity_service.zitadel_port
  referenced_security_group_id = aws_security_group.identity.id
}

resource "aws_iam_role" "identity_config" {
  count                = local.identity_runs ? 1 : 0
  name                 = "perfectory-platform-identity-config"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary
}

data "aws_iam_policy_document" "identity_config" {
  statement {
    sid       = "StoreTheResults"
    actions   = ["secretsmanager:PutSecretValue"]
    resources = [aws_secretsmanager_secret.identity_results.arn]
  }
}

resource "aws_iam_role_policy" "identity_config" {
  count  = local.identity_runs ? 1 : 0
  name   = "identity-config"
  role   = aws_iam_role.identity_config[0].id
  policy = data.aws_iam_policy_document.identity_config.json
}

resource "aws_ecs_task_definition" "identity_config" {
  count                    = local.identity_runs ? 1 : 0
  family                   = "perfectory-platform-identity-config"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.size.cpu
  memory                   = local.identity_service.size.memory
  execution_role_arn       = aws_iam_role.identity_execution["config"].arn
  task_role_arn            = aws_iam_role.identity_config[0].arn
  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }
  volume {
    name = "results"
  }
  container_definitions = jsonencode([
    {
      name       = "apply"
      image      = local.identity_images.opentofu
      essential  = false
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" ", [
        "set -eu; mkdir -p /work; cd /work;",
        "printenv CONFIG_MAIN > main.tf; printenv CONFIG_LOCK > .terraform.lock.hcl;",
        "export PG_CONN_STR=\"postgres://$DATABASE_USER:$DATABASE_PASSWORD@$DATABASE_HOST:$DATABASE_PORT/$DATABASE_NAME?sslmode=require\";",
        "tofu init -input=false -no-color -lockfile=readonly;",
        "tofu apply -input=false -no-color -auto-approve;",
        "tofu output -json results > /results/results.json",
      ])]
      environment = [
        { name = "CONFIG_MAIN", value = file("${local.identity_config_directory}/main.tf") },
        { name = "CONFIG_LOCK", value = file("${local.identity_config_directory}/.terraform.lock.hcl") },
        { name = "DATABASE_HOST", value = aws_db_instance.platform.address },
        { name = "DATABASE_PORT", value = tostring(aws_db_instance.platform.port) },
        { name = "DATABASE_NAME", value = local.zitadel.config_database },
        { name = "DATABASE_USER", value = local.zitadel.config_username },
        { name = "TF_VAR_zitadel_host", value = local.identity_config_name },
        { name = "TF_VAR_zitadel_port", value = tostring(local.identity_service.zitadel_port) },
        { name = "TF_VAR_issuer_host", value = local.identity_issuer.host },
        { name = "TF_VAR_org_name", value = local.zitadel.org },
        { name = "TF_VAR_project_name", value = local.zitadel.project },
        { name = "TF_VAR_console_applications", value = file("${local.identity_platform}/config/staff-console-applications.v1.json") },
        { name = "TF_VAR_login_policy", value = file("${local.identity_platform}/config/staff-login-policy.v1.json") },
        { name = "TF_VAR_principal_policy", value = file("${local.identity_platform}/config/workload-principal-policy.v1.json") },
        { name = "TF_VAR_principal_kind_action", value = file("${local.identity_platform}/infra/zitadel/actions/principal-kind.js") },
      ]
      secrets = [
        { name = "TF_VAR_admin_token", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" },
        { name = "TF_VAR_state_passphrase", valueFrom = "${aws_secretsmanager_secret.identity_config.arn}:state_passphrase::" },
        { name = "DATABASE_PASSWORD", valueFrom = "${aws_secretsmanager_secret.identity_config.arn}:database::" },
      ]
      mountPoints      = [{ sourceVolume = "results", containerPath = "/results" }]
      logConfiguration = local.identity_logs
    },
    {
      # The value never reaches a log or a command line.
      name       = "store"
      image      = local.identity_images.aws_cli
      essential  = true
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" ", [
        "set -eu; test -s /results/results.json;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$RESULTS_SECRET\" --secret-string file:///results/results.json --query VersionId --output text > /dev/null;",
        "rm -f /results/results.json; echo 'identity config: stored the results'",
      ])]
      environment = [
        { name = "REGION", value = local.contract.region },
        { name = "RESULTS_SECRET", value = aws_secretsmanager_secret.identity_results.arn },
      ]
      dependsOn        = [{ containerName = "apply", condition = "SUCCESS" }]
      mountPoints      = [{ sourceVolume = "results", containerPath = "/results" }]
      logConfiguration = local.identity_logs
    },
  ])
  depends_on = [aws_secretsmanager_secret_version.identity_config]
}

resource "terraform_data" "identity_config" {
  count = local.identity_runs ? 1 : 0
  triggers_replace = {
    definition = aws_ecs_task_definition.identity_config[0].revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/pre-deploy.sh"
    environment = merge(local.identity_run_environment, {
      SECURITY_GROUP  = "${aws_security_group.tasks.id},${aws_security_group.identity_config.id}"
      TASK_DEFINITION = "${aws_ecs_task_definition.identity_config[0].family}:${aws_ecs_task_definition.identity_config[0].revision}"
    })
  }
  depends_on = [aws_ecs_service.identity, aws_iam_role_policy.identity_config, aws_iam_role_policy.identity_execution]
}
