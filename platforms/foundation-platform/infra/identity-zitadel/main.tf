# Zitadel's own configuration on AWS (W130, owner D2 2026-12-08: a fresh Zitadel v4 configured with the Terraform
# zitadel provider). What configure-zitadel.sh does to the data host's Zitadel, as resources: the project, the
# principal_kind claim action on the access token, the staff consoles'
# OIDC applications and the organization's login policy.
#
# It does not run from a laptop or a GitHub runner: Zitadel's management API is not on the edge (infra/identity-edge
# routes only the public paths). The platform stack (infra/aws identity-config.tf) runs it as a one-off task that
# starts its own Zitadel on the identity database and reaches it on localhost, and hands every input in as a TF_VAR_.
#
# The state is in Postgres (OpenTofu's pg backend; PG_CONN_STR from the task): the database `zitadel_config` on the
# platform instance, beside Zitadel's own, so the instance's backups hold Zitadel and its configuration's state at the
# same point in time. The workload roles may not touch the platform's state bucket (the workload boundary's NoState)
# and the CI key policies hand a key's use out only through a service, so neither S3 nor a KMS key provider. OpenTofu
# encrypts the state with a passphrase of the identity config secret: it holds a console's client secret.
#
# What the identity runtime and the consoles need from it is the output `results`; the task's last container stores
# it in its secret: the project id (foundation-api's audience), each console's client and the owner's subject.

terraform {
  required_version = "1.13.13"
  required_providers {
    zitadel = {
      source  = "zitadel/zitadel"
      version = "3.8.8"
    }
  }
  backend "pg" {}
  # The key provider and method names stay: a renamed one cannot read what it wrote.
  encryption {
    key_provider "pbkdf2" "config" {
      passphrase = var.state_passphrase
    }
    method "aes_gcm" "config" {
      keys = key_provider.pbkdf2.config
    }
    state {
      method   = method.aes_gcm.config
      enforced = true
    }
    plan {
      method   = method.aes_gcm.config
      enforced = true
    }
  }
}

variable "state_passphrase" {
  description = "The identity config secret's state passphrase."
  type        = string
  sensitive   = true
}

variable "zitadel_host" {
  description = "Where the management API answers: the config task's own Zitadel (localhost), plain HTTP inside the task."
  type        = string
}

variable "zitadel_port" {
  type = string
}

variable "issuer_host" {
  description = "The instance's external domain: Zitadel picks the instance by this name, not by the private one."
  type        = string
}

variable "admin_token" {
  description = "The Terraform machine user's token from the setup task (identity.secrets.tokens, key admin)."
  type        = string
  sensitive   = true
  ephemeral   = true
}

variable "org_name" {
  type = string
}

variable "project_name" {
  type = string
}

variable "owner_username" {
  description = "The first instance's human user, the owner (ZITADEL_FIRSTINSTANCE_ORG_HUMAN_USERNAME of the setup task)."
  type        = string
}

variable "staff_owner" {
  description = "The owner's staff sign-in address (the contract's identity.secrets.staff_owner), as JSON {\"email\": ...}; {} while unset."
  type        = string
  sensitive   = true
}

variable "console_applications" {
  description = "platforms/identity-platform/config/staff-console-applications.v1.json, as read."
  type        = string
}

variable "member_applications" {
  description = "platforms/identity-platform/config/member-applications.v1.json, as read."
  type        = string
}

variable "login_policy" {
  description = "platforms/identity-platform/config/staff-login-policy.v1.json, as read."
  type        = string
}

variable "staff_grants" {
  description = "platforms/identity-platform/config/staff-grants.v1.json, as read."
  type        = string
}

variable "member_org_name" {
  description = "The organization members sign in to, apart from staff (the contract's identity.zitadel.member_org)."
  type        = string
}

variable "member_project_name" {
  description = "The members' project, in their organization, which holds the member apps (the contract's identity.zitadel.member_project)."
  type        = string
}

variable "audiences" {
  description = "The contract's identity.audiences, as JSON: each service that takes a member's token and the projects (members, staff) whose tokens it accepts."
  type        = string
}

variable "member_login_policy" {
  description = "platforms/identity-platform/config/member-login-policy.v1.json, as read."
  type        = string
}

variable "member_idps" {
  description = "The owner's social providers' clients (the contract's identity.secrets.member_idps): <key>_client_id and <key>_client_secret, as JSON."
  type        = string
  sensitive   = true
}

variable "access" {
  description = "The contract's staff.access (aws-platform.contract.json), as JSON: Cloudflare Access's project, role, application and callback."
  type        = string
}

variable "smtp" {
  description = "The contract's identity.smtp (aws-platform.contract.json), as JSON: SES's SMTP host and port, the sender."
  type        = string
}

variable "smtp_user" {
  description = "SES's SMTP user (the fixed layer's secret identity.smtp.secret, key user)."
  type        = string
  sensitive   = true
}

variable "smtp_password" {
  description = "SES's SMTP password (the same secret, key password): only ever sent to the write-only password."
  type        = string
  sensitive   = true
  ephemeral   = true
}

variable "load_test" {
  description = "The contract's identity.load_test (aws-platform.contract.json), as JSON: the load test's organization and its number of machine users."
  type        = string
}

variable "member_import" {
  description = "The old members' import's machine user and token (aws-platform.contract.json): whether they exist (member_import.active) and the token's last day (its secret's ends)."
  type        = object({ active = bool, ends = string })
}

variable "member_link" {
  description = "The member-link machine user (aws-platform.contract.json identity.zitadel): its user name."
  type        = object({ username = string })
}

variable "hosted_sign_in" {
  description = "Where Zitadel tells of what is typed on its own sign-in pages, and how long it waits (aws-platform.contract.json identity.hosted_sign_in)."
  type        = object({ address = string, port = number, within_seconds = number })
}

variable "tokens" {
  description = "The machine users' tokens (aws-platform.contract.json identity.zitadel): how many times `months` months have passed since year 0, and `months`."
  type        = object({ period = number, months = number })
}

variable "administrators" {
  description = "The administrators' organization and its machine users' names (aws-platform.contract.json identity.zitadel), and whether the two setup made are to be deleted."
  type        = object({ org = string, configuration = string, login_pages = string, setup_users = optional(map(string), {}) })
}

variable "synthetic_members" {
  description = "The contract's identity.synthetic_members (aws-platform.contract.json), as JSON: the load members' number and user name prefix, the number of the owner's temporary members, and the user name of the member a deploy signs in as."
  type        = string
}

variable "load_members_credentials" {
  description = "The load members' one password (identity.secrets.load_members), as JSON {\"password\": ...}."
  type        = string
  sensitive   = true
}

variable "owner_trial_credentials" {
  description = "The owner's temporary members' one password (identity.secrets.owner_trial), as JSON {\"password\": ...}."
  type        = string
  sensitive   = true
}

variable "recoveries" {
  description = "Staff members to let back in (aws-platform.contract.json identity.recoveries)."
  type        = list(object({ user = string, do = string, asked = string }))
  validation {
    condition     = alltrue([for line in var.recoveries : can(regex("^(owner|[0-9]{6,32})$", line.user)) && contains(["remove_second_factors", "unlock"], line.do) && try(timecmp(line.asked, timeadd(plantimestamp(), "1h")) < 0, false)])
    error_message = "a recovery names owner or a Zitadel user id, remove_second_factors or unlock, and a UTC time that has come"
  }
}

variable "sign_outs" {
  description = "Organizations whose people are all signed out (aws-platform.contract.json identity.sign_outs)."
  type        = list(object({ who = string, asked = string }))
  validation {
    condition     = alltrue([for line in var.sign_outs : contains(["staff", "members"], line.who) && try(timecmp(line.asked, timeadd(plantimestamp(), "1h")) < 0, false)])
    error_message = "a sign-out names staff or members, and a UTC time that has come"
  }
}

