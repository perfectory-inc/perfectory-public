# What the base asks AWS for: the real provider plans the resources below with made-up credentials and no call. What a
# policy names is overridden, so its statements are seen as AWS would be sent them, whatever names and locals wrote them.
# A run plans its targets alone: an ephemeral secret, which a test cannot override, would be asked of AWS.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}
provider "aws" {
  alias                       = "shared"
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}

variables {
  budget_alert_emails = ["owner@example.test"]
  vpc_cidr            = "198.18.0.0/16"
  source_commit       = "0000000000000000000000000000000000000000"
  slack_team_id       = "T99999999"
  slack_channel_id    = "C99999999"
  runtime_image       = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}runtime:00000000000000000000"
}

override_resource {
  target = aws_sns_topic.alarms
  values = { arn = "arn:aws:made:::alarms" }
}
override_resource {
  target = aws_iam_role.alarm_ok
  values = { arn = "arn:aws:made:::alarm-ok" }
}
override_resource {
  target = aws_iam_role.alarm_relay
  values = { arn = "arn:aws:made:::alarm-relay" }
}
override_resource {
  target = aws_accessanalyzer_analyzer.external_access
  values = { arn = "arn:aws:made:::analyzer" }
}
override_resource {
  target = aws_ce_anomaly_monitor.services
  values = { arn = "arn:aws:made:::monitor" }
}
override_resource {
  target = aws_s3_bucket.state
  values = { arn = "arn:aws:made:::state" }
}
override_resource {
  target = aws_s3_bucket.audit
  values = { arn = "arn:aws:made:::audit" }
}
override_resource {
  target = aws_kms_key.audit_witness
  values = { arn = "arn:aws:made:::witness" }
}
override_resource {
  target = aws_secretsmanager_secret.foundation_audit_importer
  values = { arn = "arn:aws:made:::importer" }
}
override_module {
  target  = module.nat
  outputs = { name = "made-nat" }
}
override_data {
  target = data.aws_ec2_instance_type.nat
  values = { network_cards = [{ index = 0, maximum_interfaces = 1, performance = "made", peak_bandwidth = 16, baseline_bandwidth = 2 }] }
}

