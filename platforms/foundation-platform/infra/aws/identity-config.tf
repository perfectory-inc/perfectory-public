# Zitadel's configuration (owner D2, 2026-12-08: the Terraform zitadel provider): infra/identity-zitadel, applied by a
# one-off task after the setup task and before the identity service, every time the configuration or its inputs change
# (each change is a new revision of the task's definition, which carries them).
#
# The task runs its own Zitadel (`zitadel start` on the same database and master key as the service: Zitadel's
# processes share their database) and reaches its management API on localhost; nothing else in the VPC reaches
# Zitadel's port. Once Zitadel is healthy the second container, the release's identity-config image (the module and its
# lock file in it, infra/identity-zitadel/Dockerfile), checks both against the digests its environment names, applies
# the module with the setup task's admin token and keeps the output `results`; the third stores that in
# `identity.secrets.results` (the project id identity-api checks as its audience, the consoles' clients, the
# provisioner's bindings) and ends the task: its Zitadel is stopped and exits 0 (`server shutdown gracefully`, measured
# 2026-12-09 on v4.21.0). The service starts after it, so it reads results that exist. The state is in the database
# `identity.zitadel.config_database` on the platform instance (the bootstrap task makes it and its login), encrypted
# with the passphrase of `identity.secrets.config` (infra/identity-zitadel/main.tf says why there).

locals {
  identity_config_directory = "${path.module}/../identity-zitadel"
  # Everything the configuration is made from (the apply container's environment). Its digest is what the services
  # that read the results redeploy on: known when the plan is made, where the config run's id is not (a replaced
  # terraform_data's id is planned as the old one by the ECS service's triggers, and the apply then fails with
  # "Provider produced inconsistent final plan", aws-apply 48452889641, 2026-12-10).
  identity_config_inputs = [
    # The module and its lock file are in the image (a definition is at most 64 KiB, and main.tf alone was 40 KB:
    # aws-apply 50726499453, 2026-12-21); their digests are here, so a change to either is a new configuration and the
    # apply refuses an image that holds other bytes. Not the image's digest: a rebuild of the same files changes nothing.
    { name = "CONFIG_MAIN_SHA256", value = filesha256("${local.identity_config_directory}/main.tf") },
    { name = "CONFIG_LOCK_SHA256", value = filesha256("${local.identity_config_directory}/.terraform.lock.hcl") },
    { name = "DATABASE_HOST", value = data.aws_db_instance.platform.address },
    { name = "DATABASE_PORT", value = tostring(data.aws_db_instance.platform.port) },
    { name = "DATABASE_NAME", value = local.zitadel.config_database },
    { name = "DATABASE_USER", value = local.zitadel.config_username },
    { name = "TF_VAR_zitadel_host", value = "localhost" },
    { name = "TF_VAR_zitadel_port", value = tostring(local.identity_service.zitadel_port) },
    { name = "TF_VAR_issuer_host", value = local.identity_issuer.host },
    { name = "TF_VAR_org_name", value = local.zitadel.org },
    { name = "TF_VAR_project_name", value = local.zitadel.project },
    { name = "TF_VAR_owner_username", value = local.zitadel.owner_username },
    { name = "TF_VAR_console_applications", value = file("${local.identity_platform}/config/staff-console-applications.v1.json") },
    { name = "TF_VAR_member_applications", value = file("${local.identity_platform}/config/member-applications.v1.json") },
    { name = "TF_VAR_login_policy", value = file("${local.identity_platform}/config/staff-login-policy.v1.json") },
    { name = "TF_VAR_staff_grants", value = file("${local.identity_platform}/config/staff-grants.v1.json") },
    { name = "TF_VAR_principal_policy", value = file("${local.identity_platform}/config/workload-principal-policy.v1.json") },
    { name = "TF_VAR_member_import", value = tostring(local.contract.member_import.active) },
    { name = "TF_VAR_member_link", value = jsonencode({ username = local.zitadel.member_link_username }) },
    # A new period is a new configuration, which makes the new tokens; the services that hold one redeploy on it.
    { name = "TF_VAR_tokens", value = jsonencode({ period = local.identity_token_period, months = local.zitadel.token_months }) },
    { name = "TF_VAR_administrators", value = jsonencode({ org = local.zitadel.admin_org, configuration = local.zitadel.configuration_username, login_pages = local.zitadel.login_pages_username, setup_users = local.zitadel.setup_users_gone ? { admin = local.zitadel.machine_username, login = local.zitadel.login_client_username } : {} }) },
    { name = "TF_VAR_principal_kind_action", value = file("${local.identity_platform}/infra/zitadel/actions/principal-kind.js") },
    { name = "TF_VAR_access", value = jsonencode(local.contract.staff.access) },
    { name = "TF_VAR_smtp", value = jsonencode(local.contract.identity.smtp) },
    { name = "TF_VAR_load_test", value = jsonencode(local.contract.identity.load_test) },
    { name = "TF_VAR_member_org_name", value = local.zitadel.member_org },
    { name = "TF_VAR_member_project_name", value = local.zitadel.member_project },
    { name = "TF_VAR_audiences", value = jsonencode(local.identity.audiences) },
    { name = "TF_VAR_member_login_policy", value = file("${local.identity_platform}/config/member-login-policy.v1.json") },
    { name = "TF_VAR_recoveries", value = jsonencode(local.contract.identity.recoveries) },
    { name = "TF_VAR_sign_outs", value = jsonencode(local.contract.identity.sign_outs) },
    { name = "TF_VAR_synthetic_members", value = jsonencode(local.contract.identity.synthetic_members) },
  ]
  # The SMTP credentials the fixed layer keeps (infra/aws-ci-root smtp.tf), by name: this stack never makes or reads it.
  identity_smtp_secret   = "arn:aws:secretsmanager:${local.contract.region}:${local.contract.account.id}:secret:${local.contract.identity.smtp.secret}"
  identity_configuration = sha256(jsonencode(local.identity_config_inputs))
  # How many times token_months have passed since year 0: the daily apply (aws-apply.yml) meets each new one. A leaked
  # token goes after two raises of token_early, a deployment each: the first replaces it, the second deletes it.
  identity_token_period = floor((tonumber(formatdate("YYYY", plantimestamp())) * 12 + tonumber(formatdate("M", plantimestamp())) - 1) / local.zitadel.token_months) + local.zitadel.token_early
}