variable "principal_kind_action" {
  description = "platforms/identity-platform/infra/zitadel/actions/principal-kind.js, as read."
  type        = string
}

provider "zitadel" {
  domain            = var.zitadel_host
  port              = var.zitadel_port
  insecure          = true
  transport_headers = { "x-zitadel-instance-host" = var.issuer_host }
  access_token      = var.admin_token
}

locals {
  # Only the consoles served at an https origin: a loopback one (dev_mode) is a data host's SSH-tunnel console.
  consoles  = { for app in jsondecode(var.console_applications).applications : app.name => app if !app.dev_mode }
  members   = { for app in jsondecode(var.member_applications).applications : app.name => app }
  audiences = { for service, kinds in jsondecode(var.audiences) : service => kinds if service != "reason" }
  roles     = { for role in jsondecode(var.member_applications).roles : role.key => role }
  login     = jsondecode(var.login_policy)
  # The issuer's own Login V2, which staff sign in on. Named outright: the provider sends no login version for an
  # empty login_v2 block, and an app without one would fall to Login V1 once the instance no longer forces V2.
  login_v2_page = "https://${var.issuer_host}/ui/v2/login"
}

data "zitadel_orgs" "staff" {
  name        = var.org_name
  name_method = "TEXT_QUERY_METHOD_EQUALS"
}

locals {
  org_id = one(data.zitadel_orgs.staff.ids)
}

# The owner the setup task made: Zitadel's setup names it `<owner_username>@<the org's IAM domain>` (the org's primary
# domain) when the instance does not require login domains and the name has no `@` (zitadel cmd/setup/03.go,
# FirstInstance); once the slot names the owner's address (contract identity.staff_owner_reason), that address. The two
# together must name exactly one user: the identity results' owner_subject and the Access grant
# hang on it, and `one` of an empty list is a silent null (aws-apply 48512170290, 2026-12-10).
data "zitadel_org" "staff" {
  id = local.org_id
}

locals {
  # An empty or unreadable slot is no address: the owner keeps the setup name and nothing is renamed. The address stays
  # sensitive, so no plan or log shows it; only whether it is set is not.
  owner_login     = lower(trimspace(try(jsondecode(var.staff_owner).email, "")))
  owner_login_set = nonsensitive(local.owner_login != "")
}

data "zitadel_human_users" "owner_setup" {
  org_id           = local.org_id
  user_name        = "${var.owner_username}@${data.zitadel_org.staff.primary_domain}"
  user_name_method = "TEXT_QUERY_METHOD_EQUALS"
}

data "zitadel_human_users" "owner_login" {
  org_id           = local.org_id
  user_name        = local.owner_login
  user_name_method = "TEXT_QUERY_METHOD_EQUALS_IGNORE_CASE"

  lifecycle {
    enabled = local.owner_login_set
  }
}

locals {
  owner_login_ids = local.owner_login_set ? data.zitadel_human_users.owner_login.user_ids : []
  owner_ids       = distinct(concat(data.zitadel_human_users.owner_setup.user_ids, local.owner_login_ids))
  # One template: HCL's + is numeric (aws-apply 48532733225 failed on "string" + "string", which validate passed
  # because the operands are unknown there; tests/owner.tftest.hcl evaluates it with mocked lookups).
  owner_found = "the owner matches ${length(data.zitadel_human_users.owner_setup.user_ids)} users by the setup name and ${length(local.owner_login_ids)} by the slot's address, not exactly one"
  # The rename runs while the owner is still found by the setup name alone; afterwards they are found by the address.
  owner_rename = local.owner_login_set && length(data.zitadel_human_users.owner_setup.user_ids) == 1 && length(local.owner_login_ids) == 0
}

# The owner signs in with the slot's address: one UpdateHumanUser makes it their user name and their verified e-mail.
# It runs once, while they still carry the setup name; the next runs find them by the address and call nothing. Zitadel
# serves its v2 services over Connect, a JSON POST the image's wget can send (zitadel internal/api/grpc/user/v2
# server.go RegisterConnectServer); the REST form is a PUT, which it cannot. An empty slot makes no call.
# shortcut: a later change of the address finds no owner (neither name matches) and fails the configuration with
# owner_found; put the new address only after renaming the owner to it in the console, until a change is needed often.
resource "terraform_data" "owner_login" {
  triggers_replace = [local.owner_login, local.owner_ids]
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = "wget -q -O /dev/null --header \"Authorization: Bearer $TOKEN\" --header \"x-zitadel-instance-host: $INSTANCE\" --header 'Content-Type: application/json' --post-data \"$(printf '{\"userId\":\"%s\",\"username\":\"%s\",\"email\":{\"email\":\"%s\",\"isVerified\":true}}' \"$OWNER\" \"$LOGIN\" \"$LOGIN\")\" \"http://$HOST:$PORT/zitadel.user.v2.UserService/UpdateHumanUser\""
    environment = {
      TOKEN    = var.admin_token
      INSTANCE = var.issuer_host
      OWNER    = one(local.owner_ids)
      LOGIN    = local.owner_login
      HOST     = var.zitadel_host
      PORT     = tostring(var.zitadel_port)
    }
  }

  lifecycle {
    enabled = local.owner_rename
    precondition {
      condition     = nonsensitive(can(regex("^[a-z0-9._%+-]+@[a-z0-9-]+(\\.[a-z0-9-]+)+$", local.owner_login)))
      error_message = "the staff owner slot's email is not a mail address; nothing was renamed"
    }
  }
}

# Role assertion puts a member's granted roles into the tokens (`urn:zitadel:iam:org:project:roles`) without the client
# asking for a role scope; the check stays off, so a member with no role still signs in.
resource "zitadel_project" "platform" {
  org_id                 = local.org_id
  name                   = var.project_name
  project_role_assertion = true
}

resource "zitadel_project_role" "member" {
  for_each     = local.roles
  org_id       = local.org_id
  project_id   = zitadel_project.platform.id
  role_key     = each.key
  display_name = each.value.display
}

resource "zitadel_action" "principal_kind" {
  org_id          = local.org_id
  name            = "principalKind"
  script          = var.principal_kind_action
  timeout         = "10s"
  allowed_to_fail = false
}

resource "zitadel_trigger_actions" "principal_kind" {
  org_id       = local.org_id
  flow_type    = "FLOW_TYPE_CUSTOMISE_TOKEN"
  trigger_type = "TRIGGER_TYPE_PRE_ACCESS_TOKEN_CREATION"
  action_ids   = [zitadel_action.principal_kind.id]
}

# The release before signs in with it. Nothing of this one does.
resource "zitadel_machine_user" "principal" {
  for_each          = { dawneer-web = "DawneerWeb" }
  org_id            = local.org_id
  user_name         = each.key
  name              = each.value
  access_token_type = "ACCESS_TOKEN_TYPE_JWT"
}

# A console's access token carries the staff member's platform roles: the listing API reads its reviewers (Operator,
# Admin) from that claim (config/listing.contract.json x-listing.reviewers).
resource "zitadel_application_oidc" "console" {
  for_each                    = local.consoles
  org_id                      = local.org_id
  project_id                  = zitadel_project.platform.id
  name                        = each.key
  redirect_uris               = each.value.redirect_uris
  post_logout_redirect_uris   = each.value.post_logout_redirect_uris
  response_types              = ["OIDC_RESPONSE_TYPE_CODE"]
  grant_types                 = ["OIDC_GRANT_TYPE_AUTHORIZATION_CODE", "OIDC_GRANT_TYPE_REFRESH_TOKEN"]
  app_type                    = "OIDC_APP_TYPE_WEB"
  auth_method_type            = "OIDC_AUTH_METHOD_TYPE_BASIC"
  access_token_type           = "OIDC_TOKEN_TYPE_JWT"
  access_token_role_assertion = true
  dev_mode                    = false
  login_version {
    login_v2 {
      base_uri = local.login_v2_page
    }
  }
}

