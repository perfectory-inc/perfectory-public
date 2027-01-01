# What this layer makes and what it decides: the real provider plans it with made-up credentials and no call, so a policy
# is read as AWS would be sent it, whatever names and locals wrote it.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}

# Named as AWS names them: policies and roles are given these.
override_resource {
  target = aws_iam_policy.ceiling
  values = { arn = "arn:aws:iam::000000000000:policy/perfectory-ci-root/perfectory-ci-ceiling" }
}
override_resource {
  target = aws_iam_policy.workload_boundary
  values = { arn = "arn:aws:iam::000000000000:policy/perfectory-ci/perfectory-ci-workload-boundary" }
}
override_resource {
  target = aws_iam_openid_connect_provider.github
  values = { arn = "arn:aws:iam::000000000000:oidc-provider/token.actions.githubusercontent.com" }
}
override_resource {
  target = aws_iam_role.check_runner
  values = { arn = "arn:aws:iam::000000000000:role/perfectory-ci-root/perfectory-check-runner" }
}
override_resource {
  target = aws_codeconnections_connection.check_runner
  values = { arn = "arn:aws:codeconnections:ap-northeast-2:000000000000:connection/made", connection_status = "AVAILABLE" }
}
override_resource {
  target = aws_kms_key.edge_state
  values = { arn = "arn:aws:kms:ap-northeast-2:000000000000:key/edge", key_id = "edge" }
}
override_resource {
  target = aws_kms_key.mail_state
  values = { arn = "arn:aws:kms:ap-northeast-2:000000000000:key/mail", key_id = "mail" }
}
override_resource {
  target = aws_secretsmanager_secret.canary_r2
  values = { arn = "arn:aws:secretsmanager:ap-northeast-2:000000000000:secret:canary-AbCdEf" }
}
override_resource {
  target = aws_iam_policy.ai_node
  values = { arn = "arn:aws:iam::000000000000:policy/made/ai_node" }
}
override_resource {
  target = aws_iam_policy.ai_node_guard
  values = { arn = "arn:aws:iam::000000000000:policy/made/ai_node_guard" }
}
override_resource {
  target = aws_iam_policy.check_guard
  values = { arn = "arn:aws:iam::000000000000:policy/made/check_guard" }
}
override_resource {
  target = aws_iam_policy.check_runner
  values = { arn = "arn:aws:iam::000000000000:policy/made/check_runner" }
}
override_resource {
  target = aws_iam_policy.deployer_guard
  values = { arn = "arn:aws:iam::000000000000:policy/made/deployer_guard" }
}
override_resource {
  target = aws_iam_policy.iam
  values = { arn = "arn:aws:iam::000000000000:policy/made/iam" }
}
override_resource {
  target = aws_iam_policy.reads
  values = { arn = "arn:aws:iam::000000000000:policy/made/reads" }
}
override_resource {
  target = aws_iam_policy.records_lift
  values = { arn = "arn:aws:iam::000000000000:policy/made/records_lift" }
}
override_resource {
  target = aws_iam_policy.say
  values = { arn = "arn:aws:iam::000000000000:policy/made/say" }
}
override_resource {
  target = aws_s3_bucket.kept_static
  values = { arn = "arn:aws:s3:::perfectory-platform-web-static" }
}

# A policy that names a resource still to be made is not rendered by a plan. So what policies name is made first: each is
# overridden above, and AWS is asked nothing.
run "what_the_policies_name" {
  command = apply
  plan_options {
    target = [
      aws_iam_policy.ceiling, aws_iam_openid_connect_provider.github, aws_codeconnections_connection.check_runner, aws_s3_bucket.kept_static,
    ]
  }
}