# The members' social providers' clients (contract identity.member_login): the owner's, put as <provider>_client_id and
# <provider>_client_secret. This stack writes the first, empty version alone, so the task starts and makes no provider
# until a client is put; it never writes or reads one. Only the versions' ids and stages are listed, never a value.
resource "aws_secretsmanager_secret" "identity_member_idps" {
  name        = local.identity.secrets.member_idps
  description = "The members' social sign-in providers' clients (Google, Kakao, Naver), put by the owner; the identity config task reads them."
}

resource "aws_secretsmanager_secret_version" "identity_member_idps" {
  secret_id                = aws_secretsmanager_secret.identity_member_idps.id
  secret_string_wo         = "{}"
  secret_string_wo_version = 1
}

data "aws_secretsmanager_secret_versions" "identity_member_idps" {
  secret_id  = aws_secretsmanager_secret.identity_member_idps.id
  depends_on = [aws_secretsmanager_secret_version.identity_member_idps]
}

# The owner's staff sign-in address (contract identity.staff_owner_reason): a person's, so put by the coordinator in this
# slot and never in the repository. This stack writes the first, empty version alone, which changes nothing.
resource "aws_secretsmanager_secret" "identity_staff_owner" {
  name        = local.identity.secrets.staff_owner
  description = "The owner's staff sign-in address, as {\"email\": ...}; the identity config task makes it the owner's user name."
}

resource "aws_secretsmanager_secret_version" "identity_staff_owner" {
  secret_id                = aws_secretsmanager_secret.identity_staff_owner.id
  secret_string_wo         = "{}"
  secret_string_wo_version = 1
}

data "aws_secretsmanager_secret_versions" "identity_staff_owner" {
  secret_id  = aws_secretsmanager_secret.identity_staff_owner.id
  depends_on = [aws_secretsmanager_secret_version.identity_staff_owner]
}

resource "aws_secretsmanager_secret" "identity_results" {
  name        = local.identity.secrets.results
  description = "The Zitadel configuration's results (project_id, consoles' clients, the workload principals' bindings), written by the identity config task."
}

# Cloudflare Access's client (contract staff.access): the config task writes it apart from the results, so the
# Cloudflare apply reads this secret alone, none of the consoles' clients.
resource "aws_secretsmanager_secret" "access_client" {
  name        = local.contract.staff.access.client_secret
  description = "Cloudflare Access's OIDC client at the Zitadel (client_id, client_secret), written by the identity config task."
}

