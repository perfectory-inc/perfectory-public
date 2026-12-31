# The Cloudflare deploys' role and the CI-health alarm's role (W123's move off the data host, coordinator 2026-12-02;
# contract ci.cloudflare, ci.alarm). Each is assumed only by the workflows of its own GitHub environment on main, through
# GitHub's OIDC provider (infra/aws-ci-root), with no stored key.
#
# perfectory-ci-cloudflare does what the front door's IAM user perfectory-cdn-apply did (infra/cdn/apply-policy.json,
# read here so the two never differ; that user's key goes once the first CI apply is green), uses the KMS key the edge
# stacks' OpenTofu state is encrypted with (the fixed layer's, infra/aws-ci-root slots.tf, found by its alias), invokes the credential vendor through its by-PNU smoke alias (the vendor's
# grant is the alias's) and tells the alarm topic when an apply fails. perfectory-ci-alarm
# tells the alarm topic, and after a deploy runs the edge probe once and reads which alarms already fired.

locals {
  cloudflare  = local.ci.cloudflare
  alarm       = local.ci.alarm
  alarm_topic = "arn:aws:sns:${local.region}:${local.account}:${local.contract.alarms.topic}"
  vend_alias  = "arn:aws:lambda:${local.region}:${local.account}:function:${local.contract.tags.project}-r2-vend:${local.cloudflare.vend_alias}"
  # The source slots the Workers deploy mints (contract collect.minted_source_secrets), and the staff plane's map-edit
  # writer slot (contract staff.map_edit_write_slot), granted before the console cutover mints it so that the cutover
  # waits on no apply of this stack (W130c).
  minted_slots = distinct(concat([for name, minted in try(local.contract.collect.minted_source_secrets, {}) :
    "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.tags.project}/source/${local.contract.collect.source_secrets[name]}-*"
    ], [
    "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.tags.project}/source/${local.contract.staff.map_edit_write_slot}-*"
  ]))
  # The identity provider's (contract identity.smtp) and any zone of ours, which
  # the inquiry address (member_api.inquiry) may be of. Named before one is used: a release's edge stacks apply beside this
  # one, so a domain named in the same release would be asked for before the role may make it.
  mail_domains = distinct(concat(keys(local.contract.ci.cloudflare.zones), [local.contract.identity.smtp.domain]))
}

# The front door's apply policy, as the IAM user had it.
resource "aws_iam_role_policy" "cloudflare_front_door" {
  name   = "front-door"
  role   = local.cloudflare.role
  policy = file("${path.module}/../../${local.cloudflare.apply_policy}")
}