# The first administrator (staff-grants.v1.json): let into the console and given its roles, so that somebody can give the
# others theirs there. Made once: what a staff member may do is changed at the console (foundation-api staff_accounts),
# and a run of this changes no role back.
locals {
  first_staff = { for grant in jsondecode(var.staff_grants).grants : grant.who => grant.role... }
  first_grants = merge([for who, roles in local.first_staff : {
    "${who}/platform" = { who = who, project_id = zitadel_project.platform.id, role_keys = [for role in roles : zitadel_project_role.member[role].role_key] }
    "${who}/access"   = { who = who, project_id = zitadel_project.access.id, role_keys = [zitadel_project_role.access.role_key] }
  }]...)
}

resource "zitadel_user_grant" "staff" {
  for_each   = local.first_grants
  org_id     = local.org_id
  project_id = each.value.project_id
  user_id    = each.value.who == "owner" ? one(local.owner_ids) : each.value.who
  role_keys  = each.value.role_keys
  lifecycle {
    ignore_changes = [role_keys]
    precondition {
      condition     = length(local.owner_ids) == 1
      error_message = local.owner_found
    }
  }
}

moved {
  from = zitadel_user_grant.platform_owner
  to   = zitadel_user_grant.staff["owner/platform"]
}

moved {
  from = zitadel_user_grant.access_owner
  to   = zitadel_user_grant.staff["owner/access"]
}

# The console's staff accounts screen (foundation-api staff_accounts): it lets people in and out and gives them their roles.
# ORG_USER_MANAGER of the staff organization alone, the narrowest role that may; it cannot raise itself. It could set a
# colleague's password, which foundation-api never does and looks for every day (staff_accounts/daily.rs). Its tokens are
# token_expires'; the configuration writes the current one to the parameter only the staff task reads.
resource "zitadel_machine_user" "staff_rights" {
  org_id            = local.org_id
  user_name         = "staff-rights"
  name              = "StaffRights"
  access_token_type = "ACCESS_TOKEN_TYPE_BEARER"
}

resource "zitadel_org_member" "staff_rights" {
  org_id  = local.org_id
  user_id = zitadel_machine_user.staff_rights.id
  roles   = ["ORG_USER_MANAGER"]
}

resource "zitadel_personal_access_token" "staff_rights" {
  for_each        = local.token_expires
  org_id          = local.org_id
  user_id         = zitadel_machine_user.staff_rights.id
  expiration_date = each.value
}

# Written to the staff rights parameter alone (infra/aws identity-config.tf).
output "staff_rights" {
  sensitive = true
  value = {
    token          = zitadel_personal_access_token.staff_rights[local.token_current].token
    user           = zitadel_machine_user.staff_rights.id
    organization   = local.org_id
    access_project = zitadel_project.access.id
    access_role    = zitadel_project_role.access.role_key
    login_pages    = zitadel_machine_user.instance["login"].id
  }
}

# What the staff's sign-in page says when a new password was asked for: a mail may not reach an address of another
# company's, and an administrator can always give a link (the console's staff accounts screen). Login V2 has no Korean of
# its own, so its English carries both.
resource "zitadel_hosted_login_translation" "staff" {
  org_id   = local.org_id
  language = "en"
  translations = jsonencode({
    password = {
      errors = { failedToAuthenticateNoLimit = "Could not sign in. After several wrong tries, try again in a minute or set a new password. 여러 번 틀렸으면 1분 뒤에 다시 하거나 비밀번호를 새로 정하세요." }
      verify = { info = { passwordResetSent = "Please check your email. If no mail comes, ask an administrator for a link. 메일이 오지 않으면 관리자에게 링크를 받으세요." } }
      set    = { codeSent = "A new code has been sent to your email address. If no mail comes, ask an administrator for a link. 메일이 오지 않으면 관리자에게 링크를 받으세요." }
    }
  })
}

# A staff member who lost their authenticator or is locked, back in by a line of the contract (identity.recoveries_reason
# there). One resource per line, so a later run finds it done and calls nothing; past its day a line is no resource, so
# neither does a run on a new state. The rest of the account stays: they sign in with the password they had.
resource "terraform_data" "recovery" {
  for_each = {
    for line in var.recoveries : "${line.user} ${line.do} ${line.asked}" => line
    if timecmp(plantimestamp(), timeadd(line.asked, "24h")) < 0
  }
  # The token is the task's own TF_VAR_admin_token: naming var.admin_token here would hide the line that says what was done.
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = <<-EOT
      set -eu
      call() { curl -sS --fail-with-body -H "Authorization: Bearer $TF_VAR_admin_token" -H "x-zitadel-instance-host: $INSTANCE" -H 'Content-Type: application/json' -d "$2" "http://$HOST:$PORT/zitadel.user.v2.UserService/$1"; }
      user=$(call GetUserByID "{\"userId\":\"$ID\"}")
      if [ "$DO" = unlock ]; then
        # Zitadel refuses to unlock an open account, and a refusal would stop the whole configuration.
        if [ "$(printf '%s' "$user" | jq -r .user.state)" = USER_STATE_LOCKED ]; then call UnlockUser "{\"userId\":\"$ID\"}" > /dev/null; fi
        echo "recovery: $ID is not locked"; exit 0
      fi
      found=$(call ListAuthenticationFactors "{\"userId\":\"$ID\"}")
      factors=$(printf '%s' "$found" | jq -r '.result[]? | if .otp then "RemoveTOTP" elif .u2f then "RemoveU2F " + .u2f.id elif .otpSms then "RemoveOTPSMS" elif .otpEmail then "RemoveOTPEmail" else error("an unknown factor") end')
      printf '%s\n' "$factors" | while read -r method key; do [ -z "$method" ] || call "$method" "$(jq -nc --arg id "$ID" --arg key "$key" '{userId: $id} + if $key == "" then {} else {u2fId: $key} end')" > /dev/null; done
      # Zitadel answers reads from its projections, which can trail a removal by a moment.
      for try in 1 2 3 4 5 6 7 8 9 10; do
        left=$(call ListAuthenticationFactors "{\"userId\":\"$ID\"}")
        [ "$(printf '%s' "$left" | jq '.result // [] | length')" != 0 ] || { echo "recovery: $ID had $(printf '%s' "$factors" | grep -c .) second factors and has none now"; exit 0; }
        sleep 3
      done
      echo "recovery: $ID still has second factors" >&2; exit 1
    EOT
    environment = {
      INSTANCE = var.issuer_host
      ID       = each.value.user == "owner" ? one(local.owner_ids) : each.value.user
      DO       = each.value.do
      HOST     = var.zitadel_host
      PORT     = tostring(var.zitadel_port)
    }
  }
}

