# The configuration's own expressions, evaluated with the provider mocked (OpenTofu test, mock_provider): what
# `tofu validate` cannot see because the lookups are unknown there (aws-apply 48532733225, 2026-12-10: "string" +
# "string" in a local failed only in the task). Synthetic ids only. aws-stack.py runs it beside the validation.

mock_provider "zitadel" {
  mock_data "zitadel_orgs" {
    defaults = { ids = ["999999999999999901"] }
  }
  mock_data "zitadel_org" {
    defaults = { primary_domain = "perfectory.id.example.test" }
  }
  mock_data "zitadel_human_user" {
    defaults = { email = "owner@example.test" }
  }
}

variables {
  state_passphrase      = "a synthetic test passphrase"
  zitadel_host          = "localhost"
  zitadel_port          = "8080"
  issuer_host           = "id.example.test"
  admin_token           = "synthetic"
  org_name              = "Perfectory"
  project_name          = "platform"
  owner_username        = "owner"
  console_applications  = file("../../../identity-platform/config/staff-console-applications.v1.json")
  member_applications   = file("../../../identity-platform/config/member-applications.v1.json")
  login_policy          = file("../../../identity-platform/config/staff-login-policy.v1.json")
  staff_grants          = file("../../../identity-platform/config/staff-grants.v1.json")
  principal_kind_action = file("../../../identity-platform/infra/zitadel/actions/principal-kind.js")
  access                = jsonencode(jsondecode(file("../../config/aws-platform.contract.json")).staff.access)
  smtp                  = jsonencode(jsondecode(file("../../config/aws-platform.contract.json")).identity.smtp)
  load_test             = jsonencode(jsondecode(file("../../config/aws-platform.contract.json")).identity.load_test)
  member_import         = { active = jsondecode(file("../../config/aws-platform.contract.json")).member_import.active, ends = jsondecode(file("../../config/aws-platform.contract.json")).secrets.declared["perfectory-platform/identity-member-import"].ends }
  member_link           = { username = jsondecode(file("../../config/aws-platform.contract.json")).identity.zitadel.member_link_username }
  hosted_sign_in        = { address = "127.0.0.2", port = 8090, within_seconds = 3 }
  tokens                = { period = 12162, months = 2 }
  administrators        = { org = "Administrators", configuration = "configuration", login_pages = "login-pages" }
  recoveries            = []
  sign_outs             = []
  smtp_user             = "synthetic"
  smtp_password         = "synthetic" # gitleaks:allow (a synthetic test value, not a credential)
  member_org_name       = "Members"
  member_project_name   = "members"
  audiences             = jsonencode(jsondecode(file("../../config/aws-platform.contract.json")).identity.audiences)
  member_login_policy   = file("../../../identity-platform/config/member-login-policy.v1.json")
  # Google's client put, Kakao's half put, Naver's not: only Google is made.
  member_idps = jsonencode({ google_client_id = "synthetic", google_client_secret = "synthetic", kakao_client_id = "synthetic" }) # gitleaks:allow (synthetic)
  # The owner's address slot as this stack first writes it: empty.
  staff_owner       = "{}"
  synthetic_members = jsonencode(jsondecode(file("../../config/aws-platform.contract.json")).identity.synthetic_members)
  # The synthetic members' passwords: synthetic, not credentials.
  load_members_credentials = jsonencode({ password = "synthetic" }) # gitleaks:allow (synthetic)
  owner_trial_credentials  = jsonencode({ password = "synthetic" }) # gitleaks:allow (synthetic)
}