run "the_fixed_layer" {
  command = plan

  # Who the roles are and who may assume them.

  assert {
    condition = {
      for name, role in merge(aws_iam_role.deployer, {
        plan  = aws_iam_role.plan, apply = aws_iam_role.apply, canary = aws_iam_role.canary, cloudflare = aws_iam_role.cloudflare, alarm = aws_iam_role.alarm,
        audit = aws_iam_role.audit, check = aws_iam_role.check, images = aws_iam_role.images, iam = aws_iam_role.iam, runner = aws_iam_role.check_runner, node = aws_iam_role.ai_node,
        say   = aws_iam_role.say, lift = aws_iam_role.records_lift,
      }) : name => "${role.path}${role.name} under ${role.permissions_boundary}, ${coalesce(role.max_session_duration, 3600) / 60} minutes"
      } == {
      plan       = "/perfectory-ci/perfectory-ci-plan under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      apply      = "/perfectory-ci/perfectory-ci-apply under ${aws_iam_policy.ceiling.arn}, 240 minutes"
      canary     = "/perfectory-ci/perfectory-ci-lakekeeper-canary under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      cloudflare = "/perfectory-ci/perfectory-ci-cloudflare under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      alarm      = "/perfectory-ci/perfectory-ci-alarm under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      audit      = "/perfectory-ci/perfectory-ci-audit under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      check      = "/perfectory-ci/perfectory-ci-check under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      images     = "/perfectory-ci/perfectory-ci-images under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      base       = "/perfectory-ci/perfectory-ci-base under ${aws_iam_policy.ceiling.arn}, 240 minutes"
      members    = "/perfectory-ci/perfectory-ci-members under ${aws_iam_policy.ceiling.arn}, 240 minutes"
      iam        = "/perfectory-ci-root/perfectory-ci-iam under ${aws_iam_policy.ceiling.arn}, 60 minutes"
      runner     = "/perfectory-ci-root/perfectory-check-runner under ${aws_iam_policy.workload_boundary.arn}, 60 minutes"
      node       = "/perfectory-ai-node/perfectory-ai-node under ${aws_iam_policy.workload_boundary.arn}, 60 minutes"
      say        = "/perfectory-ci-root/perfectory-say under ${aws_iam_policy.workload_boundary.arn}, 60 minutes"
      lift       = "/perfectory-ci-root/perfectory-records-lift under ${aws_iam_policy.workload_boundary.arn}, 60 minutes"
    }
    error_message = "A role is not where this layer keeps it, not under its boundary or held for longer."
  }

  # One subject a role: an environment of its own on main, and the plan role a worker branch or the merge queue besides.
  assert {
    condition = {
      for name, role in merge(aws_iam_role.deployer, {
        plan  = aws_iam_role.plan, apply = aws_iam_role.apply, canary = aws_iam_role.canary, cloudflare = aws_iam_role.cloudflare, alarm = aws_iam_role.alarm,
        audit = aws_iam_role.audit, check = aws_iam_role.check, images = aws_iam_role.images, iam = aws_iam_role.iam,
      }) : name => jsondecode(role.assume_role_policy).Statement
      } == {
      for name, trusted in {
        plan = [
          { StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-platform-prod" } },
          { StringEquals = {}, StringLike = { sub = [
            "repo:perfectory-inc@306911903/perfectory-public@1309434805:ref:refs/heads/w/*",
            "repo:perfectory-inc@306911903/perfectory-public@1309434805:ref:refs/heads/gh-readonly-queue/main/*",
          ] } },
        ]
        apply      = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-platform-prod" } }]
        canary     = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-platform-prod" } }]
        cloudflare = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:cloudflare-prod" } }]
        alarm      = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:ci-alarm" } }]
        audit      = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:audit-events" } }]
        iam        = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-ci-iam" } }]
        check      = [{ StringEquals = { sub = "repo:perfectory-inc@306911903/perfectory-ops@1421644466:ref:refs/heads/main" } }]
        # An image build runs the packages it installs: its environment is none a deploy role trusts, its file the release's alone.
        images = [{ StringEquals = {
          sub              = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:ci-cache-write"
          job_workflow_ref = "perfectory-inc/perfectory-public/.github/workflows/release.yml@refs/heads/main"
        } }]
        base = [{ StringEquals = {
          sub              = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-base-prod"
          job_workflow_ref = "perfectory-inc/perfectory-public/.github/workflows/aws-apply.yml@refs/heads/main"
        } }]
        members = [{ StringEquals = {
          sub              = "repo:perfectory-inc@306911903/perfectory-public@1309434805:environment:aws-members-prod"
          job_workflow_ref = "perfectory-inc/perfectory-public/.github/workflows/aws-apply.yml@refs/heads/main"
        } }]
        } : name => [for each in trusted : {
          Effect    = "Allow"
          Action    = "sts:AssumeRoleWithWebIdentity"
          Principal = { Federated = aws_iam_openid_connect_provider.github.arn }
          Condition = { for test, claims in each : test => {
            for claim, value in merge(claims, test == "StringEquals" ? { aud = "sts.amazonaws.com" } : {}) : "token.actions.githubusercontent.com:${claim}" => value
          } }
      }]
    }
    error_message = "A CI role trusts a token it did not."
  }

  assert {
    condition = [jsondecode(aws_iam_role.ai_node.assume_role_policy).Statement, jsondecode(aws_iam_role.check_runner.assume_role_policy).Statement] == [
      [{ Effect = "Allow", Action = "sts:AssumeRole", Principal = { Service = "ssm.amazonaws.com" }, Condition = {
        StringEquals = { "aws:SourceAccount" = local.account }, ArnEquals = { "aws:SourceArn" = "arn:aws:ssm:ap-northeast-2:${local.account}:*" }
      } }],
      [{ Effect = "Allow", Action = "sts:AssumeRole", Principal = { Service = "codebuild.amazonaws.com" }, Condition = {
        StringEquals = { "aws:SourceAccount" = local.account }, ArnEquals = { "aws:SourceArn" = "arn:aws:codebuild:ap-northeast-2:${local.account}:project/perfectory-check-runner" }
      } }],
    ]
    error_message = "The AI node's role or the check runner's is assumed by more than its one service for this account."
  }

  assert {
    condition     = [aws_iam_openid_connect_provider.github.url, aws_iam_openid_connect_provider.github.client_id_list] == ["https://token.actions.githubusercontent.com", toset(["sts.amazonaws.com"])]
    error_message = "The account trusts another token issuer or audience."
  }

  # What each role carries, and that the policies are this layer's (the IAM pipeline detaches none under its path).

  assert {
    condition = {
      for key, each in merge(
        { for role, each in aws_iam_role_policy_attachment.ai_node_guard : "guard ${role}" => each },
        { for role, each in aws_iam_role_policy_attachment.deployer_guard : "deployer guard ${role}" => each },
        aws_iam_role_policy_attachment.reads,
        {
          iam         = aws_iam_role_policy_attachment.iam, node = aws_iam_role_policy_attachment.ai_node, runner = aws_iam_role_policy_attachment.check_runner,
          check-guard = aws_iam_role_policy_attachment.check_guard
        },
      ) : key => "${each.role} ${each.policy_arn}"
      } == merge(
      { for role in ["plan", "apply", "lakekeeper-canary", "cloudflare", "alarm", "audit", "check", "images", "iam", "base", "members"] :
      "guard ${trimprefix(role, "lakekeeper-")}" => "perfectory-ci-${role} ${aws_iam_policy.ai_node_guard.arn}" },
      { for role in ["apply", "base", "members"] : "deployer guard ${role}" => "perfectory-ci-${role} ${aws_iam_policy.deployer_guard[role].arn}" },
      { for role in ["plan", "apply", "iam", "base", "members"] : "${role}-read-only" => "perfectory-ci-${role} arn:aws:iam::aws:policy/ReadOnlyAccess" },
      { for role in ["plan", "apply", "iam", "base", "members"] : "${role}-reads" => "perfectory-ci-${role} ${aws_iam_policy.reads.arn}" },
      {
        iam         = "perfectory-ci-iam ${aws_iam_policy.iam.arn}"
        node        = "perfectory-ai-node ${aws_iam_policy.ai_node.arn}"
        runner      = "perfectory-check-runner ${aws_iam_policy.check_runner.arn}"
        check-guard = "perfectory-ci-check ${aws_iam_policy.check_guard.arn}"
      },
    )
    error_message = "A role lost a guard or its reads, or carries another role's policy."
  }

  assert {
    condition = { for policy in concat(values(aws_iam_policy.deployer_guard), [
      aws_iam_policy.ceiling, aws_iam_policy.workload_boundary, aws_iam_policy.ai_node_guard, aws_iam_policy.check_guard, aws_iam_policy.check_runner, aws_iam_policy.iam, aws_iam_policy.reads, aws_iam_policy.ai_node,
      ]) : policy.name => policy.path } == {
      perfectory-ci-ceiling            = "/perfectory-ci-root/"
      perfectory-ci-workload-boundary  = "/perfectory-ci/"
      perfectory-ci-root-ai-node-guard = "/perfectory-ci-root/"
      perfectory-ci-root-check-guard   = "/perfectory-ci-root/"
      perfectory-ci-root-check-runner  = "/perfectory-ci-root/"
      perfectory-ci-root-apply-guard   = "/perfectory-ci-root/"
      perfectory-ci-root-base-guard    = "/perfectory-ci-root/"
      perfectory-ci-root-members-guard = "/perfectory-ci-root/"
      perfectory-ci-root-reads         = "/perfectory-ci-root/"
      perfectory-ci-iam                = "/perfectory-ci-root/"
      perfectory-ai-node               = "/perfectory-ai-node/"
    }
    error_message = "A policy of this layer moved to where a CI role may change it."
  }

  # The two keys and the canary's slot.

  assert {
    condition = [aws_kms_key.edge_state.enable_key_rotation, aws_kms_alias.edge_state.name, jsondecode(aws_kms_key.edge_state.policy).Statement] == [true, "alias/perfectory-edge-state", [
      { Sid = "TheAccountsIamUsesTheKey", Effect = "Allow", Action = "kms:*", Resource = "*", Principal = { AWS = "arn:aws:iam::${local.account}:root" } },
    ]]
    error_message = "The edge states' key: AWS's default policy alone, rotated, under the alias the edge stacks name."
  }

  assert {
    condition = [aws_kms_key.mail_state.enable_key_rotation, aws_kms_alias.mail_state.name, aws_kms_alias.sso_secrets_state.name, jsondecode(aws_kms_key.mail_state.policy).Statement] == [
      true, "alias/perfectory-mail-state", "alias/perfectory-sso-secrets-state", [
        { Sid = "TheAccountsIamUsesTheKey", Effect = "Allow", Action = "kms:*", Resource = "*", Principal = { AWS = "arn:aws:iam::${local.account}:root" } },
        { Sid = "OnlyPeopleUseTheKey", Effect = "Deny", Action = ["kms:ReEncrypt*", "kms:GenerateDataKey*", "kms:Encrypt", "kms:Decrypt"], Resource = "*", Principal = "*", Condition = { ArnNotLike = { "aws:PrincipalArn" = [
          "arn:aws:iam::${local.account}:root",
          "arn:aws:iam::${local.account}:role/OrganizationAccountAccessRole",
          "arn:aws:iam::${local.account}:role/aws-reserved/sso.amazonaws.com/*",
        ] } } },
    ]]
    error_message = "Someone besides the account's people may open the state that holds the mail stack's secret."
  }

  assert {
    condition = [aws_secretsmanager_secret.canary_r2.name, aws_secretsmanager_secret_policy.canary_r2.block_public_policy, jsondecode(aws_secretsmanager_secret_policy.canary_r2.policy).Statement] == [
      "perfectory-lakekeeper-dev/r2-warehouse-credential", true, [
        { Sid = "OnlyTheCanaryReads", Effect = "Deny", Action = "secretsmanager:GetSecretValue", Resource = "*", Principal = "*", Condition = {
          ArnNotEquals = { "aws:PrincipalArn" = "arn:aws:iam::${local.account}:role/perfectory-ci/perfectory-ci-lakekeeper-canary" }
        } },
    ]]
    error_message = "Someone besides the canary role may read its slot."
  }

  # The buckets.

  assert {
    condition = { for bucket, each in merge(aws_s3_bucket_policy.tls_only, {
      (local.contract.trail.bucket)                     = aws_s3_bucket_policy.trail
      (local.contract.member_api.contact_keys.bucket)   = aws_s3_bucket_policy.member_keys_guard
      (local.contract.gongzzang_app.kept_static.bucket) = aws_s3_bucket_policy.kept_static
      (local.contract.says.bucket)                      = aws_s3_bucket_policy.said
      }) : bucket => [for statement in jsondecode(each.policy).Statement : { for key, value in statement : key => value if key != "Sid" } if can(statement.Condition.Bool)] } == {
      for bucket in [
        local.contract.audit.bucket, local.contract.checks.load.results.bucket, local.contract.collect.work_store.bucket, local.contract.customer_photos.copy_bucket,
        local.contract.member_api.inquiry.bucket, local.contract.member_api.papers.bucket, local.contract.trail.bucket, local.contract.member_api.contact_keys.bucket,
        local.contract.gongzzang_app.kept_static.bucket, "foundation-platform-lakehouse-prod", local.contract.says.bucket,
        ] : bucket => [{
          Effect    = "Deny", Action = "s3:*", Principal = "*", Resource = ["arn:aws:s3:::${bucket}/*", "arn:aws:s3:::${bucket}"]
          Condition = { Bool = { "aws:SecureTransport" = "false" } }
      }]
    }
    error_message = "A bucket answers a call without TLS."
  }

  assert {
    condition = {
      web  = [for each in jsondecode(aws_s3_bucket_policy.kept_static.policy).Statement : each if !can(each.Condition.Bool)]
      keys = [for each in jsondecode(aws_s3_bucket_policy.member_keys_guard.policy).Statement : each if !can(each.Condition.Bool)]
      } == {
      web = [{
        Sid       = "TheFrontReadsTheFiles", Effect = "Allow", Action = "s3:GetObject", Resource = "arn:aws:s3:::perfectory-platform-web-static/_next/static/*"
        Principal = { Service = "cloudfront.amazonaws.com" }, Condition = { ArnLike = { "aws:SourceArn" = "arn:aws:cloudfront::${local.account}:distribution/*" } }
      }]
      keys = [
        { Sid = "OnlyTheErasureRunDeletesAKey", Effect = "Deny", Action = "s3:DeleteObject", Principal = "*", Resource = "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}/*", Condition = {
          ArnNotEquals = { "aws:PrincipalArn" = [
            "arn:aws:iam::${local.account}:role/perfectory-platform/run/perfectory-platform-privacy-erase",
            "arn:aws:iam::${local.account}:role/perfectory-platform/run/members/perfectory-platform-privacy-erase",
          ] }
        } },
        { Sid = "NoKeyVersionOrTheBucketGoesByHand", Effect = "Deny", Action = ["s3:DeleteObjectVersion", "s3:DeleteBucket"], Principal = "*", Resource = [
          "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}/*", "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}",
        ] },
      ]
    }
    error_message = "The web's files are read by more than our fronts, or a member's key is deleted by more than the erasure run."
  }

  assert {
    condition = {
      policy = [for each in jsondecode(aws_s3_bucket_policy.trail.policy).Statement : each if !can(each.Condition.Bool)]
      closed = [for each in [aws_s3_bucket_public_access_block.trail, aws_s3_bucket_public_access_block.kept_static, aws_s3_bucket_public_access_block.member_papers] :
      each.block_public_acls && each.block_public_policy && each.ignore_public_acls && each.restrict_public_buckets]
      kept      = [for each in aws_s3_bucket_lifecycle_configuration.trail.rule : [each.status, each.expiration[0].days, each.noncurrent_version_expiration[0].noncurrent_days, length(each.transition)]]
      encrypted = [for each in aws_s3_bucket_server_side_encryption_configuration.trail.rule : each.apply_server_side_encryption_by_default[0].sse_algorithm]
      versions  = aws_s3_bucket_versioning.trail.versioning_configuration[0].status
      } == {
      policy = [
        { Sid = "CloudTrailChecksTheAcl", Effect = "Allow", Action = "s3:GetBucketAcl", Principal = { Service = "cloudtrail.amazonaws.com" }, Resource = "arn:aws:s3:::${local.contract.trail.bucket}",
        Condition = { StringEquals = { "aws:SourceArn" = "arn:aws:cloudtrail:ap-northeast-2:${local.account}:trail/perfectory-platform-management" } } },
        { Sid = "CloudTrailWritesThisAccountsLogs", Effect = "Allow", Action = "s3:PutObject", Principal = { Service = "cloudtrail.amazonaws.com" }, Resource = "arn:aws:s3:::${local.contract.trail.bucket}/AWSLogs/${local.account}/*",
        Condition = { StringEquals = { "aws:SourceArn" = "arn:aws:cloudtrail:ap-northeast-2:${local.account}:trail/perfectory-platform-management" } } },
      ]
      closed    = [true, true, true]
      kept      = [["Enabled", 365, 30, 0]]
      encrypted = ["AES256"]
      versions  = "Enabled"
    }
    error_message = "The trail's bucket takes another writer, keeps a log file for less than a year, moves one at a cost or stands open."
  }

  # The tables' home: what was deleted comes back for seven days, as a dropped table does.
  assert {
    condition = {
      closed   = [for each in [aws_s3_bucket_public_access_block.tables] : each.block_public_acls && each.block_public_policy && each.ignore_public_acls && each.restrict_public_buckets]
      versions = aws_s3_bucket_versioning.tables.versioning_configuration[0].status
      kept = [for each in aws_s3_bucket_lifecycle_configuration.tables.rule : [
        each.status, each.expiration[0].expired_object_delete_marker, each.noncurrent_version_expiration[0].noncurrent_days,
        each.abort_incomplete_multipart_upload[0].days_after_initiation, length(each.transition),
      ]]
      databases = keys(aws_glue_catalog_database.tables)
      } == {
      closed    = [true]
      versions  = "Enabled"
      kept      = [["Enabled", true, 7, 7, 0]]
      databases = ["gold", "silver"]
    }
    error_message = "The tables' bucket stands open, does not keep a deleted file for seven days, or misses a namespace."
  }

  # What was said to production: a name is written once, kept its days, and ended sooner by one role, which a person assumes.
  assert {
    condition = jsonencode({
      policy = [for each in jsondecode(aws_s3_bucket_policy.said.policy).Statement : each if !can(each.Condition.Bool)]
      closed = [for each in [aws_s3_bucket_public_access_block.said] : each.block_public_acls && each.block_public_policy && each.ignore_public_acls && each.restrict_public_buckets]
      locked = [aws_s3_bucket.said.object_lock_enabled, aws_s3_bucket_versioning.said.versioning_configuration[0].status, [for each in aws_s3_bucket_object_lock_configuration.said.rule : each.default_retention[0].mode], [for each in aws_s3_bucket_object_lock_configuration.said.rule : each.default_retention[0].days]]
      lifted = jsondecode(aws_iam_role.records_lift.assume_role_policy).Statement
      said   = jsondecode(aws_iam_role.say.assume_role_policy).Statement
      }) == jsonencode({
      policy = [
        { Sid = "ANameIsWrittenOnce", Effect = "Deny", Action = "s3:PutObject", Principal = "*", Resource = "arn:aws:s3:::${local.contract.says.bucket}/*", Condition = { Null = { "s3:if-none-match" = "true" } } },
        { Sid = "OnlyItsWritersWriteMoved", Effect = "Deny", Action = "s3:PutObject", Principal = "*", Resource = "arn:aws:s3:::${local.contract.says.bucket}/moved/*",
        Condition = { ArnNotLike = { "aws:PrincipalArn" = concat(["arn:aws:iam::${local.account}:role/perfectory-ci/perfectory-ci-apply"], [for each in local.contract.account.people : "arn:aws:iam::${local.account}:${each}"]) } } },
        { Sid = "OnlyItsWritersWriteSaid", Effect = "Deny", Action = "s3:PutObject", Principal = "*", Resource = "arn:aws:s3:::${local.contract.says.bucket}/said/*",
        Condition = { ArnNotLike = { "aws:PrincipalArn" = [for word in ["back", "close", "open", "sign_out", "start", "stop"] : "arn:aws:iam::${local.account}:role/perfectory-platform-say-${word}-launcher"] } } },
        { Sid = "OnlyAPersonSetsTheBucket", Effect = "Deny", Action = ["s3:PutReplicationConfiguration", "s3:PutLifecycleConfiguration", "s3:PutEncryptionConfiguration", "s3:PutBucket*", "s3:DeleteBucket*"], Principal = "*", Resource = "arn:aws:s3:::${local.contract.says.bucket}",
        Condition = { ArnNotLike = { "aws:PrincipalArn" = [for each in local.contract.account.people : "arn:aws:iam::${local.account}:${each}"] } } },
        { Sid = "OneRoleEndsARecord", Effect = "Deny", Action = ["s3:PutObjectRetention", "s3:DeleteObjectVersion", "s3:DeleteObject", "s3:BypassGovernanceRetention"], Principal = "*", Resource = "arn:aws:s3:::${local.contract.says.bucket}/*",
        Condition = { ArnNotEquals = { "aws:PrincipalArn" = "arn:aws:iam::${local.account}:role/perfectory-ci-root/perfectory-records-lift" } } },
      ]
      closed = [true]
      locked = [true, "Enabled", ["GOVERNANCE"], [1096]]
      lifted = [{ Effect = "Allow", Action = "sts:AssumeRole", Principal = { AWS = "arn:aws:iam::${local.account}:root" }, Condition = { ArnLike = { "aws:PrincipalArn" = [for each in local.contract.account.people : "arn:aws:iam::${local.account}:${each}"] } } }]
      said = [{ Effect = "Allow", Action = "sts:AssumeRoleWithWebIdentity", Principal = { Federated = aws_iam_openid_connect_provider.github.arn }, Condition = { StringEquals = {
        "token.actions.githubusercontent.com:aud"              = "sts.amazonaws.com"
        "token.actions.githubusercontent.com:sub"              = "repo:perfectory-inc@306911903/perfectory-ops@1421644466:ref:refs/heads/main"
        "token.actions.githubusercontent.com:job_workflow_ref" = "perfectory-inc/perfectory-ops/.github/workflows/say.yml@refs/heads/main"
      } } }]
    })
    error_message = "A record of what was said may be written over, ended by another or sooner, or a word said by another workflow."
  }

  # Data events are paid per event: the buckets of what members gave us, and no other.
  assert {
    condition = [
      aws_cloudtrail.management.name, aws_cloudtrail.management.is_multi_region_trail, aws_cloudtrail.management.include_global_service_events,
      aws_cloudtrail.management.enable_log_file_validation, aws_cloudtrail.management.enable_logging, length(aws_cloudtrail.management.advanced_event_selector),
      [for each in aws_cloudtrail.management.event_selector : [each.read_write_type, each.include_management_events, [for data in each.data_resource : [data.type, data.values]]]],
      ] == ["perfectory-platform-management", true, true, true, true, 0, [["All", true, [["AWS::S3::Object", tolist([
        "arn:aws:s3:::${local.contract.customer_photos.copy_bucket}/", "arn:aws:s3:::${local.contract.member_api.contact_keys.bucket}/",
        "arn:aws:s3:::${local.contract.member_api.inquiry.bucket}/", "arn:aws:s3:::${local.contract.member_api.papers.bucket}/",
    ])]]]]]
    error_message = "The trail misses a management event, or pays for another bucket's objects."
  }

  # The production checks' runner.

  assert {
    condition = jsonencode([for each in aws_codebuild_project.check_runner : [
      each.environment[*].type, each.environment[*].compute_type, each.environment[*].image, each.environment[*].privileged_mode, each.artifacts[*].type,
      each.queued_timeout, each.concurrent_build_limit, length(each.vpc_config), length(each.cache), length(each.secondary_sources), length(each.file_system_locations),
      each.source[*].type, each.source[*].location, each.source[0].auth[*].type, each.source[0].auth[*].resource,
      ]]) == jsonencode([[
      ["ARM_CONTAINER"], ["BUILD_GENERAL1_SMALL"], ["aws/codebuild/amazonlinux-aarch64-standard:3.0"], [false], ["NO_ARTIFACTS"],
      60, null, 0, 0, 0, 0,
      ["GITHUB"], ["https://github.com/perfectory-inc/perfectory-ops.git"], ["CODECONNECTIONS"], [aws_codeconnections_connection.check_runner.arn],
    ]])
    error_message = "The runner is another size, holds more than one job's container, or builds another repository."
  }

  assert {
    condition = [aws_codeconnections_connection.check_runner.provider_type, [for each in aws_codebuild_webhook.check_runner : [
      length(each.scope_configuration), [for group in each.filter_group : { for filter in group.filter : filter.type => filter.pattern }]
    ]]] == ["GitHub", [[0, [{ EVENT = "WORKFLOW_JOB_QUEUED", WORKFLOW_NAME = "^prod-check$" }]]]]
    error_message = "Something besides a queued prod-check job of the one repository starts a build."
  }

  # The AI node's one document: a commit of main and nothing else is checked out and run.
  assert {
    condition = [
      aws_ssm_document.ai_node_converge.name, aws_ssm_document.ai_node_converge.document_type, jsondecode(aws_ssm_document.ai_node_converge.content).parameters.commit.allowedPattern,
      can(regex(join("(?s).*", [
        "\ncommit='\\{\\{ commit \\}\\}'\n", "'\\+refs/heads/main:refs/remotes/origin/main'",
        "\nif ! git -C \"\\$checkout\" merge-base --is-ancestor \"\\$commit\" refs/remotes/origin/main; then\n[^\n]*\n  exit 1\nfi\n",
        " checkout -q --force \"\\$commit\"\nexec ansible-playbook [^\n]* \"\\$checkout/platforms/intelligence-platform/infra/ai-node/site.yml\"",
      ]), join("\n", jsondecode(aws_ssm_document.ai_node_converge.content).mainSteps[0].inputs.runCommand))),
      length(regexall("checkout -q", join("\n", jsondecode(aws_ssm_document.ai_node_converge.content).mainSteps[0].inputs.runCommand))),
    ] == ["perfectory-ai-node-converge", "Command", "^[0-9a-f]{40}$", true, 1]
    error_message = "The node may run what is not a commit of main."
  }

  # Each policy's grants whole, and all that a refusal leaves out: a call that is no read, a resource, a role. The
  # decisions below ask for some of each; a list that grows is seen here.
  assert {
    condition = { for who, statements in {
      ceiling  = jsondecode(aws_iam_policy.ceiling.policy).Statement
      boundary = jsondecode(aws_iam_policy.workload_boundary.policy).Statement
      guard    = jsondecode(aws_iam_policy.ai_node_guard.policy).Statement
      apply    = jsondecode(aws_iam_policy.deployer_guard["apply"].policy).Statement
      base     = jsondecode(aws_iam_policy.deployer_guard["base"].policy).Statement
      members  = jsondecode(aws_iam_policy.deployer_guard["members"].policy).Statement
      reads    = jsondecode(aws_iam_policy.reads.policy).Statement
      check    = jsondecode(aws_iam_policy.check_guard.policy).Statement
      runner   = jsondecode(aws_iam_policy.check_runner.policy).Statement
      iam      = jsondecode(aws_iam_policy.iam.policy).Statement
      node     = jsondecode(aws_iam_policy.ai_node.policy).Statement
      lift     = jsondecode(aws_iam_policy.records_lift.policy).Statement
      say      = jsondecode(aws_iam_policy.say.policy).Statement
      } : who => {
      grants = [for each in statements : { for key, value in each : key => value if !contains(["Sid", "Effect"], key) } if each.Effect == "Allow"]
      leaves_out = { for sid, left in { for each in statements : each.Sid => concat(
        [for call in flatten([try(each.NotAction, [])]) : call if !can(regex("^[a-z0-9-]+:(Describe|Get|List)", call))], flatten([try(each.NotResource, [])]),
        flatten([for test, keys in try(each.Condition, {}) : [for key, values in keys : values if key == "aws:PrincipalArn"]]),
      ) if each.Effect == "Deny" } : sid => left if length(left) > 0 }
      } } == {
      ceiling = {
        grants = [
          { Action = "*", Resource = "*" },
        ]
        leaves_out = {
          IamWritesOnlyOnTheManagedNames         = ["arn:aws:iam::${local.account}:role/perfectory-platform/*", "arn:aws:iam::${local.account}:role/perfectory-platform-*", "arn:aws:iam::${local.account}:role/perfectory-lakekeeper/*", "arn:aws:iam::${local.account}:role/perfectory-lakekeeper-*", "arn:aws:iam::${local.account}:role/perfectory-ci/*", "arn:aws:iam::${local.account}:role/aws-service-role/*", "arn:aws:iam::${local.account}:policy/perfectory-platform-*", "arn:aws:iam::${local.account}:policy/perfectory-lakekeeper-*", "arn:aws:iam::${local.account}:policy/perfectory-ci/*", "arn:aws:iam::${local.account}:instance-profile/perfectory-platform-*", "arn:aws:iam::${local.account}:instance-profile/perfectory-lakekeeper-*"]
          NeverTheRoot                           = ["kms:GenerateDataKey*", "kms:Encrypt", "kms:Decrypt"]
          NoWorkloadData                         = ["arn:aws:secretsmanager:ap-northeast-2:${local.account}:secret:perfectory-platform/access-oidc-client-*", aws_secretsmanager_secret.canary_r2.arn]
          OnlyTheIamPipelineChangesTheCi         = ["arn:aws:iam::${local.account}:role/perfectory-ci-root/perfectory-ci-iam"]
          OtherRolesOnlyUnderTheWorkloadBoundary = ["arn:aws:iam::${local.account}:role/perfectory-ci/*"]
        }
      }
      boundary = {
        grants = [
          { Action = "*", Resource = "*" },
        ]
        leaves_out = {
          ADeployersRolesAreHandedOnByItsRoles = ["arn:aws:iam::${local.account}:role/perfectory-platform/base/*", "arn:aws:iam::${local.account}:role/perfectory-platform/members/*", "arn:aws:iam::${local.account}:role/perfectory-platform/run/members/*"]
          ADeployersSecretsAndKeysAreItsRoles  = ["arn:aws:iam::${local.account}:role/perfectory-platform/base/*", "arn:aws:iam::${local.account}:role/perfectory-platform/members/*", "arn:aws:iam::${local.account}:role/perfectory-platform/run/members/*"]
          AKeptDatabaseStays                   = ["arn:aws:iam::${local.account}:role/perfectory-platform-backup"]
          NeverTheCheckRunner                  = ["arn:aws:iam::${local.account}:role/perfectory-ci-root/perfectory-check-runner"]
          NeverTheCheckRunnersLog              = ["arn:aws:iam::${local.account}:role/perfectory-ci-root/perfectory-check-runner"]
        }
      }
      guard = {
        grants = []
        leaves_out = {
          AnAssociationRunsOnlyTheAiNodesDocument = ["arn:aws:ssm:ap-northeast-2:${local.account}:managed-instance/*", "arn:aws:ssm:ap-northeast-2:${local.account}:document/perfectory-ai-node-converge", "arn:aws:ssm:ap-northeast-2:${local.account}:association/*"]
          NoDatabaseOrKeyIsDeleted                = ["arn:aws:rds:ap-northeast-2:${local.account}:snapshot:*-pre-apply-*"]
          SystemsManagerGetsOnlyTheAiNodeRole     = ["arn:aws:iam::${local.account}:role/perfectory-ai-node/perfectory-ai-node"]
        }
      }
      apply = {
        grants = []
        leaves_out = {
          AnotherDeployersResourcesAreReadOnly = ["sns:Publish", "servicediscovery:CreateService", "elasticloadbalancing:SetRulePriorities", "elasticloadbalancing:*Rule", "ec2:CreateSecurityGroup"]
          AnotherDeployersRolesAreReadOnly     = ["iam:Simulate*"]
        }
      }
      base = {
        grants = []
        leaves_out = {
          AnotherDeployersResourcesAreReadOnly = ["sns:Publish", "servicediscovery:CreateService", "elasticloadbalancing:SetRulePriorities", "elasticloadbalancing:*Rule", "ec2:CreateSecurityGroup"]
          AnotherDeployersRolesAreReadOnly     = ["iam:Simulate*"]
        }
      }
      members = {
        grants = []
        leaves_out = {
          AnotherDeployersResourcesAreReadOnly = ["sns:Publish", "servicediscovery:CreateService", "elasticloadbalancing:SetRulePriorities", "elasticloadbalancing:*Rule", "ec2:CreateSecurityGroup"]
          AnotherDeployersRolesAreReadOnly     = ["iam:Simulate*"]
        }
      }
      reads = {
        grants = [
          { Action = "secretsmanager:GetRandomPassword", Resource = "*" },
        ]
        leaves_out = {
          OnlyTheStacksParameters = ["arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-platform/*", "arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-platform-*", "arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-lakekeeper/*", "arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-lakekeeper-*"]
          OnlyTheStatesObjects    = ["arn:aws:s3:::perfectory-platform-tofu-state-${local.account}/*"]
        }
      }
      check = {
        grants = []
        leaves_out = {
          OnlyItsRuns                     = ["arn:aws:states:ap-northeast-2:${local.account}:execution:perfectory-platform-check:*"]
          OnlyStartACheckAndReadItsResult = ["states:StartExecution"]
          OnlyTheCheckLauncher            = ["arn:aws:states:ap-northeast-2:${local.account}:stateMachine:perfectory-platform-check"]
          OnlyTheChecksLog                = ["arn:aws:logs:ap-northeast-2:${local.account}:log-group:/perfectory-platform/check:log-stream:*"]
          OnlyTheLoadResults              = ["arn:aws:s3:::perfectory-platform-load-results-${local.account}/runs/*"]
          OnlyTheLoadResultsBucket        = ["arn:aws:s3:::perfectory-platform-load-results-${local.account}"]
        }
      }
      runner = {
        grants = [
          { Action = ["logs:PutLogEvents", "logs:CreateLogStream"], Resource = "arn:aws:logs:ap-northeast-2:${local.account}:log-group:/perfectory-ci-root/check-runner:log-stream:*" },
          { Action = ["codeconnections:GetConnectionToken", "codeconnections:GetConnection"], Resource = aws_codeconnections_connection.check_runner.arn },
        ]
        leaves_out = {}
      }
      iam = {
        grants = [
          { Action = "access-analyzer:ValidatePolicy", Resource = "*" },
          { Action = ["s3:PutObject", "s3:DeleteObject"], Resource = "arn:aws:s3:::perfectory-platform-tofu-state-${local.account}/aws-ci/*" },
          { Action = ["iam:PutRolePolicy", "iam:DetachRolePolicy", "iam:DeleteRolePolicy", "iam:AttachRolePolicy"], Condition = { StringEquals = { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn } }, Resource = "arn:aws:iam::${local.account}:role/perfectory-ci/*" },
          { Action = ["iam:UntagPolicy", "iam:TagPolicy", "iam:SetDefaultPolicyVersion", "iam:DeletePolicyVersion", "iam:DeletePolicy", "iam:CreatePolicyVersion", "iam:CreatePolicy"], Resource = "arn:aws:iam::${local.account}:policy/perfectory-ci/*" },
          { Action = "sns:Publish", Resource = "arn:aws:sns:ap-northeast-2:${local.account}:perfectory-platform-alarms" },
        ]
        leaves_out = {}
      }
      node = {
        grants = [
          { Action = ["ssm:UpdateInstanceInformation", "ssm:UpdateInstanceAssociationStatus", "ssm:UpdateAssociationStatus", "ssm:PutComplianceItems", "ssm:ListInstanceAssociations", "ssm:ListAssociations", "ssm:DescribeAssociation"], Resource = "*" },
          { Action = ["ssm:GetDocument", "ssm:DescribeDocument"], Resource = "arn:aws:ssm:ap-northeast-2:${local.account}:document/perfectory-ai-node-converge" },
          { Action = ["ec2messages:SendReply", "ec2messages:GetMessages", "ec2messages:GetEndpoint", "ec2messages:FailMessage", "ec2messages:DeleteMessage", "ec2messages:AcknowledgeMessage"], Resource = "*" },
          { Action = ["ssm:GetParameters", "ssm:GetParameter"], Resource = "arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-platform/ai-node/*" },
          { Action = "ssm:PutParameter", Resource = "arn:aws:ssm:ap-northeast-2:${local.account}:parameter/perfectory-platform/ai-node/keys/*" },
          { Action = "cloudwatch:PutMetricData", Condition = { StringEquals = { "cloudwatch:namespace" = "CWAgent" } }, Resource = "*" },
          { Action = ["logs:PutLogEvents", "logs:DescribeLogStreams", "logs:CreateLogStream"], Resource = "arn:aws:logs:ap-northeast-2:${local.account}:log-group:/perfectory-platform/ai-node*" },
        ]
        leaves_out = {
          NoOtherDocument = ["arn:aws:ssm:ap-northeast-2:${local.account}:document/perfectory-ai-node-converge"]
        }
      }
      lift = { leaves_out = {}, grants = [
        { Action = ["s3:PutObjectRetention", "s3:GetObjectVersion", "s3:GetObjectRetention", "s3:GetObject", "s3:DeleteObjectVersion", "s3:DeleteObject", "s3:BypassGovernanceRetention"]
        Resource = "arn:aws:s3:::${local.contract.says.bucket}/*" },
        { Action = ["s3:ListBucketVersions", "s3:ListBucket"], Resource = "arn:aws:s3:::${local.contract.says.bucket}" },
      ] }
      say = { leaves_out = {}, grants = [
        { Action = "states:StartExecution", Resource = [for word in ["stop", "start", "sign_out", "open", "close", "back"] : "arn:aws:states:ap-northeast-2:${local.account}:stateMachine:perfectory-platform-say-${word}"] },
        { Action = "states:DescribeExecution", Resource = [for word in ["stop", "start", "sign_out", "open", "close", "back"] : "arn:aws:states:ap-northeast-2:${local.account}:execution:perfectory-platform-say-${word}:*"] },
      ] }
    }
    error_message = "A policy grants more, or a refusal leaves out more, than this layer means."
  }

  # The decisions, asked of the policies as AWS's evaluation would: [whose policy, the calls, the resource, the request's
  # context, what it decides]. "@" is the account. An explicit deny wins; NotAction and NotResource are the others; a
  # condition on a key the request lacks is false, but for a negated operator, ...IfExists (true) and Null.
  assert {
    condition = [for asked in flatten([for each in [
      # The ceiling: every change to this layer's things is refused, and what they are for stays open.
      ["ceiling", ["iam:UpdateAssumeRolePolicy", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:DeleteRole", "iam:TagRole", "iam:PassRole", "sts:AssumeRole"],
      "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "denied"],
      ["ceiling", ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:DeletePolicy", "iam:TagPolicy"], "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling", {}, "denied"],
      ["ceiling", ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:DeletePolicyVersion", "iam:DeletePolicy", "iam:TagPolicy"],
      "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam" }, "denied"],
      ["ceiling", ["iam:UpdateOpenIDConnectProviderThumbprint", "iam:AddClientIDToOpenIDConnectProvider", "iam:RemoveClientIDFromOpenIDConnectProvider", "iam:DeleteOpenIDConnectProvider", "iam:TagOpenIDConnectProvider"],
      "arn:aws:iam::@:oidc-provider/token.actions.githubusercontent.com", {}, "denied"],
      ["ceiling", ["iam:CreateAccessKey", "iam:UpdateAccessKey", "iam:DeleteAccessKey", "iam:PutUserPolicy", "iam:AttachUserPolicy", "iam:DeleteUser", "iam:CreateLoginProfile", "iam:UpdateLoginProfile", "iam:TagUser",
      "iam:PutUserPermissionsBoundary", "iam:CreateServiceSpecificCredential"], "arn:aws:iam::@:user/perfectory-platform-zitadel-smtp", {}, "denied"],
      ["ceiling", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:DisableKey", "kms:CreateGrant", "kms:ReEncryptFrom", "kms:TagResource", "kms:DeleteAlias", "kms:UpdateAlias"], aws_kms_key.edge_state.arn, {}, "denied"],
      ["ceiling", ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:DisableKey", "kms:CreateGrant", "kms:TagResource", "kms:DeleteAlias", "kms:UpdateAlias"], aws_kms_key.mail_state.arn, {}, "denied"],
      ["ceiling", ["secretsmanager:PutSecretValue", "secretsmanager:UpdateSecret", "secretsmanager:DeleteSecret", "secretsmanager:PutResourcePolicy", "secretsmanager:DeleteResourcePolicy", "secretsmanager:TagResource"],
      aws_secretsmanager_secret.canary_r2.arn, { "secretsmanager:BlockPublicPolicy" = "true" }, "denied"],
      ["ceiling", ["secretsmanager:GetSecretValue", "secretsmanager:PutSecretValue", "secretsmanager:UpdateSecret", "secretsmanager:DeleteSecret", "secretsmanager:PutResourcePolicy", "secretsmanager:TagResource"],
      "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/zitadel-smtp-AbCdEf", { "secretsmanager:BlockPublicPolicy" = "true" }, "denied"],
      ["ceiling", ["secretsmanager:PutSecretValue", "secretsmanager:DeleteSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-sso-only/synthetic-AbCdEf", {}, "denied"],
      ["ceiling", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-ci-root/terraform.tfstate", {}, "denied"],
      ["ceiling", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-mail-root/terraform.tfstate", {}, "denied"],
      ["ceiling", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/cloudflare-tokens/terraform.tfstate", {}, "denied"],
      ["ceiling", ["iam:GetRole"], "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", {}, "allowed"],
      ["ceiling", ["iam:GetPolicyVersion"], "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling", {}, "allowed"],
      ["ceiling", ["iam:GetOpenIDConnectProvider"], "arn:aws:iam::@:oidc-provider/token.actions.githubusercontent.com", {}, "allowed"],
      ["ceiling", ["iam:GetUser"], "arn:aws:iam::@:user/perfectory-platform-zitadel-smtp", {}, "allowed"],
      ["ceiling", ["kms:Decrypt", "kms:Encrypt", "kms:GenerateDataKey", "kms:DescribeKey"], aws_kms_key.edge_state.arn, {}, "allowed"],
      ["ceiling", ["kms:DescribeKey", "kms:GetKeyPolicy"], aws_kms_key.mail_state.arn, {}, "allowed"],
      ["ceiling", ["secretsmanager:GetSecretValue", "secretsmanager:DescribeSecret"], aws_secretsmanager_secret.canary_r2.arn, {}, "allowed"],
      ["ceiling", ["secretsmanager:DescribeSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/zitadel-smtp-AbCdEf", {}, "allowed"],
      ["ceiling", ["s3:GetObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-ci-root/terraform.tfstate", {}, "allowed"],
      ["ceiling", ["s3:GetObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-mail-root/terraform.tfstate", {}, "allowed"],

      # Anywhere: a user, a key, a trust, the account and its switch for the roles' tokens, the organization, sharing, a boundary lifted.
      ["ceiling", concat(["iam:CreateUser", "iam:CreateAccessKey", "iam:CreateLoginProfile", "iam:CreateServiceSpecificCredential", "iam:UpdateAssumeRolePolicy", "iam:DeleteRolePermissionsBoundary", "iam:DeleteUserPermissionsBoundary",
      "iam:DisableOutboundWebIdentityFederation", "iam:EnableOutboundWebIdentityFederation", "account:PutAlternateContact", "organizations:LeaveOrganization"], local.ci.sharing), "*", {}, "denied"],
      ["boundary", concat(["lambda:AddPermission", "lambda:CreateFunctionUrlConfig", "secretsmanager:PutResourcePolicy", "secretsmanager:DeleteResourcePolicy", "s3:PutBucketAcl", "s3:PutBucketPolicy"], local.ci.sharing), "*",
      { "secretsmanager:BlockPublicPolicy" = "true", "lambda:FunctionUrlAuthType" = "AWS_IAM", "lambda:Principal" = "cloudfront.amazonaws.com" }, "denied"],
      ["ceiling", ["lambda:UpdateFunctionUrlConfig", "rds:ModifyDBSnapshotAttribute", "events:PutPermission", "sns:AddPermission", "backup:PutBackupVaultAccessPolicy", "backup:PutBackupVaultSharingPolicy", "backup:CreateRestoreAccessBackupVault"], "*",
      { "lambda:FunctionUrlAuthType" = "AWS_IAM" }, "denied"],

      # The CI's own roles and policies: their policies are the IAM pipeline's, under the ceiling; the roles are nobody's.
      ["ceiling", ["iam:CreateRole", "iam:DeleteRole", "iam:PassRole", "iam:PutRolePermissionsBoundary", "iam:TagRole", "iam:UntagRole", "iam:UpdateRole", "iam:UpdateRoleDescription"], "arn:aws:iam::@:role/perfectory-ci/synthetic",
      { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "denied"],
      ["ceiling", ["iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:DetachRolePolicy", "iam:DeleteRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic",
      { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "allowed"],
      ["ceiling", ["iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:DetachRolePolicy", "iam:DeleteRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic",
      { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "denied"],
      ["ceiling", ["iam:PutRolePolicy", "iam:AttachRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam" }, "denied"],
      ["ceiling", ["iam:PutRolePolicy", "iam:AttachRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci/perfectory-ci-apply", "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "denied"],
      ["ceiling", ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy"], "arn:aws:iam::@:policy/perfectory-ci/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam" }, "allowed"],
      ["ceiling", ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:TagPolicy"], "arn:aws:iam::@:policy/perfectory-ci/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci/perfectory-ci-apply" }, "denied"],
      ["ceiling", ["iam:GetRole", "iam:ListRolePolicies"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci/perfectory-ci-plan" }, "allowed"],
      ["ceiling", ["s3:PutObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-ci/terraform.tfstate", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam" }, "allowed"],
      ["ceiling", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-ci/terraform.tfstate", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci/perfectory-ci-apply" }, "denied"],
      ["ceiling", ["s3:PutObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-platform/terraform.tfstate", {}, "allowed"],
      ["ceiling", ["s3:PutBucketPolicy", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration", "s3:PutEncryptionConfiguration", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-tofu-state-@", {}, "denied"],

      # A stack's own role, policy and instance profile: under the managed names alone, a role under the workload boundary alone.
      ["ceiling", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-synthetic", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "allowed"],
      ["ceiling", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-synthetic", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling" }, "denied"],
      ["ceiling", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:PutRolePermissionsBoundary"], "arn:aws:iam::@:role/perfectory-platform-synthetic", {}, "denied"],
      ["ceiling", ["iam:CreateRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "allowed"],
      ["ceiling", ["iam:CreateRole"], "arn:aws:iam::@:role/perfectory-lakekeeper-synthetic", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "allowed"],
      ["ceiling", ["iam:CreateRole"], "arn:aws:iam::@:role/synthetic", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "denied"],
      ["ceiling", ["iam:CreateRole"], "arn:aws:iam::@:role/OrganizationAccountAccessRole", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "denied"],
      ["ceiling", ["iam:CreateRole", "iam:TagRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PermissionsBoundary" = "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary" }, "denied"],
      ["ceiling", ["iam:CreateServiceLinkedRole"], "arn:aws:iam::@:role/aws-service-role/ecs.amazonaws.com/AWSServiceRoleForECS", {}, "allowed"],
      ["ceiling", ["iam:CreatePolicy"], "arn:aws:iam::@:policy/perfectory-platform-synthetic", {}, "allowed"],
      ["ceiling", ["iam:CreateInstanceProfile"], "arn:aws:iam::@:instance-profile/perfectory-platform-synthetic", {}, "allowed"],
      ["ceiling", ["iam:TagUser"], "arn:aws:iam::@:user/perfectory-platform-synthetic", {}, "denied"],
      ["ceiling", ["iam:CreateGroup"], "arn:aws:iam::@:group/perfectory-platform-synthetic", {}, "denied"],
      ["ceiling", ["iam:CreateOpenIDConnectProvider"], "arn:aws:iam::@:oidc-provider/perfectory-platform-synthetic.example", {}, "denied"],
      ["ceiling", ["iam:CreateSAMLProvider"], "arn:aws:iam::@:saml-provider/perfectory-platform-synthetic", {}, "denied"],
      ["ceiling", ["iam:UploadServerCertificate"], "arn:aws:iam::@:server-certificate/perfectory-platform-synthetic", {}, "denied"],

      # A function opens to CloudFront alone, at an address that takes signed calls; a secret's policy blocks the public; a key keeps its lockout check.
      ["guard", ["lambda:AddPermission"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:Principal" = "cloudfront.amazonaws.com" }, "open"],
      ["guard", ["lambda:AddPermission"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:Principal" = "*" }, "denied"],
      ["guard", ["lambda:AddPermission"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:Principal" = "999999999999" }, "denied"],
      ["guard", ["lambda:AddPermission"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:Principal" = "events.amazonaws.com" }, "denied"],
      ["guard", ["lambda:AddPermission"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", {}, "denied"],
      ["ceiling", ["lambda:CreateFunctionUrlConfig"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:FunctionUrlAuthType" = "AWS_IAM" }, "allowed"],
      ["ceiling", ["lambda:CreateFunctionUrlConfig"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", { "lambda:FunctionUrlAuthType" = "NONE" }, "denied"],
      ["ceiling", ["lambda:CreateFunctionUrlConfig"], "arn:aws:lambda:ap-northeast-2:@:function:synthetic", {}, "denied"],
      ["ceiling", ["secretsmanager:PutResourcePolicy"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", { "secretsmanager:BlockPublicPolicy" = "true" }, "allowed"],
      ["ceiling", ["secretsmanager:PutResourcePolicy"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", { "secretsmanager:BlockPublicPolicy" = "false" }, "denied"],
      ["ceiling", ["secretsmanager:PutResourcePolicy"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", {}, "denied"],
      ["ceiling", ["kms:PutKeyPolicy", "kms:CreateKey"], "arn:aws:kms:ap-northeast-2:@:key/synthetic", { "kms:BypassPolicyLockoutSafetyCheck" = "true" }, "denied"],
      ["ceiling", ["kms:PutKeyPolicy", "kms:CreateKey", "kms:ScheduleKeyDeletion"], "arn:aws:kms:ap-northeast-2:@:key/synthetic", {}, "allowed"],

      # No CI role reads a workload's secret or opens a shell in a task: the canary its slot, the edge role the console's client.
      ["ceiling", ["ecs:ExecuteCommand", "secretsmanager:BatchGetSecretValue", "secretsmanager:GetSecretValue"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/synthetic-AbCdEf", {}, "denied"],
      ["ceiling", ["secretsmanager:GetSecretValue"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/access-oidc-client-AbCdEf", {}, "allowed"],

      # The workload boundary: a role the stacks make writes no IAM, no state, nothing of the organization, takes no CI role.
      ["boundary", ["iam:CreateRole", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:UpdateAssumeRolePolicy", "iam:DeleteRolePermissionsBoundary", "iam:CreateAccessKey"], "*", {}, "denied"],
      ["boundary", ["iam:PassRole", "iam:GetRole"], "arn:aws:iam::@:role/perfectory-platform/run/synthetic", {}, "allowed"],
      ["boundary", ["account:PutAlternateContact", "organizations:LeaveOrganization"], "*", {}, "denied"],
      ["boundary", ["s3:GetObject", "s3:PutObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-platform/terraform.tfstate", {}, "denied"],
      ["boundary", ["s3:ListBucket"], "arn:aws:s3:::perfectory-platform-tofu-state-@", {}, "denied"],
      ["boundary", ["sts:AssumeRole", "sts:AssumeRoleWithWebIdentity", "sts:TagSession"], "arn:aws:iam::@:role/perfectory-ci/perfectory-ci-apply", {}, "denied"],
      ["boundary", ["sts:AssumeRole", "sts:AssumeRoleWithWebIdentity", "sts:TagSession"], "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", {}, "denied"],
      ["boundary", ["backup:CopyFromBackupVault"], "*", { "backup:CopyTargets" = "arn:aws:backup:ap-northeast-2:@:backup-vault:synthetic" }, "allowed"],
      ["boundary", ["backup:CopyFromBackupVault"], "*", { "backup:CopyTargets" = "arn:aws:backup:ap-northeast-2:999999999999:backup-vault:synthetic" }, "denied"],
      ["boundary", ["backup:CopyFromBackupVault"], "*", {}, "denied"],

      # The trail, the backups and the checks' runner: no CI role and no stack's role stops, changes or writes one.
      ["guard", ["cloudtrail:StopLogging", "cloudtrail:DeleteTrail", "cloudtrail:UpdateTrail", "cloudtrail:PutEventSelectors", "cloudtrail:RemoveTags"], "arn:aws:cloudtrail:ap-northeast-2:@:trail/perfectory-platform-management", {}, "denied"],
      ["boundary", ["cloudtrail:StopLogging", "cloudtrail:DeleteTrail", "cloudtrail:UpdateTrail", "cloudtrail:PutEventSelectors", "cloudtrail:RemoveTags"], "arn:aws:cloudtrail:ap-northeast-2:@:trail/perfectory-platform-management", {}, "denied"],
      ["guard", ["s3:PutObject", "s3:DeleteObject", "s3:ReplicateObject", "s3:RestoreObject"], "arn:aws:s3:::perfectory-platform-cloudtrail-@/AWSLogs/synthetic", {}, "denied"],
      ["boundary", ["s3:PutObject", "s3:DeleteObject", "s3:ReplicateObject", "s3:RestoreObject"], "arn:aws:s3:::perfectory-platform-cloudtrail-@/AWSLogs/synthetic", {}, "denied"],
      ["guard", ["s3:PutBucketPolicy", "s3:PutLifecycleConfiguration", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-cloudtrail-@", {}, "denied"],
      ["boundary", ["s3:PutLifecycleConfiguration", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-cloudtrail-@", {}, "denied"],
      ["guard", ["cloudtrail:GetTrail", "s3:GetBucketPolicy"], "arn:aws:s3:::perfectory-platform-cloudtrail-@", {}, "open"],
      ["guard", ["backup:DeleteBackupVaultLockConfiguration", "backup:DeleteRecoveryPoint", "backup:DisassociateRecoveryPoint", "backup:UpdateRecoveryPointLifecycle"], "arn:aws:backup:ap-northeast-2:@:recovery-point:synthetic", {}, "denied"],
      ["guard", ["codebuild:CreateProject", "codebuild:UpdateProject", "codebuild:DeleteProject", "codebuild:CreateWebhook", "codebuild:UpdateWebhook", "codebuild:StartBuild", "codebuild:ImportSourceCredentials"],
      "arn:aws:codebuild:ap-northeast-2:@:project/perfectory-check-runner", {}, "denied"],
      ["guard", flatten([for service in ["codeconnections", "codestar-connections"] : [for call in ["CreateConnection", "DeleteConnection", "UseConnection", "PassConnection", "GetConnectionToken", "UpdateConnectionInstallation"] : "${service}:${call}"]]),
      aws_codeconnections_connection.check_runner.arn, {}, "denied"],
      ["guard", ["codebuild:BatchGetProjects", "codeconnections:GetConnection", "codeconnections:ListTagsForResource"], "*", {}, "open"],
      ["guard", ["logs:DeleteLogGroup", "logs:PutRetentionPolicy", "logs:TagResource"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner", {}, "denied"],
      ["guard", ["logs:PutLogEvents", "logs:CreateLogStream"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner:log-stream:synthetic", {}, "denied"],
      ["boundary", ["codebuild:StartBuild", "codebuild:BatchGetProjects", "codeconnections:UseConnection", "codestar-connections:GetConnectionToken"], "*", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["logs:PutLogEvents", "logs:CreateLogStream"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner:log-stream:synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["logs:DeleteLogGroup", "logs:PutRetentionPolicy"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["codeconnections:GetConnectionToken", "logs:PutLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner:log-stream:synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-ci-root/perfectory-check-runner" }, "allowed"],
      ["runner", ["logs:CreateLogStream", "logs:PutLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-ci-root/check-runner:log-stream:synthetic", {}, "allowed"],
      ["runner", ["codeconnections:GetConnection", "codeconnections:GetConnectionToken"], aws_codeconnections_connection.check_runner.arn, {}, "allowed"],
      ["runner", ["logs:PutLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/synthetic:log-stream:synthetic", {}, "open"],
      ["runner", ["codeconnections:GetConnectionToken"], "arn:aws:codeconnections:ap-northeast-2:@:connection/synthetic", {}, "open"],
      ["runner", ["codeconnections:UpdateConnectionInstallation", "codebuild:StartBuild", "logs:DeleteLogGroup", "logs:GetLogEvents", "s3:GetObject", "secretsmanager:GetSecretValue", "ssm:GetParameter", "sts:AssumeRole", "iam:PassRole"], "*", {}, "open"],

      # The AI node: Systems Manager alone gets its role and gets no other, one document alone is associated, no CI role or stack's role has a shell on it or a gateway key.
      ["guard", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PassedToService" = "ssm.amazonaws.com" }, "open"],
      ["guard", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PassedToService" = "ec2.amazonaws.com" }, "denied"],
      ["guard", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", {}, "denied"],
      ["guard", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-synthetic", { "iam:PassedToService" = "ssm.amazonaws.com" }, "denied"],
      ["guard", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform-synthetic", { "iam:PassedToService" = "ecs-tasks.amazonaws.com" }, "open"],
      ["boundary", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-ai-node/perfectory-ai-node", { "iam:PassedToService" = "ssm.amazonaws.com" }, "denied"],
      ["guard", ["ssm:CreateDocument", "ssm:CreateMaintenanceWindow", "ssm:DeleteDocument", "ssm:ModifyDocumentPermission", "ssm:RegisterTargetWithMaintenanceWindow", "ssm:RegisterTaskWithMaintenanceWindow", "ssm:ResumeSession", "ssm:SendCommand",
        "ssm:StartAutomationExecution", "ssm:StartChangeRequestExecution", "ssm:StartSession", "ssm:UpdateDocument", "ssm:UpdateDocumentDefaultVersion", "ssm:UpdateDocumentMetadata", "ssm:UpdateMaintenanceWindow",
      "ssm:UpdateMaintenanceWindowTarget", "ssm:UpdateMaintenanceWindowTask"], "arn:aws:ssm:ap-northeast-2:@:document/perfectory-ai-node-converge", {}, "denied"],
      ["boundary", ["ssm:CreateDocument", "ssm:CreateMaintenanceWindow", "ssm:DeleteDocument", "ssm:ModifyDocumentPermission", "ssm:RegisterTargetWithMaintenanceWindow", "ssm:RegisterTaskWithMaintenanceWindow", "ssm:ResumeSession", "ssm:SendCommand",
        "ssm:StartAutomationExecution", "ssm:StartChangeRequestExecution", "ssm:StartSession", "ssm:UpdateDocument", "ssm:UpdateDocumentDefaultVersion", "ssm:UpdateDocumentMetadata", "ssm:UpdateMaintenanceWindow",
        "ssm:UpdateMaintenanceWindowTarget", "ssm:UpdateMaintenanceWindowTask", "ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation", "ssm:CreateActivation"],
      "arn:aws:ssm:ap-northeast-2:@:document/perfectory-ai-node-converge", {}, "denied"],
      ["guard", ["ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation"], "arn:aws:ssm:ap-northeast-2:@:document/perfectory-ai-node-converge", {}, "open"],
      ["guard", ["ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation"], "arn:aws:ssm:ap-northeast-2:@:managed-instance/mi-synthetic", {}, "open"],
      ["guard", ["ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation"], "arn:aws:ssm:ap-northeast-2::document/AWS-RunShellScript", {}, "denied"],
      ["guard", ["ssm:CreateAssociation", "ssm:CreateAssociationBatch", "ssm:UpdateAssociation"], "arn:aws:ec2:ap-northeast-2:@:instance/i-synthetic", {}, "denied"],
      ["guard", ["ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:GetParameterHistory", "ssm:PutParameter", "ssm:DeleteParameter", "ssm:DeleteParameters", "ssm:LabelParameterVersion"],
      "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/keys/synthetic", {}, "denied"],
      ["guard", ["ssm:GetParametersByPath"], "arn:aws:ssm:ap-northeast-2:@:parameter/synthetic", {}, "denied"],
      ["guard", ["ssm:GetParameter", "ssm:PutParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/synthetic", {}, "open"],

      # What the node's own role does: its associations, its one document, commands and never a session, its own parameters by name, the gateway keys written and never read.
      ["node", ["ssm:ListInstanceAssociations", "ssm:UpdateInstanceAssociationStatus", "ssm:UpdateInstanceInformation"], "*", {}, "allowed"],
      ["boundary", ["ssm:DescribeAssociation", "ssm:ListAssociations", "ssm:ListInstanceAssociations", "ssm:PutComplianceItems", "ssm:UpdateAssociationStatus", "ssm:UpdateInstanceAssociationStatus", "ssm:UpdateInstanceInformation", "ssm:GetDocument"], "*", {}, "allowed"],
      ["node", ["ssm:GetDocument"], "arn:aws:ssm:ap-northeast-2:@:document/perfectory-ai-node-converge", {}, "allowed"],
      ["node", ["ssm:GetDocument"], "arn:aws:ssm:ap-northeast-2::document/AWS-RunPatchBaseline", {}, "denied"],
      ["node", ["ec2messages:GetMessages", "ec2messages:SendReply"], "*", {}, "allowed"],
      ["node", ["ssmmessages:CreateControlChannel", "ssmmessages:OpenDataChannel"], "*", {}, "denied"],
      ["node", ["ssm:GetParameter", "ssm:GetParameters"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/synthetic", {}, "allowed"],
      ["node", ["ssm:GetParameter", "ssm:GetParameters"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/synthetic", {}, "open"],
      ["node", ["ssm:GetParametersByPath"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/synthetic", {}, "denied"],
      ["node", ["ssm:PutParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/keys/synthetic", {}, "allowed"],
      ["node", ["ssm:PutParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/synthetic", {}, "open"],
      ["node", ["ssm:GetParameter", "ssm:GetParameters", "ssm:GetParameterHistory", "ssm:GetParametersByPath"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/keys/synthetic", {}, "denied"],
      ["node", ["ssm:GetParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform/ai-node/keys", {}, "denied"],
      ["node", ["cloudwatch:PutMetricData"], "*", { "cloudwatch:namespace" = "CWAgent" }, "allowed"],
      ["node", ["cloudwatch:PutMetricData"], "*", { "cloudwatch:namespace" = "synthetic" }, "open"],
      ["node", ["logs:PutLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/ai-node/synthetic", {}, "allowed"],
      ["node", ["logs:PutLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/synthetic", {}, "open"],
      ["node", ["iam:PassRole", "iam:CreateRole", "sts:AssumeRole", "kms:Decrypt", "s3:GetObject", "secretsmanager:GetSecretValue", "ssm:SendCommand", "ssm:StartSession", "ssm:CreateAssociation"], "*", {}, "open"],

      # What no merged change deletes for good (keep.tf), through a CI role or through a role it makes for the deleting.
      ["guard", ["rds:DeleteDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:ResourceTag/keep" = "true" }, "denied"],
      ["guard", ["rds:DeleteDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform-restored-x", {}, "denied"],
      ["guard", ["rds:DeleteDBInstanceAutomatedBackup"], "arn:aws:rds:ap-northeast-2:@:auto-backup:ab-synthetic", {}, "denied"],
      ["guard", ["rds:DeleteDBCluster"], "arn:aws:rds:ap-northeast-2:@:cluster:synthetic", {}, "denied"],
      ["guard", ["rds:DeleteDBSnapshot"], "arn:aws:rds:ap-northeast-2:@:snapshot:synthetic", {}, "denied"],
      ["guard", ["rds:DeleteDBSnapshot"], "arn:aws:rds:ap-northeast-2:@:snapshot:synthetic-pre-apply-0123456789ab-209901010000", { "aws:ResourceTag/keep" = "true" }, "open"],
      ["guard", ["rds:AddTagsToResource", "rds:RemoveTagsFromResource"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:ResourceTag/keep" = "true", "aws:TagKeys" = "keep" }, "denied"],
      ["guard", ["rds:AddTagsToResource"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:TagKeys" = "keep" }, "open"],
      ["guard", ["rds:AddTagsToResource"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:ResourceTag/keep" = "true", "aws:TagKeys" = "deployer" }, "open"],
      ["guard", ["rds:ModifyDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:ResourceTag/keep" = "true" }, "open"],
      ["guard", ["rds:DeleteDBParameterGroup"], "arn:aws:rds:ap-northeast-2:@:pg:synthetic", {}, "open"],
      ["guard", ["iam:DeleteRole"], "arn:aws:iam::@:role/perfectory-platform-backup", {}, "denied"],
      ["guard", ["secretsmanager:PutSecretValue", "secretsmanager:DeleteSecret", "secretsmanager:UpdateSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:perfectory-platform/identity-masterkey-AbCdEf", {}, "denied"],
      ["guard", ["s3:PutLifecycleConfiguration"], "arn:aws:s3:::perfectory-platform-member-papers-@", {}, "open"],
      ["guard", ["s3:DeleteObject", "s3:DeleteObjectVersion"], "arn:aws:s3:::perfectory-platform-member-keys-@/synthetic", {}, "denied"],
      ["guard", ["s3:DeleteObject", "s3:DeleteObjectVersion"], "arn:aws:s3:::perfectory-platform-customer-photos-copy/synthetic", {}, "denied"],
      ["boundary", ["rds:DeleteDBInstance", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource", "rds:AddTagsToResource"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform", { "aws:ResourceTag/keep" = "true" }, "denied"],
      ["boundary", ["rds:DeleteDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform-restored-x", { "aws:ResourceTag/keep" = "true" }, "denied"],
      ["boundary", ["rds:DeleteDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform-restored-x", {}, "allowed"],
      ["boundary", ["rds:DeleteDBSnapshot"], "arn:aws:rds:ap-northeast-2:@:snapshot:synthetic", { "aws:ResourceTag/keep" = "true" }, "denied"],
      ["boundary", ["rds:DeleteDBInstanceAutomatedBackup"], "arn:aws:rds:ap-northeast-2:@:auto-backup:ab-synthetic", {}, "denied"],
      ["boundary", ["rds:DeleteDBInstance"], "arn:aws:rds:ap-northeast-2:@:db:perfectory-platform-restored-x", { "aws:ResourceTag/keep" = "true", "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-backup" }, "allowed"],
      ["boundary", ["s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-member-keys-@/synthetic", {}, "allowed"],
      ["boundary", ["s3:DeleteObjectVersion"], "arn:aws:s3:::perfectory-platform-member-keys-@/synthetic", {}, "denied"],
      ["guard", ["kms:ScheduleKeyDeletion"], "arn:aws:kms:ap-northeast-2:@:key/synthetic", {}, "denied"],
      ["boundary", ["kms:ScheduleKeyDeletion"], "arn:aws:kms:ap-northeast-2:@:key/synthetic", {}, "denied"],
      ["guard", ["secretsmanager:DeleteSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", { "secretsmanager:ForceDeleteWithoutRecovery" = "true" }, "denied"],
      ["boundary", ["secretsmanager:DeleteSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", { "secretsmanager:ForceDeleteWithoutRecovery" = "true" }, "denied"],
      ["guard", ["secretsmanager:DeleteSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", {}, "open"],
      ["boundary", ["secretsmanager:DeleteSecret"], "arn:aws:secretsmanager:ap-northeast-2:@:secret:synthetic-AbCdEf", {}, "allowed"],
      ["guard", ["s3:PutLifecycleConfiguration", "s3:PutBucketVersioning", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-member-keys-@", {}, "denied"],
      ["boundary", ["s3:PutLifecycleConfiguration", "s3:PutBucketVersioning", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-member-keys-@", {}, "denied"],
      ["guard", ["s3:PutLifecycleConfiguration", "s3:PutBucketVersioning", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-customer-photos-copy", {}, "denied"],
      ["boundary", ["s3:PutLifecycleConfiguration", "s3:PutBucketVersioning", "s3:DeleteBucket"], "arn:aws:s3:::perfectory-platform-customer-photos-copy", {}, "denied"],
      ["guard", ["s3:DeleteBucket", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning"], "arn:aws:s3:::perfectory-platform-member-papers-@", {}, "denied"],
      ["boundary", ["s3:DeleteBucket", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning"], "arn:aws:s3:::perfectory-platform-member-papers-@", {}, "denied"],
      ["guard", ["s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-member-papers-@/papers/synthetic", {}, "open"],
      ["boundary", ["s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-member-papers-@/papers/synthetic", {}, "allowed"],

      # The tables' home: a lane writes and deletes a table and its files; nobody ends the version that brings one back, nor the database that names them all, and a CI role deletes and changes none of it.
      ["guard", ["s3:DeleteObject", "s3:DeleteObjectVersion"], "arn:aws:s3:::foundation-platform-lakehouse-prod/tables/synthetic", {}, "denied"],
      ["guard", ["s3:DeleteBucket", "s3:PutBucketPolicy", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration"], "arn:aws:s3:::foundation-platform-lakehouse-prod", {}, "denied"],
      ["guard", ["glue:BatchDeleteTable", "glue:DeleteTable", "glue:DeleteTableVersion", "glue:UpdateTable"], "arn:aws:glue:ap-northeast-2:@:table/silver/synthetic", {}, "denied"],
      ["guard", ["glue:DeleteDatabase", "glue:UpdateDatabase"], "arn:aws:glue:ap-northeast-2:@:database/silver", {}, "denied"],
      ["guard", ["glue:GetTable", "s3:GetObject"], "arn:aws:glue:ap-northeast-2:@:table/silver/synthetic", {}, "open"],
      ["ceiling", ["glue:PutResourcePolicy"], "*", {}, "denied"],
      ["boundary", ["s3:DeleteObjectVersion"], "arn:aws:s3:::foundation-platform-lakehouse-prod/tables/synthetic", {}, "denied"],
      ["boundary", ["s3:DeleteBucket", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning", "s3:PutLifecycleConfiguration"], "arn:aws:s3:::foundation-platform-lakehouse-prod", {}, "denied"],
      ["boundary", ["glue:DeleteDatabase", "glue:UpdateDatabase"], "arn:aws:glue:ap-northeast-2:@:database/silver", {}, "denied"],
      ["boundary", ["s3:DeleteObject", "s3:PutObject"], "arn:aws:s3:::foundation-platform-lakehouse-prod/tables/synthetic", {}, "allowed"],
      ["boundary", ["glue:CreateTable", "glue:DeleteTable", "glue:UpdateTable"], "arn:aws:glue:ap-northeast-2:@:table/silver/synthetic", {}, "allowed"],
      # Glue asks for a table's call on its database too.
      ["boundary", ["glue:CreateTable", "glue:DeleteTable", "glue:UpdateTable"], "arn:aws:glue:ap-northeast-2:@:database/silver", {}, "allowed"],

      # What a deployer's stack marks is read, never changed or used, by the other deploy roles; its roles are its own; a database is the base's to make.
      ["apply", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "members" }, "denied"],
      ["apply", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "base" }, "denied"],
      ["base", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "members" }, "denied"],
      ["members", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "base" }, "denied"],
      ["base", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "base" }, "open"],
      ["members", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "members" }, "open"],
      ["apply", ["secretsmanager:PutResourcePolicy", "secretsmanager:PutSecretValue", "secretsmanager:GetSecretValue", "secretsmanager:UntagResource", "kms:PutKeyPolicy", "kms:UntagResource", "rds:ModifyDBInstance", "rds:RemoveTagsFromResource",
      "ecs:UpdateService", "ecs:ExecuteCommand", "ecs:RunTask", "lambda:UpdateFunctionCode", "ec2:AuthorizeSecurityGroupIngress"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", {}, "open"],
      ["apply", ["secretsmanager:DescribeSecret", "rds:DescribeDBInstances", "kms:GetKeyPolicy", "elasticloadbalancing:CreateRule", "servicediscovery:CreateService", "ec2:CreateSecurityGroup", "sns:Publish"], "arn:aws:synthetic:ap-northeast-2:@:synthetic", { "aws:ResourceTag/deployer" = "base" }, "open"],
      ["apply", ["iam:PassRole", "iam:CreateRole", "iam:PutRolePolicy", "iam:DeleteRole", "sts:AssumeRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", {}, "denied"],
      ["apply", ["iam:PassRole", "iam:CreateRole", "iam:PutRolePolicy", "iam:DeleteRole", "sts:AssumeRole"], "arn:aws:iam::@:role/perfectory-platform/run/members/synthetic", {}, "denied"],
      ["apply", ["iam:PassRole", "iam:CreateRole"], "arn:aws:iam::@:role/perfectory-platform/base/synthetic", {}, "denied"],
      ["base", ["iam:PassRole", "iam:CreateRole", "iam:PutRolePolicy", "iam:DeleteRole", "sts:AssumeRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", {}, "denied"],
      ["base", ["iam:PassRole", "iam:CreateRole", "iam:PutRolePolicy", "iam:DeleteRole", "sts:AssumeRole"], "arn:aws:iam::@:role/perfectory-platform/run/members/synthetic", {}, "denied"],
      ["members", ["iam:PassRole", "iam:CreateRole"], "arn:aws:iam::@:role/perfectory-platform/base/synthetic", {}, "denied"],
      ["apply", ["iam:GetRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", {}, "open"],
      ["base", ["iam:GetRole"], "arn:aws:iam::@:role/perfectory-platform/run/members/synthetic", {}, "open"],
      ["members", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", {}, "open"],
      ["apply", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/run/synthetic", {}, "open"],
      ["apply", ["rds:RestoreDBInstanceFromDBSnapshot", "rds:RestoreDBInstanceToPointInTime", "rds:CreateDBInstance", "rds:CreateDBInstanceReadReplica", "rds:CreateDBCluster", "rds:StartExportTask", "backup:StartRestoreJob"], "*", {}, "denied"],
      ["members", ["rds:RestoreDBInstanceFromDBSnapshot", "rds:RestoreDBInstanceToPointInTime", "rds:CreateDBInstance", "rds:CreateDBInstanceReadReplica", "rds:CreateDBCluster", "rds:StartExportTask", "backup:StartRestoreJob"], "*", {}, "denied"],
      ["base", ["rds:RestoreDBInstanceFromDBSnapshot", "rds:RestoreDBInstanceToPointInTime", "rds:CreateDBInstance", "rds:CreateDBInstanceReadReplica", "backup:StartRestoreJob"], "*", {}, "open"],
      ["apply", ["rds:ModifyDBInstance", "rds:CreateDBSnapshot", "rds:DeleteDBSnapshot"], "arn:aws:rds:ap-northeast-2:@:db:synthetic", {}, "open"],
      ["boundary", ["secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey", "kms:CreateGrant", "kms:ReEncryptFrom"], "*", { "aws:ResourceTag/deployer" = "members", "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform/run/synthetic" }, "denied"],
      ["boundary", ["secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey"], "*", { "aws:ResourceTag/deployer" = "base", "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey"], "*", { "aws:ResourceTag/deployer" = "members", "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform/members/synthetic" }, "allowed"],
      ["boundary", ["secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey"], "*", { "aws:ResourceTag/deployer" = "members", "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform/run/members/synthetic" }, "allowed"],
      ["boundary", ["secretsmanager:GetSecretValue", "kms:Decrypt", "kms:GenerateDataKey"], "*", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform/run/synthetic" }, "allowed"],
      ["boundary", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/base/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "denied"],
      ["boundary", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/members/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform/members/synthetic" }, "allowed"],
      ["boundary", ["iam:PassRole"], "arn:aws:iam::@:role/perfectory-platform/run/members/synthetic", { "aws:PrincipalArn" = "arn:aws:iam::@:role/perfectory-platform-synthetic" }, "allowed"],

      # What a plan reads under ReadOnlyAccess: the states' current objects and the stacks' parameters, no workload's data.
      ["reads", concat(["secretsmanager:GetSecretValue", "secretsmanager:BatchGetSecretValue", "logs:GetLogEvents", "logs:FilterLogEvents", "logs:StartQuery", "logs:GetQueryResults", "logs:StartLiveTail", "logs:GetLogRecord", "ec2:GetPasswordData",
      "s3:GetObjectVersion", "s3:GetObjectVersionAttributes", "s3:GetObjectVersionTorrent", "s3:GetObjectTorrent"], local.ci.read_only.data_reads), "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-platform/terraform.tfstate", {}, "denied"],
      ["reads", ["s3:GetObject", "s3:GetObjectAttributes"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-platform/terraform.tfstate", {}, "open"],
      ["reads", ["s3:GetObject", "s3:GetObjectAttributes"], "arn:aws:s3:::perfectory-platform-member-papers-@/papers/synthetic", {}, "denied"],
      ["reads", ["ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:GetParameterHistory"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-platform-synthetic", {}, "open"],
      ["reads", ["ssm:GetParameter"], "arn:aws:ssm:ap-northeast-2:@:parameter/perfectory-lakekeeper/synthetic", {}, "open"],
      ["reads", ["ssm:GetParameter", "ssm:GetParameters", "ssm:GetParametersByPath", "ssm:GetParameterHistory"], "arn:aws:ssm:ap-northeast-2:@:parameter/synthetic", {}, "denied"],
      ["reads", ["s3:ListBucket", "ssm:GetDocument"], "*", {}, "open"],
      ["reads", ["secretsmanager:GetRandomPassword"], "*", {}, "allowed"],
      ["reads", ["ssm:SendCommand", "ssm:StartSession", "ssm:StartAutomationExecution", "ecs:ExecuteCommand", "kms:Decrypt", "lambda:InvokeFunction", "s3:PutObject", "iam:PassRole"], "*", {}, "open"],

      # The production checks' role, whatever infra/aws-ci grants it: starts the launcher, reads its runs, the check's log and a load test's files.
      ["check", ["ecs:RunTask", "ecs:StartTask", "iam:PassRole", "states:StartSyncExecution", "states:UpdateStateMachine", "states:StopExecution", "logs:FilterLogEvents", "s3:PutObject", "s3:DeleteObject", "secretsmanager:GetSecretValue", "sts:AssumeRole"], "*", {}, "denied"],
      ["check", ["states:StartExecution"], "arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-check", {}, "open"],
      ["check", ["states:StartExecution"], "arn:aws:states:ap-northeast-2:@:stateMachine:synthetic", {}, "denied"],
      ["check", ["states:DescribeExecution"], "arn:aws:states:ap-northeast-2:@:execution:perfectory-platform-check:synthetic", {}, "open"],
      ["check", ["states:DescribeExecution"], "arn:aws:states:ap-northeast-2:@:execution:synthetic:synthetic", {}, "denied"],
      ["check", ["logs:GetLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/check:log-stream:synthetic", {}, "open"],
      ["check", ["logs:GetLogEvents"], "arn:aws:logs:ap-northeast-2:@:log-group:/perfectory-platform/synthetic:log-stream:synthetic", {}, "denied"],
      ["check", ["s3:ListBucket"], "arn:aws:s3:::perfectory-platform-load-results-@", {}, "open"],
      ["check", ["s3:GetObject"], "arn:aws:s3:::perfectory-platform-load-results-@/runs/synthetic", {}, "open"],
      ["check", ["s3:GetObject"], "arn:aws:s3:::perfectory-platform-load-results-@/synthetic", {}, "denied"],
      ["check", ["s3:ListBucket"], "arn:aws:s3:::perfectory-platform-member-papers-@", {}, "denied"],

      # The IAM pipeline role: the CI roles' policies under the ceiling, that stack's state and the alarm topic. (Its reads are the plan role's.)
      ["iam", ["iam:AttachRolePolicy", "iam:DeleteRolePolicy", "iam:DetachRolePolicy", "iam:PutRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic",
      { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn, "iam:PolicyARN" = "arn:aws:iam::@:policy/perfectory-ci/synthetic" }, "allowed"],
      ["iam", ["iam:AttachRolePolicy", "iam:PutRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "iam:PermissionsBoundary" = aws_iam_policy.workload_boundary.arn, "iam:PolicyARN" = "arn:aws:iam::@:policy/perfectory-ci/synthetic" }, "open"],
      ["iam", ["iam:AttachRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn, "iam:PolicyARN" = "arn:aws:iam::aws:policy/AdministratorAccess" }, "denied"],
      ["iam", ["iam:DetachRolePolicy"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn, "iam:PolicyARN" = "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-root-ai-node-guard" }, "denied"],
      ["iam", ["iam:CreatePolicy", "iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion"], "arn:aws:iam::@:policy/perfectory-ci/synthetic", {}, "allowed"],
      ["iam", ["iam:CreatePolicy", "iam:CreatePolicyVersion"], "arn:aws:iam::@:policy/perfectory-platform-synthetic", {}, "open"],
      ["iam", ["iam:CreatePolicyVersion", "iam:DeletePolicy"], "arn:aws:iam::@:policy/perfectory-ci/perfectory-ci-workload-boundary", {}, "denied"],
      ["iam", ["iam:CreatePolicyVersion", "iam:DeletePolicy"], "arn:aws:iam::@:policy/perfectory-ci-root/perfectory-ci-ceiling", {}, "denied"],
      ["iam", ["iam:PutRolePolicy", "iam:TagRole"], "arn:aws:iam::@:role/perfectory-ci-root/perfectory-ci-iam", { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn }, "denied"],
      ["iam", ["iam:DeleteOpenIDConnectProvider"], "arn:aws:iam::@:oidc-provider/token.actions.githubusercontent.com", {}, "denied"],
      ["iam", ["iam:CreateRole", "iam:DeleteRole", "iam:PutRolePermissionsBoundary", "iam:TagRole", "iam:UpdateRole"], "arn:aws:iam::@:role/perfectory-ci/synthetic", { "iam:PermissionsBoundary" = aws_iam_policy.ceiling.arn }, "open"],
      ["iam", ["iam:PassRole", "iam:UpdateAssumeRolePolicy", "sts:AssumeRole", "sts:AssumeRoleWithWebIdentity"], "*", {}, "denied"],
      ["iam", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-ci/terraform.tfstate", {}, "allowed"],
      ["iam", ["s3:PutObject", "s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-tofu-state-@/aws-platform/terraform.tfstate", {}, "open"],
      ["iam", ["sns:Publish"], "arn:aws:sns:ap-northeast-2:@:perfectory-platform-alarms", {}, "allowed"],
      ["iam", ["sns:Publish"], "arn:aws:sns:ap-northeast-2:@:synthetic", {}, "open"],
      ["iam", ["access-analyzer:ValidatePolicy"], "*", {}, "allowed"],
      ["iam", ["secretsmanager:GetSecretValue", "kms:Decrypt", "ssm:GetParameter", "ecs:RunTask", "iam:CreateUser"], "*", {}, "open"],

      # A word is said by its machine alone, and a record ended by its role alone.
      ["say", ["states:StartExecution"], "arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-say-back", {}, "allowed"],
      ["say", ["states:StartExecution"], "arn:aws:states:ap-northeast-2:@:stateMachine:perfectory-platform-check", {}, "open"],
      ["say", ["ecs:RunTask", "ecs:UpdateService", "s3:PutObject", "states:UpdateStateMachine"], "*", {}, "open"],
      ["lift", ["s3:BypassGovernanceRetention", "s3:DeleteObjectVersion"], "arn:aws:s3:::perfectory-platform-said-@/said/synthetic", {}, "allowed"],
      ["lift", ["s3:DeleteObject"], "arn:aws:s3:::perfectory-platform-audit-@/synthetic", {}, "open"],
      ["lift", ["s3:PutObject", "s3:DeleteBucket", "s3:PutBucketPolicy"], "arn:aws:s3:::perfectory-platform-said-@", {}, "open"],
      ] : [for call in each[1] : { who = each[0], call = call, on = replace(each[2], "@", local.account), with = { for key, value in each[3] : key => replace(value, "@", local.account) }, said = each[4] }]]) :
      "${asked.who}: ${asked.call} on ${asked.on} with ${jsonencode(asked.with)} is not ${asked.said}" if asked.said != one([for effects in [[
        for statement in jsondecode({
          ceiling  = aws_iam_policy.ceiling.policy
          boundary = aws_iam_policy.workload_boundary.policy
          guard    = aws_iam_policy.ai_node_guard.policy
          apply    = aws_iam_policy.deployer_guard["apply"].policy
          base     = aws_iam_policy.deployer_guard["base"].policy
          members  = aws_iam_policy.deployer_guard["members"].policy
          reads    = aws_iam_policy.reads.policy
          check    = aws_iam_policy.check_guard.policy
          runner   = aws_iam_policy.check_runner.policy
          iam      = aws_iam_policy.iam.policy
          node     = aws_iam_policy.ai_node.policy
          lift     = aws_iam_policy.records_lift.policy
          say      = aws_iam_policy.say.policy
        }[asked.who]).Statement : statement.Effect
        if can(statement.Action) == anytrue([for each in flatten([try(statement.Action, statement.NotAction)]) : can(regex("^${replace(lower(each), "*", ".*")}$", lower(asked.call)))])
        && can(statement.Resource) == anytrue([for each in flatten([try(statement.Resource, statement.NotResource)]) : can(regex("^${replace(each, "*", ".*")}$", asked.on))])
        && alltrue(flatten([for test, keys in try(statement.Condition, {}) : [for key, values in keys :
          test == "Null" ? values == tostring(!can(asked.with[key])) :
          !can(asked.with[key]) ? endswith(test, "IfExists") || startswith(test, "StringNot") || startswith(test, "ArnNot") :
          strcontains(test, "Not") != anytrue([for each in flatten([values]) : strcontains(test, "Like") || strcontains(test, "Arn") ? can(regex("^${replace(each, "*", ".*")}$", asked.with[key])) : each == asked.with[key]])
        ]]))
      ]] : contains(effects, "Deny") ? "denied" : contains(effects, "Allow") ? "allowed" : "open"])
    ] == []
    error_message = "The policies decide otherwise."
  }
}
