# Zitadel's API inside the VPC (contract identity.internal): the services the list names reach the identity task's
# Zitadel port by a Cloud Map name, and nothing else does. The public way in stays the tunnel (identity.public_paths).

locals {
  identity_internal = local.identity.internal
  # Each caller the contract may name, by its task's own group; a name the contract lists without one here fails
  # the plan, so no group is opened by hand.
  identity_caller_groups = {
    member_api = aws_security_group.member_api.id
    # Dawneer asks what each relayed request's token still stands for.
    staff = aws_security_group.staff.id
  }
  identity_internal_url = "http://${local.identity_internal.name}.${local.dagster.namespace}:${local.identity_service.zitadel_port}"
}

# ECS registers the identity task once it runs, as the code locations' (code-servers.tf); no health check config.
resource "aws_service_discovery_service" "zitadel" {
  name = local.identity_internal.name
  dns_config {
    namespace_id   = data.aws_service_discovery_dns_namespace.platform.id
    routing_policy = "MULTIVALUE"
    dns_records {
      type = "A"
      ttl  = local.internal_names.held_seconds
    }
  }
}

resource "aws_vpc_security_group_ingress_rule" "identity_internal" {
  for_each                     = toset(local.identity_internal.callers)
  security_group_id            = aws_security_group.identity.id
  ip_protocol                  = "tcp"
  from_port                    = local.identity_service.zitadel_port
  to_port                      = local.identity_service.zitadel_port
  referenced_security_group_id = local.identity_caller_groups[each.key]
}

resource "aws_vpc_security_group_egress_rule" "identity_internal" {
  for_each                     = toset(local.identity_internal.callers)
  security_group_id            = local.identity_caller_groups[each.key]
  ip_protocol                  = "tcp"
  from_port                    = local.identity_service.zitadel_port
  to_port                      = local.identity_service.zitadel_port
  referenced_security_group_id = aws_security_group.identity.id
}

# The member-link machine user's token and its organization (infra/identity-zitadel member_link), which the identity
# config task writes; the member API's execution role alone reads it.
resource "aws_secretsmanager_secret" "identity_member_link" {
  name        = local.identity.secrets.member_link
  description = "The member link's Zitadel machine user's token (the members' organization's user manager), written by the identity config task."
}

data "aws_iam_policy_document" "identity_member_link" {
  statement {
    sid       = "OnlyTheMemberApiReads"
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
      values   = ["arn:aws:iam::${local.contract.account.id}:role/${local.contract.member_api.task.execution_role}"]
    }
  }
}

resource "aws_secretsmanager_secret_policy" "identity_member_link" {
  secret_arn          = aws_secretsmanager_secret.identity_member_link.arn
  policy              = data.aws_iam_policy_document.identity_member_link.json
  block_public_policy = true
}