run "the_alarm_channel" {
  command = plan
  plan_options {
    target = [
      aws_sns_topic_policy.alarms, aws_iam_role_policy.alarm_ok, aws_iam_role_policy.alarm_relay, aws_cloudwatch_event_target.alarm_state, aws_cloudwatch_event_target.alarm_state_global,
      aws_cloudwatch_event_target.health, aws_cloudwatch_event_target.external_access, aws_cloudwatch_event_target.backup_failed, aws_cloudwatch_metric_alarm.nat_saturated,
      aws_ce_anomaly_subscription.daily, aws_ce_anomaly_subscription.immediate, aws_budgets_budget.check_runner,
    ]
  }

  assert {
    condition = { for name, document in {
      topic = data.aws_iam_policy_document.alarms_topic, ok = data.aws_iam_policy_document.alarm_ok, relay = data.aws_iam_policy_document.alarm_relay, trust = data.aws_iam_policy_document.events_assume,
      } : name => [for each in document.statement : join(" ", concat(
        [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
        [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
        [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      ))]
      } == {
      topic = [
        "Allow SNS:AddPermission,SNS:DeleteTopic,SNS:GetTopicAttributes,SNS:ListSubscriptionsByTopic,SNS:Publish,SNS:RemovePermission,SNS:SetTopicAttributes,SNS:Subscribe on arn:aws:made:::alarms by AWS * when StringEquals AWS:SourceOwner ${local.contract.account.id}",
        "Allow sns:Publish on arn:aws:made:::alarms by Service budgets.amazonaws.com,costalerts.amazonaws.com when StringEquals aws:SourceAccount ${local.contract.account.id}",
      ]
      ok    = ["Allow sns:Publish on arn:aws:made:::alarms"]
      relay = ["Allow events:PutEvents on arn:aws:events:ap-northeast-2:${local.contract.account.id}:event-bus/default"]
      trust = ["Allow sts:AssumeRole on  by Service events.amazonaws.com when StringEquals aws:SourceAccount ${local.contract.account.id}"]
    }
    error_message = "Someone else may publish to the alarm topic, or a role that tells it may do more."
  }

  # Every alarm of the account, by no name of its own: into ALARM from any state, into OK from ALARM alone. Left out by
  # name are Application Auto Scaling's own and, going into ALARM, the near-limit ones, told by service.
  assert {
    condition = { for name, rule in merge(aws_cloudwatch_event_rule.backup_failed, {
      alarm = aws_cloudwatch_event_rule.alarm_state, relay = aws_cloudwatch_event_rule.alarm_state_global, health = aws_cloudwatch_event_rule.health, access = aws_cloudwatch_event_rule.external_access,
      }) : name => jsondecode(rule.event_pattern) } == {
      alarm = { source = ["aws.cloudwatch"], detail-type = ["CloudWatch Alarm State Change"], detail = { "$or" = [
        { alarmName = [{ anything-but = { wildcard = ["TargetTracking-*", "*-near-limit"] } }], state = { value = ["ALARM"] } },
        { alarmName = [{ anything-but = { wildcard = "TargetTracking-*" } }], previousState = { value = ["ALARM"] }, state = { value = ["OK"] } },
      ] } }
      relay   = { source = ["aws.cloudwatch"], detail-type = ["CloudWatch Alarm State Change"] }
      health  = { source = ["aws.health"], detail-type = ["AWS Health Event"] }
      access  = { source = ["aws.access-analyzer"], detail-type = ["Access Analyzer Finding"], resources = ["arn:aws:made:::analyzer"], detail = { status = ["ACTIVE"] } }
      backup  = { source = ["aws.backup"], detail-type = ["Backup Job State Change"], detail = { state = local.contract.backup.failed_states } }
      restore = { source = ["aws.backup"], detail-type = ["Restore Job State Change"], detail = { status = local.contract.backup.failed_states } }
    }
    error_message = "An event that is told is no longer, or another is."
  }

  # What the channel shows is metadata alone, in Chatbot's own form, every placeholder one EventBridge substitutes.
  assert {
    condition = { for name, target in merge(aws_cloudwatch_event_target.backup_failed, {
      alarm = aws_cloudwatch_event_target.alarm_state, health = aws_cloudwatch_event_target.health, access = aws_cloudwatch_event_target.external_access,
      }) : name => join(" ", [
      target.arn, target.role_arn, join(",", keys(target.input_transformer[0].input_paths)),
      toset(regexall("<(\\w+)>", target.input_transformer[0].input_template)[*][0]) == toset(keys(target.input_transformer[0].input_paths)) ? "all shown" : "NOT ALL SHOWN",
      try(jsondecode(target.input_transformer[0].input_template).version, "NO JSON"), try(jsondecode(target.input_transformer[0].input_template).source, "NO JSON"),
      ]) } == {
      alarm   = "arn:aws:made:::alarms arn:aws:made:::alarm-ok alarm,state,time,was all shown 1.0 custom"
      health  = "arn:aws:made:::alarms arn:aws:made:::alarm-ok category,code,region,service,start all shown 1.0 custom"
      access  = "arn:aws:made:::alarms arn:aws:made:::alarm-ok kind,resource all shown 1.0 custom"
      backup  = "arn:aws:made:::alarms arn:aws:made:::alarm-ok kind,resource,state,time all shown 1.0 custom"
      restore = "arn:aws:made:::alarms arn:aws:made:::alarm-ok kind,resource,state,time all shown 1.0 custom"
    }
    error_message = "A notification goes elsewhere, by another role, or in a form the channel does not show."
  }

  # CloudFront's alarms are in us-east-1 alone: the rule there hands each on to this Region's bus.
  assert {
    condition = [aws_cloudwatch_event_rule.alarm_state_global.region, aws_cloudwatch_event_target.alarm_state_global.region, aws_cloudwatch_event_target.alarm_state_global.arn] == [
      "us-east-1", "us-east-1", "arn:aws:events:ap-northeast-2:${local.contract.account.id}:event-bus/default",
    ]
    error_message = "An alarm of us-east-1 does not reach the rule that tells it."
  }

  # The free kinds: the unused and internal access analyzers are charged.
  assert {
    condition     = [aws_accessanalyzer_analyzer.external_access.type, aws_ce_anomaly_monitor.services.monitor_type, aws_ce_anomaly_monitor.services.monitor_dimension] == ["ACCOUNT", "DIMENSIONAL", "SERVICE"]
    error_message = "The analyzer or the spend monitor is another kind."
  }

  # A mail takes DAILY or WEEKLY, and IMMEDIATE takes a topic.
  assert {
    condition = [for each in [aws_ce_anomaly_subscription.daily, aws_ce_anomaly_subscription.immediate] : join(" ", concat(
      [each.frequency, join(",", each.monitor_arn_list)], [for to in each.subscriber : "${to.type} ${nonsensitive(to.address)}"],
      [for over in each.threshold_expression[0].dimension : "${over.key} ${join(",", over.match_options)} ${join(",", over.values)}"],
      ))] == [
      "DAILY arn:aws:made:::monitor EMAIL owner@example.test ANOMALY_TOTAL_IMPACT_ABSOLUTE GREATER_THAN_OR_EQUAL ${local.contract.budget.anomaly.impact_usd}",
      "IMMEDIATE arn:aws:made:::monitor SNS arn:aws:made:::alarms ANOMALY_TOTAL_IMPACT_ABSOLUTE GREATER_THAN_OR_EQUAL ${local.contract.budget.anomaly.impact_usd}",
    ]
    error_message = "A spend anomaly is told to another, or not as it is found."
  }
  assert {
    condition     = tonumber(local.contract.budget.anomaly.impact_usd) > 0
    error_message = "Every anomaly is worth a mail."
  }

  assert {
    condition = [aws_budgets_budget.check_runner.limit_amount, aws_budgets_budget.check_runner.time_unit, aws_budgets_budget.check_runner.budget_type,
      [for each in aws_budgets_budget.check_runner.cost_filter : "${each.name} ${join(",", each.values)}"], toset(aws_budgets_budget.check_runner.notification[*].notification_type),
    ] == ["10", "MONTHLY", "COST", ["Service CodeBuild"], toset(["ACTUAL", "FORECASTED"])]
    error_message = "The check runner's budget is not ten dollars a month of CodeBuild, told spent and forecast."
  }

  # 80 % of 2 Gbps over five minutes, by the group, so a replaced instance keeps the alarm.
  assert {
    condition = [aws_cloudwatch_metric_alarm.nat_saturated.threshold, aws_cloudwatch_metric_alarm.nat_saturated.dimensions, aws_cloudwatch_metric_alarm.nat_saturated.period, aws_cloudwatch_metric_alarm.nat_saturated.evaluation_periods] == [
      2 * 1e9 / 8 * 300 * 0.8, tomap({ AutoScalingGroupName = "made-nat" }), 300, 12,
    ]
    error_message = "The way out alarms at another share of its type's own baseline, or after other than an hour."
  }
}

run "what_is_kept" {
  command = plan
  plan_options {
    target = [
      aws_backup_vault_lock_configuration.platform, aws_backup_plan.platform, aws_cloudwatch_metric_alarm.backup_late, aws_s3_bucket_policy.state, aws_s3_bucket_lifecycle_configuration.state,
      aws_db_instance.platform, aws_db_parameter_group.platform,
    ]
  }

  # Governance mode: with changeable_for_days it would be compliance mode, which nobody undoes.
  assert {
    condition = [aws_backup_vault_lock_configuration.platform.min_retention_days, aws_backup_vault_lock_configuration.platform.max_retention_days, aws_backup_vault_lock_configuration.platform.changeable_for_days == null] == [
      local.contract.backup.daily.retention_days, local.contract.backup.monthly.delete_after_days, true,
    ]
    error_message = "The vault's lock is another length, or one nobody may lift."
  }

  assert {
    condition = { for rule in aws_backup_plan.platform.rule : rule.rule_name => "${rule.target_vault_name} ${rule.schedule} ${rule.lifecycle[0].delete_after}${length(rule.copy_action) > 0 ? ", copied elsewhere" : ""}" } == {
      daily   = "${local.contract.backup.vault} ${local.contract.backup.daily.copy_schedule} ${local.contract.backup.daily.retention_days}"
      monthly = "${local.contract.backup.vault} ${local.contract.backup.monthly.schedule} ${local.contract.backup.monthly.delete_after_days}"
    }
    error_message = "A daily and a monthly copy, each in the locked vault with its own life."
  }

  # AWS Backup sends no number for an hour in which it finished none.
  assert {
    condition = [
      aws_cloudwatch_metric_alarm.backup_late.treat_missing_data, aws_cloudwatch_metric_alarm.backup_late.comparison_operator, aws_cloudwatch_metric_alarm.backup_late.threshold,
      aws_cloudwatch_metric_alarm.backup_late.period, aws_cloudwatch_metric_alarm.backup_late.evaluation_periods > 24,
    ] == ["breaching", "LessThanThreshold", 1, 3600, true]
    error_message = "A day without a finished copy is not told."
  }

  assert {
    condition = [for each in data.aws_iam_policy_document.state.statement : join(" ", concat(
      [each.effect, join(",", each.actions), "on", join(",", each.resources)], [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
      [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
    ))] == ["Deny s3:* on arn:aws:made:::state,arn:aws:made:::state/* by * * when Bool aws:SecureTransport false"]
    error_message = "The state bucket answers a call without TLS."
  }

  assert {
    condition = [for each in aws_s3_bucket_lifecycle_configuration.state.rule : [each.status, each.noncurrent_version_expiration[0].noncurrent_days, each.abort_incomplete_multipart_upload[0].days_after_initiation, length(each.expiration)]] == [
      ["Enabled", local.contract.state.noncurrent_days, 7, 0],
    ]
    error_message = "An earlier state stays for good, or a current one leaves."
  }

  # The fixed layer refuses every CI role what would lose a database that carries the tag (infra/aws-ci-root keep.tf).
  assert {
    condition = [
      aws_db_instance.platform.tags[local.contract.ci.root.keep_tag], aws_db_instance.platform.copy_tags_to_snapshot, aws_db_instance.platform.deletion_protection, aws_db_instance.platform.skip_final_snapshot,
      aws_db_instance.platform.publicly_accessible, aws_db_instance.platform.storage_encrypted, aws_db_instance.platform.availability_zone, aws_db_instance.platform.enabled_cloudwatch_logs_exports,
    ] == ["true", true, true, false, false, true, local.contract.network.egress.nat.zone, toset(["postgresql"])]
    error_message = "The database may be lost, is reached from outside, sits in another zone than the way out, or its log is not kept."
  }

  # Its log names each slow statement without the statement's values.
  assert {
    condition = { for each in aws_db_parameter_group.platform.parameter : each.name => each.value if contains(["log_parameter_max_length", "log_error_verbosity", "log_min_error_statement"], each.name) } == {
      log_parameter_max_length = "0", log_error_verbosity = "terse", log_min_error_statement = "panic"
    }
    error_message = "The database's log may hold a statement's values."
  }
}

run "both_databases_are_copied_and_restored" {
  command = plan
  plan_options {
    target = [
      aws_backup_selection.platform, aws_backup_selection.catalog, aws_backup_restore_testing_selection.platform, aws_backup_restore_testing_selection.catalog,
    ]
  }
  override_resource {
    target = aws_db_instance.platform
    values = { arn = "arn:aws:made:::platform-database" }
  }
  override_resource {
    target = aws_security_group.restore_drill
    values = { id = "sg-copy" }
  }

  # Each copy lands in a group of its own, which the drill alone reaches, never the database's.
  assert {
    condition = { for name, each in {
      platform = { kept = aws_backup_selection.platform, drilled = aws_backup_restore_testing_selection.platform }, catalog = { kept = aws_backup_selection.catalog, drilled = aws_backup_restore_testing_selection.catalog },
      } : name => [
      join(",", each.kept.resources), join(",", each.drilled.protected_resource_arns), each.drilled.restore_metadata_overrides["dbInstanceClass"], each.drilled.restore_metadata_overrides["vpcSecurityGroupIds"],
      ] } == {
      platform = ["arn:aws:made:::platform-database", "arn:aws:made:::platform-database", local.contract.database.instance_class, "[\"sg-copy\"]"]
      catalog = [
        "arn:aws:rds:ap-northeast-2:${local.contract.account.id}:db:perfectory-lakekeeper-prod", "arn:aws:rds:ap-northeast-2:${local.contract.account.id}:db:perfectory-lakekeeper-prod",
        jsondecode(file("../../config/lakekeeper-prod.contract.json")).databases.instance.instance_class, "[\"sg-copy\"]",
      ]
    }
    error_message = "A database is not copied every day or not restored every month, or its copy lands where others reach it."
  }

  # The days any second may be asked back; infra/aws-lakekeeper keeps its own by the same values.
  assert {
    condition = [aws_db_instance.platform.backup_retention_period, aws_db_instance.platform.backup_window, aws_db_instance.platform.maintenance_window] == [
      7, local.contract.backup.daily.window_utc, local.contract.database.maintenance_window_utc,
    ]
    error_message = "The database's own backups are kept another time, or its windows are not the contract's."
  }
}

run "the_audit_chain" {
  command = plan
  plan_options {
    target = [aws_kms_alias.audit_witness, aws_iam_role_policy.audit_import, aws_iam_role_policy.audit_digest]
  }

  # KMS rotates symmetric encryption keys only.
  assert {
    condition     = [aws_kms_key.audit_witness.key_usage, aws_kms_key.audit_witness.customer_master_key_spec, aws_kms_key.audit_witness.enable_key_rotation, startswith(aws_kms_alias.audit_witness.name, "alias/perfectory-platform-")] == ["SIGN_VERIFY", "ECC_NIST_P256", false, true]
    error_message = "The witness key is not an asymmetric signing key."
  }

  # A witness only the digest's run signs: with another signer a rewritten chain could be witnessed.
  assert {
    condition = { for name, document in {
      key = data.aws_iam_policy_document.audit_witness_key, import = data.aws_iam_policy_document.audit_import, digest = data.aws_iam_policy_document.audit_digest,
      } : name => [for each in document.statement : join(" ", concat(
        [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", join(",", each.resources)],
        [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
        [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      ))]
      } == {
      key = [
        "Allow kms:CancelKeyDeletion,kms:CreateAlias,kms:DeleteAlias,kms:Describe*,kms:DisableKey,kms:EnableKey,kms:Get*,kms:List*,kms:PutKeyPolicy,kms:RevokeGrant,kms:ScheduleKeyDeletion,kms:TagResource,kms:UntagResource,kms:UpdateAlias,kms:UpdateKeyDescription on * by AWS arn:aws:iam::${local.contract.account.id}:root",
        "Allow kms:DescribeKey,kms:GetPublicKey,kms:Sign on * by AWS * when ArnEquals aws:PrincipalArn arn:aws:iam::${local.contract.account.id}:role${aws_iam_role.audit_digest.path}${aws_iam_role.audit_digest.name}",
      ]
      import = [
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::importer",
        "Allow cloudtrail:LookupEvents on *",
        "Allow s3:ListBucket on arn:aws:made:::audit when StringLike s3:prefix github/*",
        "Allow s3:GetObject on arn:aws:made:::audit/github/*",
      ]
      digest = ["Allow secretsmanager:GetSecretValue on arn:aws:made:::importer", "Allow kms:DescribeKey,kms:GetPublicKey,kms:Sign on arn:aws:made:::witness"]
    }
    error_message = "The witness key signs for another, or an audit run reads more than the chain's own."
  }
}