# As the first instance stores the owner: at the org's domain; with the address slot empty nothing is renamed.
run "the_owner_is_found_at_the_org_domain" {
  # A plan: an apply would run the test mail's call, which is the task's to make against a live Zitadel.
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = terraform_data.owner_login == null
    error_message = "an empty address slot renames nobody"
  }
  assert {
    condition     = output.results.staff_org_id == "999999999999999901" && output.access.org_id == "999999999999999901"
    error_message = "Dawneer and Access are given the staff organization to ask for"
  }
  assert {
    condition     = zitadel_login_policy.staff.disable_login_with_email == false
    error_message = "staff may sign in with their mail address"
  }
  assert {
    condition     = zitadel_login_policy.staff.default_redirect_uri == "https://console.perfectory.io/" && zitadel_login_policy.members.default_redirect_uri == "https://next.gongzzang.app/"
    error_message = "who finishes a mail link away from the sign-in it came from ends in their own app"
  }
  assert {
    condition     = zitadel_default_oidc_settings.instance.access_token_lifetime == "5m0s"
    error_message = "an account that may no longer sign in is out within five minutes"
  }
  assert {
    condition     = !zitadel_default_login_policy.closed.allow_register && zitadel_instance_restrictions.instance.disallow_public_org_registration && zitadel_default_domain_policy.instance.validate_org_domains
    error_message = "nobody outside makes an organization, and none takes a domain it has not proven"
  }
  assert {
    condition     = zitadel_email_provider_smtp.ses.host == "email-smtp.ap-northeast-2.amazonaws.com:587" && zitadel_email_provider_smtp.ses.tls && zitadel_email_provider_smtp.ses.sender_address == "no-reply@perfectory.io"
    error_message = "Zitadel's mail goes to SES's SMTP endpoint on 587 with STARTTLS, as the contract's sender"
  }
  assert {
    condition     = terraform_data.smtp_test != null
    error_message = "one test mail goes to the owner when the mail settings change"
  }
  assert {
    condition     = length(zitadel_machine_user.load_test) == jsondecode(file("../../config/aws-platform.contract.json")).identity.load_test.clients && alltrue([for user in zitadel_machine_user.load_test : user.with_secret])
    error_message = "the load test's machine users are the contract's number, each with a client secret"
  }
  assert {
    condition     = length(zitadel_human_user.load_member) == jsondecode(file("../../config/aws-platform.contract.json")).identity.synthetic_members.load.count && alltrue([for user in zitadel_human_user.load_member : user.org_id == zitadel_org.members.id && user.is_email_verified])
    error_message = "the load members are the contract's number, in the members' organization"
  }
  assert {
    condition     = zitadel_human_user.check_member.org_id == zitadel_org.members.id && zitadel_human_user.check_member.user_name == jsondecode(file("../../config/aws-platform.contract.json")).identity.synthetic_members.check
    error_message = "the member a deploy signs in as is the contract's, in the members' organization"
  }
  assert {
    condition     = length(zitadel_human_user.owner_trial) == 0
    error_message = "with the address slot empty there is no temporary member for the owner"
  }
  assert {
    condition     = local.owner_ids == tolist(["999999999999999999"])
    error_message = "the owner is the one user found at the org's domain"
  }
  assert {
    condition     = zitadel_user_grant.staff["owner/access"].user_id == "999999999999999999"
    error_message = "the Access grant goes to the owner"
  }
  assert {
    condition     = zitadel_user_grant.staff["owner/platform"].user_id == "999999999999999999" && contains(zitadel_user_grant.staff["owner/platform"].role_keys, "Admin")
    error_message = "the owner holds the platform's Admin role, the first who may give the others theirs"
  }
  assert {
    condition     = alltrue([for app in zitadel_application_oidc.console : app.access_token_role_assertion])
    error_message = "a console's access token carries the platform roles the listing API reads"
  }
}

# Nobody under the setup name and no address: the plan stops at the results, never a silent null.
run "no_owner_stops_the_plan" {
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = [] }
  }
  expect_failures = [output.results, zitadel_user_grant.staff]
}