# Only the Cloudflare role reads it (infra/aws-ci cloudflare.tf, ReadTheAccessClient): the slot's own policy refuses
# every other reader, the config task that writes it and this stack's applier included.
data "aws_iam_policy_document" "access_client" {
  statement {
    sid       = "OnlyTheCloudflareRoleReads"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role${local.contract.ci.path}${local.contract.ci.cloudflare.role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "access_client" {
  secret_arn          = aws_secretsmanager_secret.access_client.arn
  policy              = data.aws_iam_policy_document.access_client.json
  block_public_policy = true
}

# The load test's machine users' clients and the token endpoint (contract identity.load_test): the config task writes
# them, the load task's role alone reads them (check.tf ReadTheLoadClients); the slot refuses every other reader.
resource "aws_secretsmanager_secret" "identity_load_clients" {
  name        = local.identity.secrets.load_clients
  description = "The load test's synthetic Zitadel machine users' clients (token_url, clients), written by the identity config task."
}

data "aws_iam_policy_document" "identity_load_clients" {
  statement {
    sid       = "OnlyTheLoadRoleAndTheRestoreDrillRead"
    effect    = "Deny"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["*"]
    principals {
      type        = "*"
      identifiers = ["*"]
    }
    condition {
      test     = "ArnNotEquals"
      variable = "aws:PrincipalArn"
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.contract.checks.load.task_role}", aws_iam_role.restore_sign_in_execution.arn]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "identity_load_clients" {
  secret_arn          = aws_secretsmanager_secret.identity_load_clients.arn
  policy              = data.aws_iam_policy_document.identity_load_clients.json
  block_public_policy = true
}

resource "aws_security_group" "identity" {
  name        = "${local.project}-identity"
  description = "The identity task: no inbound; out to the Cloudflare tunnel edge"
  vpc_id      = data.aws_vpc.platform.id
}

# cloudflared's connections to Cloudflare's edge (region1/region2.v2.argotunnel.com) are on port 7844, QUIC (UDP) first
# and HTTP/2 (TCP) after (https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnel/tunnel-with-firewall/);
# the tasks' group lets out 443 only, so the first identity task's tunnel never connected (precheck "Allow outbound
# TCP on port 7844", 2026-12-08). The edge's addresses are Cloudflare's to change, so the port is the bound.
resource "aws_vpc_security_group_egress_rule" "identity_tunnel" {
  for_each          = toset(["tcp", "udp"])
  security_group_id = aws_security_group.identity.id
  ip_protocol       = each.key
  from_port         = local.tunnel_edge_port
  to_port           = local.tunnel_edge_port
  cidr_ipv4         = "0.0.0.0/0"
}

# Zitadel's mail goes to SES's SMTP endpoint on 587 with STARTTLS (contract identity.smtp; SES developer guide,
# Connecting to an SES SMTP endpoint). SES's addresses are AWS's to change, so the port is the bound. One group for
# every task that runs a Zitadel which sends: the service, and the configuration's one-off, whose test mail is sent
# by its own Zitadel. With the rule on the service's group only, that test could not reach SES (identity-config:10,
# 2026-12-11: EMAIL-sl39s, a dial that timed out) while the service's mail went out: the two cannot drift now.
resource "aws_security_group" "identity_mail" {
  name        = "${local.project}-identity-mail"
  description = "A task running Zitadel: out to the SES SMTP endpoint only"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_egress_rule" "identity_smtp" {
  security_group_id = aws_security_group.identity_mail.id
  ip_protocol       = "tcp"
  from_port         = local.contract.identity.smtp.port
  to_port           = local.contract.identity.smtp.port
  cidr_ipv4         = "0.0.0.0/0"
  # Moved from the service's group: the new rule first, so the service's mail never loses its way out.
  lifecycle {
    create_before_destroy = true
  }
}

resource "aws_iam_role" "identity_config" {
  name                 = "${local.project}-identity-config"
  assume_role_policy   = data.aws_iam_policy_document.ecs_tasks_assume.json
  permissions_boundary = local.workload_boundary

  lifecycle {
    enabled = local.identity_runs
  }
}

data "aws_iam_policy_document" "identity_config" {
  statement {
    sid     = "StoreTheResults"
    actions = ["secretsmanager:PutSecretValue"]
    resources = [aws_secretsmanager_secret.identity_results.arn, aws_secretsmanager_secret.access_client.arn, aws_secretsmanager_secret.identity_load_clients.arn, aws_secretsmanager_secret.identity_member_import.arn,
    aws_secretsmanager_secret.identity_member_link.arn, aws_secretsmanager_secret.identity_tokens.arn]
  }
  statement {
    sid       = "StoreTheSignInProbeAndTheStaffRights"
    actions   = ["ssm:PutParameter"]
    resources = [aws_ssm_parameter.identity_sign_in_probe.arn, aws_ssm_parameter.identity_staff_rights.arn]
  }
}

# The staff accounts screen's machine user, its token and what it works on (identity-zitadel output staff_rights):
# written by each configuration run, read by the staff task's execution role alone (staff.tf). A standard parameter costs
# nothing where a secret is 0.40 USD a month; the account's own SSM key encrypts it.
resource "aws_ssm_parameter" "identity_staff_rights" {
  name             = "/${local.project}/identity-staff-rights"
  description      = "The staff accounts screen's Zitadel machine user (the staff organization's user manager), written by the identity configuration."
  type             = "SecureString"
  value_wo         = "{}"
  value_wo_version = 1
}

# The member app the edge probe's sign-in check walks (identity-zitadel output sign_in_probe): written by each
# configuration run, read by the probe. Public values (a public client's id and its redirect), so a plain parameter.
resource "aws_ssm_parameter" "identity_sign_in_probe" {
  name        = "/${local.project}/identity-sign-in-probe"
  description = "The member app the edge probe's sign-in check walks; written by the identity configuration."
  type        = "String"
  value       = "{}"

  lifecycle {
    ignore_changes = [value]
  }
}

resource "aws_iam_role_policy" "identity_config" {
  name   = "identity-config"
  role   = aws_iam_role.identity_config.id
  policy = data.aws_iam_policy_document.identity_config.json

  lifecycle {
    enabled = local.identity_runs
  }
}

resource "aws_ecs_task_definition" "identity_config" {
  family                   = "${local.project}-identity-config"
  requires_compatibilities = ["FARGATE"]
  network_mode             = "awsvpc"
  cpu                      = local.identity_service.one_off_size.cpu
  memory                   = local.identity_service.one_off_size.memory
  execution_role_arn       = aws_iam_role.identity_execution["config"].arn
  task_role_arn            = aws_iam_role.identity_config.arn
  runtime_platform {
    operating_system_family = "LINUX"
    cpu_architecture        = "ARM64"
  }
  volume {
    name = "results"
  }
  volume {
    name = module.database_trust.volume
  }
  container_definitions = jsonencode([
    merge(module.database_trust.container, { logConfiguration = local.identity_logs }),
    {
      # The service's Zitadel, for this task alone (see the top of this file).
      name             = "zitadel"
      image            = local.identity_images.zitadel
      essential        = false
      command          = ["start", "--masterkeyFromEnv", "--tlsMode", "external"]
      environment      = local.zitadel_environment
      secrets          = local.zitadel_secrets
      linuxParameters  = { initProcessEnabled = true }
      dependsOn        = [module.database_trust.after]
      mountPoints      = [module.database_trust.mount]
      healthCheck      = merge(local.health_check, { command = local.health_commands["zitadel"], startPeriod = 60 })
      logConfiguration = local.identity_logs
    },
    {
      name       = "apply"
      image      = var.identity_config_image
      essential  = false
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" ", [
        "set -eu; cd /work;",
        "printf '%s  main.tf\\n%s  .terraform.lock.hcl\\n' \"$CONFIG_MAIN_SHA256\" \"$CONFIG_LOCK_SHA256\" | sha256sum -c -;",
        "export PG_CONN_STR=\"postgres://$DATABASE_USER:$DATABASE_PASSWORD@$DATABASE_HOST:$DATABASE_PORT/$DATABASE_NAME?sslmode=verify-full&sslrootcert=${module.database_trust.file}\";",
        "tofu init -input=false -no-color -lockfile=readonly;",
        # The sign-in proof walks the public issuer, which is the service's Zitadel: it runs after the service has
        # its new definition (identity.tf identity_sign_in_proof, PROOF_ONLY=1), never before, where an old service
        # that fails it would block the very update that fixes it (2026-12-21: a pool of 5 could not be raised).
        "if [ \"$PROOF_ONLY\" = 1 ]; then tofu apply -input=false -no-color -auto-approve -target=terraform_data.console_sign_in_proof; exit 0; fi;",
        # An instance always has these settings: imported, the plan's log shows the values a first apply replaces. Not an
        # import block: OpenTofu's mocked tests do not support one.
        "tofu state list zitadel_default_oidc_settings.instance | grep -q . || tofu import -input=false -no-color zitadel_default_oidc_settings.instance default;",
        # An organization or a project takes its accounts and grants with it, and no apply brings those back: a plan that
        # deletes one is not applied, and one that cannot be read is not either.
        "tofu plan -input=false -no-color -out=/tmp/plan -exclude=terraform_data.console_sign_in_proof;",
        "tofu show -json /tmp/plan > /tmp/plan.json;",
        "jq -e '[.resource_changes[] | select((.type == \"zitadel_org\" or .type == \"zitadel_project\") and (.change.actions | index(\"delete\"))) | .address] | if . == [] then true else error(\"this plan deletes \" + join(\", \")) end' /tmp/plan.json > /dev/null;",
        "tofu apply -input=false -no-color /tmp/plan;",
        "tofu output -json results > /results/results.json; tofu output -json access > /results/access.json;",
        "tofu output -json load_clients > /results/load.json; tofu output -json member_import > /results/member_import.json;",
        "tofu output -json member_link > /results/member_link.json; tofu output -json sign_in_probe > /results/sign_in_probe.json; tofu output -json tokens > /results/tokens.json;",
        "tofu output -json staff_rights > /results/staff_rights.json",
      ])]
      # The owner-put slots' current versions too: a put makes a new revision, and so a new run, and no service reads it.
      environment = concat(local.identity_config_inputs, [
        { name = "PROOF_ONLY", value = "0" },
        {
          name  = "MEMBER_IDPS_VERSION"
          value = one([for version in data.aws_secretsmanager_secret_versions.identity_member_idps.versions : version.version_id if contains(version.version_stages, "AWSCURRENT")])
        },
        {
          name  = "STAFF_OWNER_VERSION"
          value = one([for version in data.aws_secretsmanager_secret_versions.identity_staff_owner.versions : version.version_id if contains(version.version_stages, "AWSCURRENT")])
        },
      ])
      secrets = [
        { name = "TF_VAR_admin_token", valueFrom = "${aws_secretsmanager_secret.identity_tokens.arn}:admin::" },
        { name = "TF_VAR_state_passphrase", valueFrom = "${data.aws_secretsmanager_secret.identity_config.arn}:state_passphrase::" },
        { name = "DATABASE_PASSWORD", valueFrom = "${data.aws_secretsmanager_secret.identity_config.arn}:database::" },
        { name = "TF_VAR_smtp_user", valueFrom = "${local.identity_smtp_secret}:user::" },
        { name = "TF_VAR_smtp_password", valueFrom = "${local.identity_smtp_secret}:password::" },
        { name = "TF_VAR_member_idps", valueFrom = aws_secretsmanager_secret.identity_member_idps.arn },
        { name = "TF_VAR_staff_owner", valueFrom = aws_secretsmanager_secret.identity_staff_owner.arn },
        { name = "TF_VAR_load_members_credentials", valueFrom = aws_secretsmanager_secret.identity_synthetic["load_members"].arn },
        { name = "TF_VAR_owner_trial_credentials", valueFrom = aws_secretsmanager_secret.identity_synthetic["owner_trial"].arn },
      ]
      dependsOn        = [{ containerName = "zitadel", condition = "HEALTHY" }]
      mountPoints      = [{ sourceVolume = "results", containerPath = "/results" }, module.database_trust.mount]
      logConfiguration = local.identity_logs
    },
    {
      # The value never reaches a log or a command line; its end ends the task.
      name       = "store"
      image      = local.identity_images.aws_cli
      essential  = true
      entryPoint = ["/bin/sh", "-c"]
      command = [join(" ", [
        "set -eu; if [ \"$PROOF_ONLY\" = 1 ]; then echo 'identity sign-in proof: every web app reached the login page'; exit 0; fi; test -s /results/results.json; test -s /results/access.json; test -s /results/load.json; test -s /results/member_import.json; test -s /results/member_link.json; test -s /results/sign_in_probe.json; test -s /results/tokens.json; test -s /results/staff_rights.json;",
        "grep -Eq '\"owner_subject\": *\"[0-9]{6,32}\"' /results/results.json || { echo 'identity config: the results name no owner subject (a Zitadel user id); stored nothing'; exit 1; };",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$RESULTS_SECRET\" --secret-string file:///results/results.json --query VersionId --output text > /dev/null;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$ACCESS_SECRET\" --secret-string file:///results/access.json --query VersionId --output text > /dev/null;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$LOAD_SECRET\" --secret-string file:///results/load.json --query VersionId --output text > /dev/null;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$MEMBER_IMPORT_SECRET\" --secret-string file:///results/member_import.json --query VersionId --output text > /dev/null;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$MEMBER_LINK_SECRET\" --secret-string file:///results/member_link.json --query VersionId --output text > /dev/null;",
        "aws secretsmanager put-secret-value --region \"$REGION\" --secret-id \"$TOKENS_SECRET\" --secret-string file:///results/tokens.json --query VersionId --output text > /dev/null;",
        "aws ssm put-parameter --region \"$REGION\" --name \"$SIGN_IN_PARAMETER\" --type String --overwrite --value file:///results/sign_in_probe.json > /dev/null;",
        "aws ssm put-parameter --region \"$REGION\" --name \"$STAFF_RIGHTS_PARAMETER\" --type SecureString --overwrite --value file:///results/staff_rights.json > /dev/null;",
        "rm -f /results/results.json /results/access.json /results/load.json /results/member_import.json /results/member_link.json /results/sign_in_probe.json /results/tokens.json /results/staff_rights.json; echo 'identity config: stored the results, the Access client, the load clients, the member import, member link, staff rights, configuration and login page tokens and the sign-in probe'",
      ])]
      environment = [
        { name = "PROOF_ONLY", value = "0" },
        { name = "REGION", value = local.contract.region },
        { name = "SIGN_IN_PARAMETER", value = aws_ssm_parameter.identity_sign_in_probe.name },
        { name = "STAFF_RIGHTS_PARAMETER", value = aws_ssm_parameter.identity_staff_rights.name },
        { name = "RESULTS_SECRET", value = aws_secretsmanager_secret.identity_results.arn },
        { name = "ACCESS_SECRET", value = aws_secretsmanager_secret.access_client.arn },
        { name = "LOAD_SECRET", value = aws_secretsmanager_secret.identity_load_clients.arn },
        { name = "MEMBER_IMPORT_SECRET", value = aws_secretsmanager_secret.identity_member_import.arn },
        { name = "MEMBER_LINK_SECRET", value = aws_secretsmanager_secret.identity_member_link.arn },
        { name = "TOKENS_SECRET", value = aws_secretsmanager_secret.identity_tokens.arn },
      ]
      dependsOn        = [{ containerName = "apply", condition = "SUCCESS" }]
      mountPoints      = [{ sourceVolume = "results", containerPath = "/results" }]
      logConfiguration = local.identity_logs
    },
  ])

  # A record of a release before the identity-config image names none (a worker branch plans with main's last record):
  # nothing runs the configuration then, as with every later image (scripts/deploy/aws-release-images.py LATER_IMAGES).
  lifecycle {
    enabled = local.identity_runs && var.identity_config_image != null
  }
}

resource "terraform_data" "identity_config" {
  triggers_replace = {
    definition = aws_ecs_task_definition.identity_config.revision
  }
  provisioner "local-exec" {
    interpreter = ["bash"]
    command     = "${path.module}/../aws-base/pre-deploy.sh"
    # Its own Zitadel sends the test mail, so it runs with the mail group too.
    environment = merge(local.identity_run_environment, {
      TASK_DEFINITION = "${aws_ecs_task_definition.identity_config.family}:${aws_ecs_task_definition.identity_config.revision}"
      SECURITY_GROUP  = join(",", [data.aws_security_group.tasks.id, aws_security_group.identity_mail.id])
    })
  }
  depends_on = [terraform_data.identity_setup, aws_iam_role_policy.identity_config, aws_iam_role_policy.identity_execution, aws_secretsmanager_secret_version.identity_staff_owner, aws_secretsmanager_secret_version.identity_synthetic]

  lifecycle {
    enabled = local.identity_runs && var.identity_config_image != null
  }
}