# Everyone of an organization signed out at once, by a line of the contract (identity.sign_outs_reason there), once and
# within its day as a recovery is. An organization that was off for a moment refuses every refresh token from before, for
# good (v4.23.2 internal/command/org_auth.go), and its sign-in page finds none of its sessions again
# (internal/query/projection/session.go), so a cookie opens nothing; an access token lives minutes. Whatever happens in
# between, the organization is turned on again.
resource "terraform_data" "sign_out" {
  for_each = {
    for line in var.sign_outs : "${line.who} ${line.asked}" => line
    if timecmp(plantimestamp(), timeadd(line.asked, "24h")) < 0
  }
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = <<-EOT
      set -eu
      switch() {
        for try in 1 2 3 4 5 6 7 8 9 10; do
          if said=$(curl -sS --fail-with-body -H "Authorization: Bearer $TF_VAR_admin_token" -H "x-zitadel-instance-host: $INSTANCE" -H 'Content-Type: application/json' -d "{\"organizationId\":\"$ORG\"}" "http://$HOST:$PORT/zitadel.org.v2.OrganizationService/$1" 2>&1); then return 0; fi
          case "$said" in *"$2"*) return 0 ;; esac
          sleep 3
        done
        echo "sign-out: $1 failed: $said" >&2; return 1
      }
      trap 'switch ActivateOrganization EVENT-bfnrh || exit 1' EXIT
      switch DeactivateOrganization EVENT-Dbs2g
      echo "sign-out: everyone of $WHO is signed out"
    EOT
    environment = {
      INSTANCE = var.issuer_host
      WHO      = each.value.who
      ORG      = { staff = local.org_id, members = zitadel_org.members.id }[each.value.who]
      HOST     = var.zitadel_host
      PORT     = tostring(var.zitadel_port)
    }
  }
  lifecycle {
    precondition {
      condition     = each.value.who != "staff" || length(var.administrators.setup_users) > 0
      error_message = "staff can be signed out only once setup's users are gone (identity.zitadel.setup_users_gone): this run may still sign in as one of the staff organization"
    }
  }
}

# Who runs the instance, apart from the staff who sign in to the consoles (scale-ledger S99; Zitadel's docs,
# Administrator hardening). The owner stays the staff member they are.
resource "zitadel_org" "administrators" {
  name = var.administrators.org
}

# Every machine user's tokens: this period's, which is stored, and the last one's, which the services hold until they
# restart on the new. A token outlives its period by two, so an apply missed for a whole period locks nothing out.
locals {
  token_current = tostring(var.tokens.period)
  token_expires = {
    for period in [var.tokens.period - 1, var.tokens.period] :
    tostring(period) => format("%04d-%02d-01T00:00:00Z", floor((period + 3) * var.tokens.months / 12), (period + 3) * var.tokens.months % 12 + 1)
  }
  instance_users = {
    admin = { user_name = var.administrators.configuration, name = "Configuration", role = "IAM_OWNER" }
    login = { user_name = var.administrators.login_pages, name = "LoginPages", role = "IAM_LOGIN_CLIENT" }
  }
  instance_tokens = { for pair in setproduct(keys(local.instance_users), keys(local.token_expires)) : "${pair[0]}-${pair[1]}" => { user = pair[0], period = pair[1] } }
}

resource "zitadel_machine_user" "instance" {
  for_each          = local.instance_users
  org_id            = zitadel_org.administrators.id
  user_name         = each.value.user_name
  name              = each.value.name
  access_token_type = "ACCESS_TOKEN_TYPE_BEARER"
}

resource "zitadel_instance_member" "instance" {
  for_each = local.instance_users
  user_id  = zitadel_machine_user.instance[each.key].id
  roles    = [each.value.role]
}

resource "zitadel_personal_access_token" "instance" {
  for_each        = local.instance_tokens
  org_id          = zitadel_org.administrators.id
  user_id         = zitadel_machine_user.instance[each.value.user].id
  expiration_date = local.token_expires[each.value.period]
}

# What the next run signs in with, and Login V2: only the store container reads it.
output "tokens" {
  sensitive = true
  value     = { for key, _ in local.instance_users : key => zitadel_personal_access_token.instance["${key}-${local.token_current}"].token }
}

# The two setup made, whose tokens live for years: gone once the run signs in with its own token and the login page
# has restarted on its own (contract identity.zitadel.setup_users_gone).
data "zitadel_machine_users" "setup" {
  for_each         = var.administrators.setup_users
  org_id           = local.org_id
  user_name        = each.value
  user_name_method = "TEXT_QUERY_METHOD_EQUALS"
}

resource "terraform_data" "setup_user_gone" {
  for_each = { for key, found in data.zitadel_machine_users.setup : key => one(found.user_ids) if length(found.user_ids) == 1 }
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = "curl -sS --fail-with-body -o /dev/null -H \"Authorization: Bearer $TOKEN\" -H \"x-zitadel-instance-host: $INSTANCE\" -H 'Content-Type: application/json' -d \"{\\\"userId\\\":\\\"$ID\\\"}\" \"http://$HOST:$PORT/zitadel.user.v2.UserService/DeleteUser\""
    environment = {
      TOKEN    = var.admin_token
      INSTANCE = var.issuer_host
      ID       = each.value
      HOST     = var.zitadel_host
      PORT     = tostring(var.zitadel_port)
    }
  }
}

# A member app is a public client: the browser's code flow with PKCE, no secret. Roles and the user's profile ride in the
# ID token, which the web reads its session from, and the roles in the access token, which the product API checks.
resource "zitadel_application_oidc" "member" {
  for_each                    = local.members
  org_id                      = zitadel_org.members.id
  project_id                  = zitadel_project.members.id
  name                        = each.key
  redirect_uris               = each.value.redirect_uris
  post_logout_redirect_uris   = each.value.post_logout_redirect_uris
  response_types              = ["OIDC_RESPONSE_TYPE_CODE"]
  grant_types                 = ["OIDC_GRANT_TYPE_AUTHORIZATION_CODE", "OIDC_GRANT_TYPE_REFRESH_TOKEN"]
  app_type                    = "OIDC_APP_TYPE_WEB"
  auth_method_type            = "OIDC_AUTH_METHOD_TYPE_NONE"
  access_token_type           = "OIDC_TOKEN_TYPE_JWT"
  access_token_role_assertion = true
  id_token_role_assertion     = true
  id_token_userinfo_assertion = true
  dev_mode                    = false
  # The product's own sign-in pages (member-applications.v1.json login_base_uri): Zitadel sends the browser to
  # <base>/login?authRequest=, and the member API finishes the request (services/foundation-member-api sign_in.rs).
  login_version {
    login_v2 {
      base_uri = each.value.login_base_uri
    }
  }
}

# The console's sign-in, walked without credentials after each update of the service (2026-12-11: a sign-in through the
# console's old relay died after the authorize step, because Login V2's page was never relayed, while every check
# stopped before it): the console app's authorize at the public issuer, as Dawneer's browser opens it, must be
# redirected into the issuer's own login (Login V2, an authRequest) and that page must answer 2xx. Anything else fails
# the apply. The walk reaches the service's Zitadel, so it runs alone after the service's update (infra/aws identity.tf
# identity_sign_in_proof, -target), and the configuration's run leaves it out (-exclude). Each member app's is walked
# the same way; a public client must send a PKCE challenge, so every walk sends RFC 7636's example one (the walk stops
# at the login page and redeems no code).
resource "terraform_data" "console_sign_in_proof" {
  for_each         = merge(zitadel_application_oidc.console, zitadel_application_oidc.member)
  triggers_replace = [each.value.client_id, plantimestamp()]
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = <<-EOT
      out=$(wget -S -O /dev/null "https://$ISSUER/oauth/v2/authorize?response_type=code&scope=openid&client_id=$CLIENT&redirect_uri=$REDIRECT&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256" 2>&1) && ok=1 || ok=0
      first=$(printf '%s\n' "$out" | grep -i -m1 'location:')
      case "$LOGIN" in
        "https://$ISSUER/"*)
          [ "$ok" = 1 ] && printf '%s\n' "$first" | grep -q -i -E "location: (/[^/]|https://$ISSUER/)[^ ]*authRequest=" || { printf '%s\n' "$out" | grep -i -e 'HTTP/' -e 'location:' -e 'error'; exit 1; } ;;
        *)
          # A member app's own pages sit behind the site's staff gate until launch: Zitadel sending the browser there is the proof.
          printf '%s\n' "$first" | grep -q -i -F "location: $LOGIN/login?authRequest=" || { printf '%s\n' "$out" | grep -i -e 'HTTP/' -e 'location:'; exit 1; } ;;
      esac
      echo "identity config: the sign-in of $CLIENT reaches its login page ($first)"
    EOT
    environment = {
      ISSUER   = var.issuer_host
      CLIENT   = each.value.client_id
      REDIRECT = urlencode(each.value.redirect_uris[0])
      # Where this app's login page is: the issuer's Login V2, or a member app's own pages.
      LOGIN = one(one(each.value.login_version).login_v2).base_uri
    }
  }
}