# The members' organization: its own policy open to registration and the providers whose clients are put, alone.
run "a_provider_is_made_once_its_client_is_put" {
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  override_resource {
    target = zitadel_org.members
    values = { id = "888888888888888888" }
  }
  override_resource {
    target = zitadel_project.members
    values = { id = "777777777777777777" }
  }
  override_resource {
    target = zitadel_project.platform
    values = { id = "666666666666666666" }
  }
  assert {
    condition     = keys(zitadel_org_idp_google.member) == ["google"] && length(zitadel_org_idp_oidc.member) == 0
    error_message = "a provider is made once both halves of its client are put, and no other"
  }
  assert {
    condition     = zitadel_org_idp_google.member["google"].auto_linking == "AUTO_LINKING_OPTION_UNSPECIFIED" && !zitadel_org_idp_google.member["google"].is_creation_allowed && !zitadel_org_idp_google.member["google"].is_auto_creation && !zitadel_org_idp_google.member["google"].is_auto_update && tolist(zitadel_org_idp_google.member["google"].scopes) == tolist(["openid"])
    error_message = "Google makes no user by itself, tells nothing but the account's id and links no account by its address"
  }
  # The providers whose client is not put yet, too: what they would be made of.
  assert {
    condition     = length(local.member_providers) == 3 && alltrue([for provider in local.member_providers : tolist(provider.scopes) == tolist(["openid"]) && provider.auto_linking == "AUTO_LINKING_OPTION_UNSPECIFIED"])
    error_message = "no provider is asked for a name, an address or a picture, and an address that is the same joins no accounts"
  }
  assert {
    condition     = zitadel_password_complexity_policy.members.org_id == zitadel_org.members.id && zitadel_password_complexity_policy.members.min_length == 8 && zitadel_password_complexity_policy.members.has_number && !zitadel_password_complexity_policy.members.has_uppercase && !zitadel_password_complexity_policy.members.has_symbol
    error_message = "a member's password is eight characters with a number, and no capital or symbol is asked"
  }
  assert {
    condition     = !zitadel_notification_policy.members.password_change
    error_message = "Zitadel mails no member: the address it holds receives nothing"
  }
  assert {
    condition     = !zitadel_login_policy.members.allow_register && zitadel_login_policy.members.allow_external_idp && !zitadel_login_policy.staff.allow_register && !zitadel_login_policy.staff.allow_external_idp
    error_message = "members use providers in their own organization and are made by the member service alone; the staff's stays closed"
  }
  assert {
    condition     = !zitadel_login_policy.staff.force_mfa && length(coalesce(zitadel_login_policy.staff.idps, [])) == 0
    error_message = "a second factor is the staff member's choice, and the staff have no social provider"
  }
  assert {
    condition     = zitadel_machine_user.member_import.org_id == "888888888888888888" && output.member_import.organization == "888888888888888888"
    error_message = "the member import makes its users in the members' organization"
  }
  assert {
    condition     = zitadel_machine_user.member_link.org_id == "888888888888888888" && zitadel_org_member.member_link.org_id == "888888888888888888" && toset(zitadel_org_member.member_link.roles) == toset(["ORG_USER_MANAGER"]) && output.member_link.organization == "888888888888888888"
    error_message = "the member link manages the members' organization's users alone, as its user manager and nothing more"
  }
  assert {
    condition     = alltrue([for app in zitadel_application_oidc.member : app.project_id == "777777777777777777" && app.org_id == "888888888888888888"])
    error_message = "the member apps are the members' project's, so a member's token names no staff project"
  }
  assert {
    condition     = output.results["gongzzang_app_audience"] == "777777777777777777" && output.results["listing_api_audience"] == "777777777777777777" && output.results["member_api_audience"] == "777777777777777777" && output.results["project_id"] == "666666666666666666"
    error_message = "each member-token service's audiences follow the contract; the staff services keep the staff project"
  }
}

# The address put while the owner still carries the setup name: one rename to it.
run "a_put_address_renames_the_owner_once" {
  command = plan
  variables {
    staff_owner = jsonencode({ email = " Owner@Example.test " })
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  override_data {
    target = data.zitadel_human_users.owner_login
    values = { user_ids = [] }
  }
  assert {
    condition     = terraform_data.owner_login != null && local.owner_ids == tolist(["999999999999999999"]) && nonsensitive(local.owner_login == "owner@example.test")
    error_message = "the owner found by the setup name is renamed to the trimmed, lower-cased address"
  }
}

# Renamed: the owner is found by the address and nothing is called again.
run "a_renamed_owner_is_found_by_the_address" {
  command = plan
  variables {
    staff_owner = jsonencode({ email = "owner@example.test" })
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = [] }
  }
  override_data {
    target = data.zitadel_human_users.owner_login
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = terraform_data.owner_login == null && zitadel_user_grant.staff["owner/platform"].user_id == "999999999999999999"
    error_message = "a renamed owner keeps their grants and is not renamed again"
  }
  assert {
    condition     = zitadel_human_user.owner_trial[*].user_name == ["owner-trial", "owner-trial-2"] && alltrue([for user in zitadel_human_user.owner_trial : startswith(user.email, "${user.user_name}@")])
    error_message = "the owner's temporary members have their own user names, the first as it was made, and Zitadel no address of the owner's for them"
  }
}

# Not an address: the rename refuses, and the owner keeps the setup name.
run "a_slot_that_is_not_an_address_renames_nobody" {
  command = plan
  variables {
    staff_owner = jsonencode({ email = "not an address" })
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  override_data {
    target = data.zitadel_human_users.owner_login
    values = { user_ids = [] }
  }
  expect_failures = [terraform_data.owner_login]
}

run "no_line_lets_nobody_in" {
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = length(terraform_data.recovery) == 0
    error_message = "a recovery runs without a line of the contract"
  }
}

