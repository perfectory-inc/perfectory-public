# The Lakekeeper canary's role and its one secret. The canary is a GitHub Actions job of main's
# environment (aws-apply.yml lakekeeper-canary): before Lakekeeper prod changes, it runs the pinned catalog, OpenFGA,
# PostgreSQL and a mock issuer on the runner, created and destroyed with the job, and its warehouse lives under a
# prefix of the dev bucket of its own run. Lakekeeper hands out R2 credentials only from an account token (warehouse
# credential, upstream storage-s3 "Cloudflare R2"), so the job needs the one the owner put for the dev rig: this role
# reads that slot and pulls the image it runs, nothing else, and the slot's own policy lets no one else read it. No other CI role may read a
# secret value (the ceiling's NoWorkloadData leaves only this slot), so it is a role of its own.
#
# The slot was the dev rig's (infra/aws-lakekeeper/warehouse.tf); the rig's retirement took it out of that stack's
# state before the destroy (2026-12-02), this stack adopted it as it was, value
# included (the owner places no new token, owner 2026-12-02), and the fixed layer keeps it now
# (infra/aws-ci-root slots.tf, with the policy that lets only this role read it).

locals {
  canary = local.ci.canary
}

data "aws_iam_policy_document" "canary" {
  statement {
    sid       = "ReadTheCanarysR2Credential"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = [local.canary.secret_arn]
  }

  # The canary runs the reconciler of the image prod is about to run.
  statement {
    sid       = "SignInToTheRegistry"
    actions   = ["ecr:GetAuthorizationToken"]
    resources = ["*"]
  }
  statement {
    sid       = "PullTheCodeLocationImage"
    actions   = ["ecr:BatchGetImage", "ecr:GetDownloadUrlForLayer"]
    resources = ["arn:aws:ecr:${local.region}:${local.account}:repository/${local.ci.images.repository_prefix}code-location"]
  }
}

resource "aws_iam_role_policy" "canary" {
  name   = "canary"
  role   = local.canary.role
  policy = data.aws_iam_policy_document.canary.json
}