# Cloudflare Access's sign-in (contract staff.access): a project of its own that refuses anyone without its role
# (project_role_check, Zitadel's "Check authorization on Authentication"), the role, the owner's grant and Access's
# client. Staff are added by a grant in Zitadel; Access allows this client's logins and copies no list.
locals {
  access = jsondecode(var.access)
}

resource "zitadel_project" "access" {
  org_id                 = local.org_id
  name                   = local.access.project
  project_role_check     = true
  project_role_assertion = false
  has_project_check      = false
}

resource "zitadel_project_role" "access" {
  org_id       = local.org_id
  project_id   = zitadel_project.access.id
  role_key     = local.access.role
  display_name = local.access.role
}

# Access reads the address from the ID token (its generic OIDC connector), so the token carries the user info.
resource "zitadel_application_oidc" "access" {
  org_id                      = local.org_id
  project_id                  = zitadel_project.access.id
  name                        = local.access.application
  redirect_uris               = [local.access.callback]
  response_types              = ["OIDC_RESPONSE_TYPE_CODE"]
  grant_types                 = ["OIDC_GRANT_TYPE_AUTHORIZATION_CODE"]
  app_type                    = "OIDC_APP_TYPE_WEB"
  auth_method_type            = "OIDC_AUTH_METHOD_TYPE_BASIC"
  id_token_userinfo_assertion = true
  dev_mode                    = false
  login_version {
    login_v2 {
      base_uri = local.login_v2_page
    }
  }
}

# Zitadel's own management console, the ZITADEL project's built-in app: not in
# this state, so its login version is set through the application API and read back, Login V2 on the issuer as the
# staff apps', and its redirect and post-logout URIs only on the issuer: Zitadel adds a new name's URIs when its
# ExternalDomain changes and never removes the old name's (command/system_model.go; the move off id.perfectory.io, owner
# 2026-12-23). Run once per instance host; anything but exactly one ZITADEL project and one Console app fails it.
# Zitadel names the Console app "Management Console" when it sets an instance up (command/instance.go).
# Not the provider's zitadel_application_oidc: it would own every field of an app Zitadel itself creates and upgrades.
resource "terraform_data" "console_app_login_v2" {
  triggers_replace = [var.issuer_host, "login_v2", "issuer_uris"]
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = <<-EOT
      set -eu -o pipefail
      call() { status=$(curl -sS -o /tmp/body -w '%%{http_code}' -H "Authorization: Bearer $TOKEN" -H "x-zitadel-instance-host: $INSTANCE" -H 'Content-Type: application/json' --data "$2" "http://$HOST:$PORT/$1") || { echo "identity config: $1 did not answer" >&2; return 1; }; [ "$status" = 200 ] || { echo "identity config: $1 answered $status $(jq -c '{code, message}' /tmp/body 2>/dev/null)" >&2; return 1; }; cat /tmp/body; }
      only() { n=$(printf '%s' "$1" | jq "(.$2 // []) | length"); [ "$n" = 1 ] || { echo "identity config: $n $3, not exactly one" >&2; return 1; }; printf '%s' "$1" | jq -r ".$2[0].id"; }
      project=$(only "$(call zitadel.project.v2beta.ProjectService/ListProjects '{"filters":[{"projectNameFilter":{"projectName":"ZITADEL","method":"TEXT_FILTER_METHOD_EQUALS"}}]}')" projects "ZITADEL projects")
      app=$(only "$(call zitadel.app.v2beta.AppService/ListApplications "{\"projectId\":\"$project\",\"filters\":[{\"nameFilter\":{\"name\":\"Management Console\",\"method\":\"TEXT_FILTER_METHOD_EQUALS\"}}]}")" applications "Console apps")
      read_app() { current=$(call zitadel.app.v2beta.AppService/GetApplication "{\"id\":\"$app\"}"); version=$(printf '%s' "$current" | jq -c '.app.oidcConfig.loginVersion // {}'); }
      own() { printf '%s' "$current" | jq -c --arg own "https://$INSTANCE/" "[.app.oidcConfig.$1[]? | select(startswith(\$own))]"; }
      settled() { read_app; [ "$(printf '%s' "$version" | jq -r '.loginV2.baseUri // "" | rtrimstr("/")')" = "$${LOGIN%/}" ] && [ "$(printf '%s' "$current" | jq '[.app.oidcConfig.redirectUris[]?, .app.oidcConfig.postLogoutRedirectUris[]?] | length')" = "$(( $(own redirectUris | jq length) + $(own postLogoutRedirectUris | jq length) ))" ]; }
      # Zitadel refuses an update that changes nothing (400, aws-apply 50824355119), so a settled app is left alone.
      settled && { echo "identity config: the Console app signs in on Login V2 with URIs on the issuer alone"; exit 0; }
      redirect=$(own redirectUris)
      [ "$redirect" != "[]" ] || { echo "identity config: the Console app has no redirect URI on $INSTANCE; left as it is" >&2; exit 1; }
      echo "identity config: the Console app's login version is $version; setting Login V2 and the issuer's URIs alone"
      call zitadel.app.v2beta.AppService/UpdateApplication "$(jq -cn --arg project "$project" --arg app "$app" --arg login "$LOGIN" --argjson redirect "$redirect" --argjson post "$(own postLogoutRedirectUris)" '{projectId: $project, id: $app, oidcConfigurationRequest: {loginVersion: {loginV2: {baseUri: $login}}, redirectUris: $redirect, postLogoutRedirectUris: $post}}')" > /dev/null
      # Zitadel answers reads from its projections, which can trail the update by a moment (aws-apply 50806250887).
      for try in 1 2 3 4 5 6 7 8 9 10; do
        settled && { echo "identity config: the Console app signs in on Login V2 with URIs on the issuer alone"; exit 0; }
        sleep 3
      done
      echo "identity config: the Console app read back with login version $version and URIs $(printf '%s' "$current" | jq -c '[.app.oidcConfig.redirectUris, .app.oidcConfig.postLogoutRedirectUris]')"
      exit 1
    EOT
    environment = {
      TOKEN    = var.admin_token
      INSTANCE = var.issuer_host
      HOST     = var.zitadel_host
      PORT     = tostring(var.zitadel_port)
      LOGIN    = local.login_v2_page
    }
  }
}

# Login V2 is no longer forced on the whole instance (it was, from the instance's creation): each app's own login
# version holds, so the member app reaches the product's pages while every staff app and the console keep the issuer's
# Login V2, and no app is left on Login V1. Turned off only after every app names its version. Destroying this
# resource would reset every instance feature, so it stays.
resource "zitadel_instance_features" "login" {
  login_v2 {
    required = false
  }
  depends_on = [zitadel_application_oidc.console, zitadel_application_oidc.member, zitadel_application_oidc.access,
  terraform_data.console_app_login_v2]
}

output "access" {
  sensitive = true
  value = {
    client_id     = zitadel_application_oidc.access.client_id
    client_secret = zitadel_application_oidc.access.client_secret
    # Access asks for the staff organization (scope urn:zitadel:iam:org:id:<id>), as Dawneer does.
    org_id = local.org_id
  }
}