# A state made again meets the lines of old days: only today's runs.
run "a_recovery_runs_within_its_day_alone" {
  command = plan
  variables {
    recoveries = [
      { user = "999999999999999999", do = "remove_second_factors", asked = "2026-01-01T00:00:00Z" },
      { user = "owner", do = "unlock", asked = timeadd(timestamp(), "-23h") },
    ]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = [for key in keys(terraform_data.recovery) : split(" ", key)[1]] == ["unlock"]
    error_message = "an old line runs, or a new one does not"
  }
}

run "a_sign_out_runs_within_its_day_alone" {
  command = plan
  variables {
    administrators = { org = "Administrators", configuration = "configuration", login_pages = "login-pages", setup_users = { admin = "terraform" } }
    sign_outs = [
      { who = "members", asked = "2026-01-01T00:00:00Z" },
      { who = "staff", asked = timeadd(timestamp(), "-23h") },
    ]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = [for key in keys(terraform_data.sign_out) : split(" ", key)[0]] == ["staff"]
    error_message = "an old line runs, or a new one does not"
  }
}

# While the run itself may sign in as a user of the staff organization, turning it off would lock the run out.
run "staff_are_not_signed_out_before_the_run_left_their_organization" {
  command = plan
  variables {
    sign_outs = [{ who = "staff", asked = timeadd(timestamp(), "-1h") }]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  expect_failures = [terraform_data.sign_out]
}

run "only_an_organization_we_know_is_signed_out" {
  command = plan
  variables {
    sign_outs = [{ who = "everyone", asked = "2026-01-01T00:00:00Z" }]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  expect_failures = [var.sign_outs]
}

run "a_name_is_no_recovery" {
  command = plan
  variables {
    recoveries = [{ user = "someone@example.test", do = "unlock", asked = "2026-01-01T00:00:00Z" }]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  expect_failures = [var.recoveries]
}

run "a_day_to_come_is_no_recovery" {
  command = plan
  variables {
    recoveries = [{ user = "999999999999999999", do = "unlock", asked = "2099-01-01T00:00:00Z" }]
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  expect_failures = [var.recoveries]
}

# Period 12162 of two months starts in January 2027: its token outlives it by two periods, and the last one stays.
run "a_machine_users_tokens_overlap" {
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = { for key, token in zitadel_personal_access_token.member_link : key => token.expiration_date } == { "12161" = "2027-05-01T00:00:00Z", "12162" = "2027-07-01T00:00:00Z" }
    error_message = "a member link token does not outlive its period by two"
  }
  assert {
    condition     = toset(keys(zitadel_personal_access_token.instance)) == toset(["admin-12161", "admin-12162", "login-12161", "login-12162"])
    error_message = "the configuration's and the login page's tokens do not overlap"
  }
  assert {
    condition     = length(terraform_data.setup_user_gone) == 0
    error_message = "setup's machine users are deleted before anyone asked"
  }
}

run "a_year_ends_inside_a_tokens_life" {
  command = plan
  variables {
    tokens = { period = 12167, months = 2 }
  }
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = zitadel_personal_access_token.member_link["12167"].expiration_date == "2028-05-01T00:00:00Z"
    error_message = "a token made in November 2027 expires on the wrong day"
  }
}

# The first administrator is let in and given their role; what the console changed after is not this run's to change.
run "the_first_administrator_is_made" {
  command = plan
  override_data {
    target = data.zitadel_human_users.owner_setup
    values = { user_ids = ["999999999999999999"] }
  }
  assert {
    condition     = keys(zitadel_user_grant.staff) == ["owner/access", "owner/platform"] && zitadel_user_grant.staff["owner/platform"].role_keys == toset(["Admin"]) && zitadel_user_grant.staff["owner/access"].role_keys == toset(["staff"])
    error_message = "the file names the first administrator alone: their role and the console"
  }
  assert {
    condition     = zitadel_org_member.staff_rights.roles == toset(["ORG_USER_MANAGER"]) && keys(zitadel_personal_access_token.staff_rights) == ["12161", "12162"]
    error_message = "the console's key manages the staff organization's users and nothing else, and its tokens overlap"
  }
}
