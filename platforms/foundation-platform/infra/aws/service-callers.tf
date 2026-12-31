# Which of our services calls which: each says so once, in its own service.json `calls`, with the most seconds one answer may
# take where it asks through service-shell outward.rs. From it come the ports open to
# it inside the VPC (internal-apis.tf) and, for a service that knows its callers by their role, the token the caller's
# role may ask AWS for and the list the called service checks it against (service-shell access.rs Service). A line with a
# dot is a host outside the VPC, by its name; none of these is made from it.

locals {
  # Each service's name, its key in the contract, and the role its task runs as.
  our_services = {
    gongzzang-web = { key = "gongzzang_app", calls = keys(jsondecode(file("${path.module}/../../../../products/gongzzang/apps/web/service.json")).calls), role = aws_iam_role.gongzzang }
    listing-api   = { key = "listing_api", calls = keys(jsondecode(file("${path.module}/../../services/foundation-listing-api/service.json")).calls), role = aws_iam_role.listing_api }
    member-api    = { key = "member_api", calls = keys(jsondecode(file("${path.module}/../../services/foundation-member-api/service.json")).calls), role = aws_iam_role.member_api }
  }
  # The member API's routes for one service alone (services/foundation-member-api src/routes.rs).
  member_callers = { for name, service in local.our_services : name => service.role if contains(service.calls, "member-api") }
}

# This account's issuer of role tokens (infra/aws-ci-root role-tokens.tf turns it on).
data "aws_iam_outbound_web_identity_federation" "account" {}

# A caller's role asks AWS for a token that says who it is to the member API alone, for five minutes at most.
data "aws_iam_policy_document" "member_caller" {
  statement {
    sid       = "ShowTheMemberApiItsRole"
    actions   = ["sts:GetWebIdentityToken"]
    resources = ["*"]
    condition {
      test     = "ForAllValues:StringEquals"
      variable = "sts:IdentityTokenAudience"
      values   = ["member-api"]
    }
    # ForAllValues holds of a request that names no audience too.
    condition {
      test     = "Null"
      variable = "sts:IdentityTokenAudience"
      values   = ["false"]
    }
    condition {
      test     = "NumericLessThanEquals"
      variable = "sts:DurationSeconds"
      values   = ["300"]
    }
  }
}

resource "aws_iam_role_policy" "member_caller" {
  for_each = local.member_callers
  name     = "member-caller"
  role     = each.value.id
  policy   = data.aws_iam_policy_document.member_caller.json
}