# The five decisions are the policy file's; every other field but the default address is the instance default as the
# admin API answered it (2026-12-09, a fresh v4.21.0; unchanged in v4.23.2): the resource takes no partial policy.
resource "zitadel_login_policy" "staff" {
  org_id                   = local.org_id
  user_login               = local.login.allow_username_password
  allow_register           = local.login.allow_register
  allow_external_idp       = local.login.allow_external_idp
  ignore_unknown_usernames = local.login.ignore_unknown_usernames
  force_mfa                = local.login.force_mfa
  force_mfa_local_only     = false
  passwordless_type        = "PASSWORDLESS_TYPE_ALLOWED"
  hide_password_reset      = false
  # Where someone who opened a mail link ends (an invitation, a reset an administrator sent, or a link opened in another
  # browser or after an hour): without one, a page that only says they are signed in.
  default_redirect_uri   = local.consoles["dawneer"].post_logout_redirect_uris[0]
  allow_domain_discovery = true
  # Staff sign in with their mail address as well as their user name (contract identity.staff_owner_reason).
  disable_login_with_email      = false
  password_check_lifetime       = "240h0m0s" # gitleaks:allow (a duration, not a password)
  external_login_check_lifetime = "240h0m0s"
  mfa_init_skip_lifetime        = "720h0m0s"
  second_factor_check_lifetime  = "18h0m0s"
  multi_factor_check_lifetime   = "12h0m0s"
  second_factors                = ["SECOND_FACTOR_TYPE_OTP", "SECOND_FACTOR_TYPE_U2F"]
  multi_factors                 = ["MULTI_FACTOR_TYPE_U2F_WITH_VERIFICATION"]
}

# How long a sign-in's tokens last, for every application. The services verify an access token by its signature alone, so
# its life is how long a locked, deactivated or deleted account still gets in; the web server and Dawneer renew it as it
# is used, which Zitadel then refuses. The other three are the instance's defaults (cmd/defaults.yaml): a sign-in ends
# after 30 days unused or 90 days.
resource "zitadel_default_oidc_settings" "instance" {
  access_token_lifetime         = "5m0s"
  id_token_lifetime             = "12h0m0s"
  refresh_token_idle_expiration = "720h0m0s"
  refresh_token_expiration      = "2160h0m0s"
}

# What an organization without a policy of its own follows (the administrators', the load test's): Zitadel starts with
# registration open. Staff and members have their own.
resource "zitadel_default_login_policy" "closed" {
  user_login                    = true
  allow_register                = false
  allow_external_idp            = false
  ignore_unknown_usernames      = true
  force_mfa                     = false
  force_mfa_local_only          = false
  passwordless_type             = "PASSWORDLESS_TYPE_ALLOWED"
  hide_password_reset           = false
  default_redirect_uri          = ""
  allow_domain_discovery        = true
  password_check_lifetime       = "240h0m0s" # gitleaks:allow (a duration, not a password)
  external_login_check_lifetime = "240h0m0s"
  mfa_init_skip_lifetime        = "720h0m0s"
  second_factor_check_lifetime  = "18h0m0s"
  multi_factor_check_lifetime   = "12h0m0s"
  second_factors                = ["SECOND_FACTOR_TYPE_OTP", "SECOND_FACTOR_TYPE_U2F"]
  multi_factors                 = ["MULTI_FACTOR_TYPE_U2F_WITH_VERIFICATION"]
}

# What a new instance has since v4.23.0 and an older one is told to set: an organization proves a domain it adds, and
# nobody makes an organization from the sign-up page (closed at the edge as well).
resource "zitadel_default_domain_policy" "instance" {
  user_login_must_be_domain                   = false
  validate_org_domains                        = true
  smtp_sender_address_matches_instance_domain = false
}

resource "zitadel_instance_restrictions" "instance" {
  disallow_public_org_registration = true
}

# The members' organization (contract identity.member_login): its own login policy and social providers, so the staff
# organization's stays closed. A member app asks for it by the scope urn:zitadel:iam:org:id:<id>, the results'
# member_org_id. A provider is made once the owner's client for it is in the slot; its first, empty version makes none.
resource "zitadel_org" "members" {
  name = var.member_org_name
}

# The member apps' project, the members' own: a member's token names it and not the staff project, so no staff service
# (which takes the staff project alone) accepts one. It holds no role: a member's rights are the product's.
resource "zitadel_project" "members" {
  org_id                 = zitadel_org.members.id
  name                   = var.member_project_name
  project_role_assertion = false
}

locals {
  member_login     = jsondecode(var.member_login_policy)
  member_providers = { for provider in local.member_login.providers : provider.key => provider }
  member_clients   = jsondecode(var.member_idps)
  # Whether a provider has its client: a plain bool (count and for_each take no sensitive value), never the value.
  member_ready = { for key, _ in local.member_providers : key => nonsensitive(
    try(local.member_clients["${key}_client_id"], "") != "" && try(local.member_clients["${key}_client_secret"], "") != ""
  ) }
  member_kind = { for kind in ["google", "oidc"] : kind => {
    for key, provider in local.member_providers : key => provider if provider.kind == kind && local.member_ready[key]
  } }
}

# No provider makes a Zitadel user: the member service does, a number and no profile (foundation-member-api src/sign_in.rs),
# once the sign-up is open. One is never freshened from the provider's, and a provider's account may be linked to it by its
# owner. Linking by address is the policy file's, per provider.
resource "zitadel_org_idp_google" "member" {
  for_each            = local.member_kind.google
  org_id              = zitadel_org.members.id
  name                = each.value.name
  client_id           = local.member_clients["${each.key}_client_id"]
  client_secret       = local.member_clients["${each.key}_client_secret"]
  scopes              = each.value.scopes
  is_linking_allowed  = true
  is_creation_allowed = false
  is_auto_creation    = false
  is_auto_update      = false
  auto_linking        = each.value.auto_linking
}

resource "zitadel_org_idp_oidc" "member" {
  for_each            = local.member_kind.oidc
  org_id              = zitadel_org.members.id
  name                = each.value.name
  issuer              = each.value.issuer
  client_id           = local.member_clients["${each.key}_client_id"]
  client_secret       = local.member_clients["${each.key}_client_secret"]
  scopes              = each.value.scopes
  is_id_token_mapping = true
  is_linking_allowed  = true
  is_creation_allowed = false
  is_auto_creation    = false
  is_auto_update      = false
  auto_linking        = each.value.auto_linking
}

# The five decisions are the policy file's; every other field but the default address is the staff policy's.
resource "zitadel_login_policy" "members" {
  org_id                        = zitadel_org.members.id
  user_login                    = local.member_login.allow_username_password
  allow_register                = local.member_login.allow_register
  allow_external_idp            = local.member_login.allow_external_idp
  ignore_unknown_usernames      = local.member_login.ignore_unknown_usernames
  force_mfa                     = local.member_login.force_mfa
  force_mfa_local_only          = false
  passwordless_type             = "PASSWORDLESS_TYPE_ALLOWED"
  hide_password_reset           = true # The member service's own: Zitadel holds no member's address.
  default_redirect_uri          = "${local.members["gongzzang"].login_base_uri}/"
  allow_domain_discovery        = true
  password_check_lifetime       = "240h0m0s" # gitleaks:allow (a duration, not a password)
  external_login_check_lifetime = "240h0m0s"
  mfa_init_skip_lifetime        = "720h0m0s"
  second_factor_check_lifetime  = "18h0m0s"
  multi_factor_check_lifetime   = "12h0m0s"
  second_factors                = ["SECOND_FACTOR_TYPE_OTP", "SECOND_FACTOR_TYPE_U2F"]
  multi_factors                 = ["MULTI_FACTOR_TYPE_U2F_WITH_VERIFICATION"]

  idps = concat(
    [for idp in zitadel_org_idp_google.member : idp.id],
    [for idp in zitadel_org_idp_oidc.member : idp.id],
  )
}

resource "zitadel_password_complexity_policy" "members" {
  org_id        = zitadel_org.members.id
  min_length    = local.member_login.password.min_length
  has_number    = local.member_login.password.has_number
  has_lowercase = local.member_login.password.has_lowercase
  has_uppercase = local.member_login.password.has_uppercase
  has_symbol    = local.member_login.password.has_symbol
}

