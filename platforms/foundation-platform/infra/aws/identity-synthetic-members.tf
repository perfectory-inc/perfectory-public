# The synthetic members' passwords (contract identity.synthetic_members): generated here, set by the config task as it
# makes the users (infra/identity-zitadel zitadel_human_user.load_member, probe_member and owner_trial, write-only: neither
# reaches a state). The load members' is for the load test's signed-in flows and the member flow probe's; the owner's temporary member's is the owner's alone
# to read, and is never written anywhere else.

resource "aws_secretsmanager_secret" "identity_synthetic" {
  for_each    = toset(["load_members", "owner_trial"])
  name        = local.identity.secrets[each.key]
  description = each.key == "load_members" ? "The load and probe members' one password (contract identity.synthetic_members load and probe)." : "The owner's temporary member's password (contract identity.synthetic_members.owner_trial), until the owner signs up verified."
}

ephemeral "aws_secretsmanager_random_password" "identity_synthetic" {
  for_each        = toset(["load_members", "owner_trial"])
  password_length = 24
  # Pasted by hand: no quote, backslash or backtick; one of each kind for Zitadel's complexity policy.
  exclude_characters         = "\"'\\`"
  require_each_included_type = true
}

resource "aws_secretsmanager_secret_version" "identity_synthetic" {
  for_each                 = toset(["load_members", "owner_trial"])
  secret_id                = aws_secretsmanager_secret.identity_synthetic[each.key].id
  secret_string_wo         = jsonencode({ password = ephemeral.aws_secretsmanager_random_password.identity_synthetic[each.key].random_password })
  secret_string_wo_version = 1
}