data "aws_iam_policy_document" "cloudflare" {
  statement {
    sid       = "EncryptTheEdgeStacksState"
    actions   = ["kms:Encrypt", "kms:Decrypt", "kms:GenerateDataKey"]
    resources = [data.aws_kms_alias.edge_state.target_key_arn]
  }
  # The edge stacks' states and locks (contract ci.cloudflare.stacks). No ListBucket, on purpose: S3 then answers a
  # missing state with 403, which OpenTofu stops at, where a 404 would read as a new, empty state (opentofu v1.13.13
  # internal/backend/remote-state/s3/client.go get).
  statement {
    sid       = "KeepTheEdgeStacksStates"
    actions   = ["s3:GetObject", "s3:PutObject", "s3:DeleteObject"]
    resources = [for stack in values(local.cloudflare.stacks) : "${local.state_bucket}/${dirname(stack.state_key)}/*"]
  }
  statement {
    sid       = "AskTheVendorForTheSmokesReadGrant"
    actions   = ["lambda:InvokeFunction"]
    resources = [local.vend_alias]
  }
  statement {
    sid       = "TellTheAlarmTopic"
    actions   = ["sns:Publish"]
    resources = [local.alarm_topic]
  }
  # infra/identity-edge keeps each tunnel's token in its one secret (W130, contract identity.tunnel_secret and
  # staff.tunnel_secret: the identity task's tunnel and the console tunnel the staff task joins): it makes the secret
  # and puts its value, write-only; it never reads a value back (no GetSecretValue).
  statement {
    sid = "KeepTheTunnelSecrets"
    actions = [
      "secretsmanager:CreateSecret",
      "secretsmanager:DeleteSecret",
      "secretsmanager:DescribeSecret",
      "secretsmanager:GetResourcePolicy",
      "secretsmanager:ListSecretVersionIds",
      "secretsmanager:PutSecretValue",
      "secretsmanager:TagResource",
      "secretsmanager:UntagResource",
      "secretsmanager:UpdateSecret",
      "secretsmanager:UpdateSecretVersionStage",
    ]
    resources = [
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.identity.tunnel_secret}-*",
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.staff.tunnel_secret}-*",
      # The data API's tunnel (contract data_api.tunnel_secret; infra/aws data-api.tf injects it).
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.data_api.tunnel_secret}-*",
      # The member API's tunnel (contract member_api.tunnel_secret; infra/aws member-api.tf injects it).
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.member_api.tunnel_secret}-*",
      # The Gongzzang task's tunnel (contract gongzzang_app.tunnel_secret; infra/aws gongzzang.tf injects it).
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.gongzzang_app.tunnel_secret}-*",
      # The listing API's tunnel token (contract
      # listing_api.edge_secret; infra/identity-edge listing-api-edge.tf makes it, write-only; infra/aws listing-api.tf injects it).
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.listing_api.edge_secret}-*",
      # The load test's Access service token to the Gongzzang site (contract gongzzang_app.load_access_secret;
      # infra/identity-edge gongzzang-edge.tf makes it, write-only; only the load role reads it).
      "arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.gongzzang_app.load_access_secret}-*",
    ]
  }
  # The source slots the Workers job mints (contract collect.minted_source_secrets; W135: the map-edit gateway's lane
  # writer token): it makes a value, puts it there and sets it on the Worker that checks it, and after that reads only
  # the slot's current version id (DescribeSecret), never a value. The ceiling's NoWorkloadData forbids that read
  # anyway, as for the identity tunnel secret above. infra/identity-edge mints the API edge's load token
  # (minted_by) as an OpenTofu secret version, write-only, which the provider finds by its version ids (6.72.0
  # secret_version.go findSecretVersionForExistence), never by reading the value; its data source reads the slot's
  # resource policy too (GetResourcePolicy), which is why the 12-19 cloudflare-apply of identity-edge was refused.
  statement {
    sid       = "MintTheSlotsItSets"
    actions   = ["secretsmanager:DescribeSecret", "secretsmanager:GetResourcePolicy", "secretsmanager:ListSecretVersionIds", "secretsmanager:PutSecretValue"]
    resources = local.minted_slots
  }
  # The console's Access signs staff in through the Zitadel (contract staff.access, W130c): infra/identity-edge reads
  # the Access client the identity config task stores and sets it on Access's OIDC identity provider. The one value this
  # role reads; the ceiling's NoWorkloadData excepts this slot alone, and the slot's own policy lets only this role read.
  statement {
    sid       = "ReadTheAccessClient"
    actions   = ["secretsmanager:GetSecretValue"]
    resources = ["arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.contract.staff.access.client_secret}-*"]
  }
  # The API edge knows a partner's key by its SHA-256 and API Gateway id (infra/aws api-keys.tf), one parameter a key.
  statement {
    sid       = "ReadTheKeyHashes"
    actions   = ["ssm:GetParameter"]
    resources = ["arn:aws:ssm:${local.region}:${local.account}:parameter${jsondecode(file("${path.module}/../../config/api-keys.contract.json")).ssm_path}*"]
  }
  # The mail domains: infra/identity-edge keeps each SES domain identity beside the DNS records that verify it, these alone.
  statement {
    sid = "KeepTheMailDomain"
    actions = [
      "ses:CreateEmailIdentity",
      "ses:DeleteEmailIdentity",
      "ses:GetEmailIdentity",
      "ses:ListTagsForResource",
      "ses:PutEmailIdentityDkimAttributes",
      "ses:PutEmailIdentityMailFromAttributes",
      "ses:TagResource",
      "ses:UntagResource",
    ]
    resources = [for domain in local.mail_domains : "arn:aws:ses:${local.region}:${local.account}:identity/${domain}"]
  }
  # The edge stacks' plans validate their policy documents as every plan does (the plan role through ReadOnlyAccess).
  statement {
    sid       = "ValidateThePlansPolicies"
    actions   = ["access-analyzer:ValidatePolicy"]
    resources = ["*"]
  }
}

resource "aws_iam_role_policy" "cloudflare" {
  name   = "edge"
  role   = local.cloudflare.role
  policy = data.aws_iam_policy_document.cloudflare.json
}

data "aws_iam_policy_document" "alarm" {
  statement {
    sid       = "TellTheAlarmTopic"
    actions   = ["sns:Publish"]
    resources = [local.alarm_topic]
  }
  # edge-probe-after-deploy.yml (scripts/ci/edge_probe_after_deploy.py): that one function, and the alarms' state, which
  # DescribeAlarms gives for no narrower resource when it is asked by a name's prefix.
  statement {
    sid       = "RunTheEdgeProbeOnce"
    actions   = ["lambda:InvokeFunction"]
    resources = ["arn:aws:lambda:${local.region}:${local.account}:function:${local.contract.tags.project}-edge-probe"]
  }
  statement {
    sid       = "ReadTheAlarmsState"
    actions   = ["cloudwatch:DescribeAlarms"]
    resources = ["*"]
  }
  # aws-plan.yml's nightly ReadOnlyAccess check (scripts/ci/read_only_drift.py, W133) reads the AWS managed policy the
  # plan and apply roles read through, and nothing else of IAM.
  statement {
    sid       = "ReadTheReadOnlyPolicy"
    actions   = ["iam:GetPolicy", "iam:GetPolicyVersion"]
    resources = [local.ci.read_only.policy]
  }
}

resource "aws_iam_role_policy" "alarm" {
  name   = "alarm"
  role   = local.alarm.role
  policy = data.aws_iam_policy_document.alarm.json
}