# A member's address in Zitadel is one that receives nothing, and Zitadel mails a changed password even to an address
# it has not verified: a mail there would only bounce.
resource "zitadel_notification_policy" "members" {
  org_id          = zitadel_org.members.id
  password_change = false
}

output "results" {
  sensitive = true
  precondition {
    condition     = length(local.owner_ids) == 1
    error_message = local.owner_found
  }
  value = merge({
    project_id        = zitadel_project.platform.id
    member_project_id = zitadel_project.members.id
    member_org_id     = zitadel_org.members.id
    staff_org_id      = local.org_id
    owner_subject     = one(local.owner_ids)
    consoles = { for name, app in zitadel_application_oidc.console : name => {
      client_id     = app.client_id
      client_secret = app.client_secret
    } }
    },
    # Each console's client again at the top level, <name>_client_id and <name>_client_secret: an ECS task takes a
    # secret's key by its top-level name only (valueFrom json-key), as the staff plane's console does (infra/aws staff.tf).
    { for name, app in zitadel_application_oidc.console : "${name}_client_id" => app.client_id },
    { for name, app in zitadel_application_oidc.console : "${name}_client_secret" => app.client_secret },
    # A member app's client, likewise.
    { for name, app in zitadel_application_oidc.member : "${name}_client_id" => app.client_id },
    { for name, app in zitadel_application_oidc.member : "${name}_client_secret" => app.client_secret },
    # Each member-token service's audiences, <service>_audience (contract identity.audiences).
    { for service, kinds in local.audiences : "${service}_audience" => join(",", [for kind in kinds : kind == "members" ? zitadel_project.members.id : zitadel_project.platform.id]) },
  )
}

# The load test's login flow (contract identity.load_test): fixed synthetic machine users in an organization of their
# own, each with a client secret for the token endpoint's client credentials grant (Zitadel's benchmark
# machine_client_credentials_login), and no grant, membership or role anywhere: a token of theirs opens nothing.
locals {
  load_test = jsondecode(var.load_test)
}

resource "zitadel_org" "load_test" {
  name = local.load_test.org
}

resource "zitadel_machine_user" "load_test" {
  count             = local.load_test.clients
  org_id            = zitadel_org.load_test.id
  user_name         = "load-test-${count.index}"
  name              = "LoadTest${count.index}"
  access_token_type = "ACCESS_TOKEN_TYPE_JWT"
  with_secret       = true
}

data "zitadel_orgs" "all" {}

data "zitadel_human_users" "load_test" {
  org_id = zitadel_org.load_test.id
}

# Two numbers for the run's log, both 0 while nobody outside made anything: an organization this stack does not make, and
# a person in the load test's, which has machine users alone.
output "strangers" {
  value = {
    organizations    = length(setsubtract(data.zitadel_orgs.all.ids, [local.org_id, zitadel_org.administrators.id, zitadel_org.members.id, zitadel_org.load_test.id]))
    load_test_people = length(data.zitadel_human_users.load_test.user_ids)
  }
}

# Written to the load clients' secret alone (infra/aws identity-config.tf), which only the load task's role reads.
output "load_clients" {
  sensitive = true
  value = {
    token_url = "https://${var.issuer_host}/oauth/v2/token"
    clients   = [for user in zitadel_machine_user.load_test : { client_id = user.client_id, client_secret = user.client_secret }]
  }
}

# The instance's mail (contract identity.smtp, W130c, coordinator 2026-12-10): Amazon SES's SMTP interface, on 587 with
# STARTTLS, as the contract's sender. Password reset and e-mail verification send through it. The password is
# write-only: it never reaches the state.
locals {
  smtp = jsondecode(var.smtp)
}

resource "zitadel_email_provider_smtp" "ses" {
  sender_address = local.smtp.sender_address
  sender_name    = local.smtp.sender_name
  host           = "${local.smtp.host}:${local.smtp.port}"
  tls            = true
  user           = var.smtp_user
  password       = var.smtp_password
  set_active     = true
  description    = "Amazon SES (contract identity.smtp)"
}

data "zitadel_human_user" "owner" {
  org_id  = local.org_id
  user_id = local.owner_ids[0]

  lifecycle {
    enabled = length(local.owner_ids) == 1
  }
}

# One test mail to the owner each time the mail settings change, or the call that sends it: Zitadel's admin API
# TestSMTPConfigById (POST /admin/v1/smtp/{id}/_test), which runs the same command as the console's "test" button. Its
# successor TestEmailProviderSMTPById answers 501 UNIMPLEMENTED (identity config :9, 2026-12-10; still in v4.23.2): the
# server implements it under another name (internal/api/grpc/admin/email.go TestEmailProviderById, still so on main),
# so the gRPC default answers. A failed test fails the configuration, and so the apply: the mail settings are not
# proven until a mail went out, and the next apply tries again.
locals {
  smtp_test_path = "admin/v1/smtp/${zitadel_email_provider_smtp.ses.id}/_test"
}

resource "terraform_data" "smtp_test" {
  triggers_replace = [zitadel_email_provider_smtp.ses.id, zitadel_email_provider_smtp.ses.password_hash, var.smtp, "admin/v1/smtp/{id}/_test"]
  provisioner "local-exec" {
    interpreter = ["/bin/sh", "-c"]
    command     = "wget -O /dev/null --header \"Authorization: Bearer $TOKEN\" --header \"x-zitadel-instance-host: $INSTANCE\" --header 'Content-Type: application/json' --post-data \"{\\\"receiverAddress\\\":\\\"$RECEIVER\\\"}\" \"http://$HOST:$PORT/$TEST_PATH\" && echo 'identity config: SMTP test mail sent to the owner'"
    environment = {
      TOKEN     = var.admin_token
      INSTANCE  = var.issuer_host
      RECEIVER  = data.zitadel_human_user.owner.email
      HOST      = var.zitadel_host
      PORT      = tostring(var.zitadel_port)
      TEST_PATH = local.smtp_test_path
    }
  }

  lifecycle {
    enabled = length(local.owner_ids) == 1
  }
}

# The old Gongzzang members' import (one-off: 옛 공짱 회원 이전 완료; config/gongzzang-member-import.contract.json): a
# machine user in the members' organization (zitadel_org.members) that makes the imported members' users there.
# ORG_USER_MANAGER is Zitadel's narrowest role that may add a user (user.write); it holds no instance, project or other
# organization's right. Its token expires on its own; the user, membership and token go when the contract's
# member_import.active does (var.member_import), with the import role's hold on the members' keys (infra/aws
# member-keys.tf).
resource "zitadel_machine_user" "member_import" {
  org_id            = zitadel_org.members.id
  user_name         = "member-import"
  name              = "MemberImport"
  access_token_type = "ACCESS_TOKEN_TYPE_BEARER"
  lifecycle {
    enabled = var.member_import.active
  }
}

resource "zitadel_org_member" "member_import" {
  org_id  = zitadel_org.members.id
  user_id = zitadel_machine_user.member_import.id
  roles   = ["ORG_USER_MANAGER"]
  lifecycle {
    enabled = var.member_import.active
  }
}

resource "zitadel_personal_access_token" "member_import" {
  org_id          = zitadel_org.members.id
  user_id         = zitadel_machine_user.member_import.id
  expiration_date = "${var.member_import.ends}T00:00:00Z"
  lifecycle {
    enabled = var.member_import.active
  }
}

# The member API's account linking (계정 연결, contract identity.internal): a verified sign-up whose person is a member
# already moves the new sign-in's external logins to that member and deletes it (ListIDPLinks, DeleteUser, AddIDPLink).
# ORG_USER_MANAGER of the members' organization alone, the narrowest role that may delete a user and add a link: no
# instance, project or staff organization's role; Zitadel scopes its writes to that organization, and the member API
# refuses a user of any other before it acts (link.rs). Its tokens are
# token_expires'; the configuration writes the current one to the member link secret and the member API redeploys.
resource "zitadel_machine_user" "member_link" {
  org_id            = zitadel_org.members.id
  user_name         = var.member_link.username
  name              = "MemberLink"
  access_token_type = "ACCESS_TOKEN_TYPE_BEARER"
}

resource "zitadel_org_member" "member_link" {
  org_id  = zitadel_org.members.id
  user_id = zitadel_machine_user.member_link.id
  roles   = ["ORG_USER_MANAGER"]
}

resource "zitadel_personal_access_token" "member_link" {
  for_each        = local.token_expires
  org_id          = zitadel_org.members.id
  user_id         = zitadel_machine_user.member_link.id
  expiration_date = each.value
}

# The members' own sign-in pages (Gongzzang web, through the member API's /v1/sign-in routes): Zitadel's documented
# custom login UI, the session API and the auth request's callback, which only an IAM_LOGIN_CLIENT may call. That role
# is instance-wide, so its token sits in the member link secret, which only the member API reads, and the member API
# finishes only the member apps' requests for the members' organization and refuses a user of any other (sign_in.rs).
# A user of the administrators' organization, so that no member or staff sign-in finds it by name.
resource "zitadel_machine_user" "member_sign_in" {
  org_id            = zitadel_org.administrators.id
  user_name         = "member-sign-in"
  name              = "MemberSignIn"
  access_token_type = "ACCESS_TOKEN_TYPE_BEARER"
}

resource "zitadel_instance_member" "member_sign_in" {
  user_id = zitadel_machine_user.member_sign_in.id
  roles   = ["IAM_LOGIN_CLIENT"]
}

resource "zitadel_personal_access_token" "member_sign_in" {
  for_each        = local.token_expires
  org_id          = zitadel_org.administrators.id
  user_id         = zitadel_machine_user.member_sign_in.id
  expiration_date = each.value
}

# The member service, which counts what is typed on Zitadel's own sign-in pages (services/foundation-member-api
# hosted_sign_in.rs). Zitadel makes the key it signs its word by, which goes to that service alone (member_link below).
resource "zitadel_action_target" "hosted_sign_in" {
  name               = "hosted-sign-in"
  endpoint           = "http://${var.hosted_sign_in.address}:${var.hosted_sign_in.port}/internal/hosted-sign-in"
  target_type        = "REST_WEBHOOK"
  timeout            = "${var.hosted_sign_in.within_seconds}s"
  interrupt_on_error = true
  payload_type       = "PAYLOAD_TYPE_JSON"
}

# Asked before a password or a code is looked at, and told when it was right and when a sign-in is whole.
resource "zitadel_action_execution_request" "hosted_sign_in" {
  for_each   = toset(["CreateSession", "SetSession"])
  method     = "/zitadel.session.v2.SessionService/${each.value}"
  target_ids = [zitadel_action_target.hosted_sign_in.id]
}

resource "zitadel_action_execution_response" "hosted_sign_in" {
  for_each   = toset(["session.v2.SessionService/CreateSession", "session.v2.SessionService/SetSession", "oidc.v2.OIDCService/CreateCallback"])
  method     = "/zitadel.${each.value}"
  target_ids = [zitadel_action_target.hosted_sign_in.id]
}

# Synthetic members (contract identity.synthetic_members): human users of the members' organization, made here alone,
# never by hand. The load members sign in with one password; the owner's temporary members, made while the staff
# owner slot names an address, with another, each by its name; the member a deploy's last look signs in as, with the load members'. Their passwords are set as they are made (write-only: in no state). The member
# link output names each one's id and kind, and the member service marks the member it makes of such a sign-in.
locals {
  synthetic_members = jsondecode(var.synthetic_members)
  # The first has no number: it was made when there was one.
  owner_trial_names = [for n in range(local.synthetic_members.owner_trial) : n == 0 ? "owner-trial" : "owner-trial-${n + 1}"]
}

resource "zitadel_human_user" "load_member" {
  count                        = local.synthetic_members.load.count
  org_id                       = zitadel_org.members.id
  user_name                    = "${local.synthetic_members.load.username_prefix}${count.index + 1}"
  first_name                   = "Load"
  last_name                    = "Member ${count.index + 1}"
  email                        = "${local.synthetic_members.load.username_prefix}${count.index + 1}@${zitadel_org.members.primary_domain}"
  is_email_verified            = true
  initial_password             = jsondecode(var.load_members_credentials).password
  initial_skip_password_change = true
}

resource "zitadel_human_user" "owner_trial" {
  count                        = local.owner_login_set ? local.synthetic_members.owner_trial : 0
  org_id                       = zitadel_org.members.id
  user_name                    = local.owner_trial_names[count.index]
  first_name                   = "Owner"
  last_name                    = "Trial"
  email                        = "${local.owner_trial_names[count.index]}@${zitadel_org.members.primary_domain}"
  is_email_verified            = true
  initial_password             = jsondecode(var.owner_trial_credentials).password
  initial_skip_password_change = true
}

resource "zitadel_human_user" "check_member" {
  org_id                       = zitadel_org.members.id
  user_name                    = local.synthetic_members.check
  first_name                   = "Deploy"
  last_name                    = "Check"
  email                        = "${local.synthetic_members.check}@${zitadel_org.members.primary_domain}"
  is_email_verified            = true
  initial_password             = jsondecode(var.load_members_credentials).password
  initial_skip_password_change = true
}

# Written to the member link secret alone (infra/aws identity-internal.tf), which only the member API's task reads.
output "member_link" {
  sensitive = true
  value = {
    token        = zitadel_personal_access_token.member_link[local.token_current].token
    organization = zitadel_org.members.id
    # The sign-in routes' login client and the member apps whose requests they finish, as one comma list.
    sign_in_token   = zitadel_personal_access_token.member_sign_in[local.token_current].token
    sign_in_clients = join(",", [for app in zitadel_application_oidc.member : app.client_id])
    # That client's own user, and the key of what Zitadel tells of its own pages.
    sign_in_user       = zitadel_machine_user.member_sign_in.id
    hosted_sign_in_key = zitadel_action_target.hosted_sign_in.signing_key
    # One string, as the member task's secret takes a key's value: {"<user id>": "load" | "temporary" | "check"}. zipmap, as the
    # mocked provider of tests/ gives every user one id.
    synthetic = jsonencode(merge(
      { (zitadel_human_user.check_member.id) = "check" },
      zipmap(zitadel_human_user.load_member[*].id, [for _ in zitadel_human_user.load_member : "load"]),
    zipmap(zitadel_human_user.owner_trial[*].id, [for _ in zitadel_human_user.owner_trial : "temporary"])))
  }
}

# Written to the member import's secret alone (infra/aws identity-config.tf), which only the import task reads.
output "member_import" {
  sensitive = true
  value = {
    token        = try(zitadel_personal_access_token.member_import.token, null)
    organization = zitadel_org.members.id
  }
}

# What the edge probe's sign-in check walks every few minutes (infra/aws edge-probe.tf, contract edge_probe.sign_in): one
# member app's public client and its redirect, as a browser sends them (no secret; the app is a public PKCE client).
output "sign_in_probe" {
  # Every web app a person signs in through (the consoles, Cloudflare Access in front of them, the member apps), by name:
  # what the edge probe walks. The provider marks a client id sensitive; an id and a redirect are public, and they go
  # to a plain parameter.
  sensitive = true
  value = { for name, app in merge(zitadel_application_oidc.console, zitadel_application_oidc.member,
    { (zitadel_application_oidc.access.name) = zitadel_application_oidc.access }) :
  name => { client_id = app.client_id, redirect_uri = app.redirect_uris[0], login = one(one(app.login_version).login_v2).base_uri } }
}
