# What the stack asks AWS for around its runs: the lanes' credentials and roles, the runs Dagster starts under a role of
# their own, the production checks and the restore drill. The real provider plans with made-up credentials and no call.
# What a policy names is overridden, so its statements are seen as AWS would be sent them, whatever names and locals
# wrote them. "made" is an ARN of this test, "@" the account; an ARN of its own in its Region begins at the service. A run plans its targets alone: an ephemeral secret, which a
# test cannot override, would be asked of AWS. Who else names a resource is no plan's to say: orchestration/tests.
provider "aws" {
  region                      = "ap-northeast-2"
  access_key                  = "test"
  secret_key                  = "test"
  skip_credentials_validation = true
  skip_requesting_account_id  = true
  skip_metadata_api_check     = true
}

variables {
  source_commit         = "0000000000000000000000000000000000000000"
  ai_node_commit        = "0000000000000000000000000000000000000000"
  dagster_image         = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}code-location:00000000000000000000"
  dagster_service_image = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}dagster:00000000000000000000"
  runtime_image         = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}runtime:00000000000000000000"
  matching_image        = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}matching:00000000000000000000"
  identity_image        = "${jsondecode(file("../../config/aws-platform.contract.json")).account.id}.dkr-ecr.ap-northeast-2.on.aws/${jsondecode(file("../../config/aws-platform.contract.json")).ci.images.repository_prefix}identity:00000000000000000000"
  service_images        = {}
}

override_data {
  target = data.aws_secretsmanager_secret.foundation_runtime
  values = { arn = "arn:aws:made:::secret/runtime" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_publisher
  values = { arn = "arn:aws:made:::secret/publisher" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_broker_roster
  values = { arn = "arn:aws:made:::secret/broker_roster" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_listing_import
  values = { arn = "arn:aws:made:::secret/listing_import" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_listing_holder
  values = { arn = "arn:aws:made:::secret/listing_holder" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_member
  values = { arn = "arn:aws:made:::secret/member" }
}
override_data {
  target = data.aws_secretsmanager_secret.foundation_erasure
  values = { arn = "arn:aws:made:::secret/erasure" }
}
override_data {
  target = data.aws_secretsmanager_secret.identity_database
  values = { arn = "arn:aws:made:::secret/identity-database" }
}
override_data {
  target = data.aws_s3_bucket.audit
  values = { arn = "arn:aws:made:::audit" }
}
override_data {
  target = data.aws_sns_topic.alarms
  values = { arn = "arn:aws:made:::alarms" }
}
override_data {
  target = data.aws_iam_role.alarm_ok
  values = { arn = "arn:aws:made:::alarm-ok" }
}
override_data {
  target = data.aws_iam_role.alarm_relay
  values = { arn = "arn:aws:made:::alarm-relay" }
}
override_data {
  target = data.aws_vpc.platform
  values = { id = "vpc-made" }
}
override_data {
  target = data.aws_subnet.public
  values = { id = "subnet-public" }
}
override_data {
  target = data.aws_subnet.private
  values = { id = "subnet-private" }
}
override_data {
  target = data.aws_security_group.tasks
  values = { id = "sg-tasks" }
}
override_data {
  target = data.aws_security_group.restore_drill
  values = { id = "sg-copy" }
}
override_data {
  target = data.aws_db_instance.platform
  values = { address = "db.made.test", port = 5432, db_instance_arn = "arn:aws:made:::platform-database", master_user_secret = [{ secret_arn = "arn:aws:made:::secret/master", kms_key_id = "made", secret_status = "active" }] }
}
override_resource {
  target = aws_iam_role.source_delivery
  values = { arn = "arn:aws:made:::role/source_delivery", id = "source_delivery" }
}
override_resource {
  target = aws_iam_role.contract_check
  values = { arn = "arn:aws:made:::role/contract_check", id = "contract_check" }
}
override_resource {
  target = aws_iam_role.table_move
  values = { arn = "arn:aws:made:::role/table_move", id = "table_move" }
}
override_resource {
  target = aws_iam_role.lakehouse_tables
  values = { arn = "arn:aws:made:::role/lakehouse_tables", id = "lakehouse_tables" }
}
override_resource {
  target = aws_iam_role.member_standing
  values = { arn = "arn:aws:made:::role/member_standing", id = "member_standing" }
}
override_resource {
  target = aws_iam_role.matching
  values = { arn = "arn:aws:made:::role/matching", id = "matching" }
}
override_resource {
  target = aws_iam_role.matching_task
  values = { arn = "arn:aws:made:::role/matching_task", id = "matching_task" }
}
override_resource {
  target = aws_iam_role.matching_execution
  values = { arn = "arn:aws:made:::role/matching_execution", id = "matching_execution" }
}
override_resource {
  target = aws_iam_role.privacy_erase
  values = { arn = "arn:aws:made:::role/privacy_erase", id = "privacy_erase" }
}
override_resource {
  target = aws_iam_role.privacy_launcher
  values = { arn = "arn:aws:made:::role/privacy_launcher", id = "privacy_launcher" }
}
override_resource {
  target = aws_iam_role.r2_vend
  values = { arn = "arn:aws:made:::role/r2_vend", id = "r2_vend" }
}
override_resource {
  target = aws_iam_role.check
  values = { arn = "arn:aws:made:::role/check", id = "check" }
}
override_resource {
  target = aws_iam_role.check_execution
  values = { arn = "arn:aws:made:::role/check_execution", id = "check_execution" }
}
override_resource {
  target = aws_iam_role.check_launcher
  values = { arn = "arn:aws:made:::role/check_launcher", id = "check_launcher" }
}
override_resource {
  target = aws_iam_role.load
  values = { arn = "arn:aws:made:::role/load", id = "load" }
}
override_resource {
  target = aws_iam_role.restore_validation
  values = { arn = "arn:aws:made:::role/restore_validation", id = "restore_validation" }
}
override_resource {
  target = aws_iam_role.restore_validation_execution
  values = { arn = "arn:aws:made:::role/restore_validation_execution", id = "restore_validation_execution" }
}
override_resource {
  target = aws_iam_role.restore_validation_launcher
  values = { arn = "arn:aws:made:::role/restore_validation_launcher", id = "restore_validation_launcher" }
}
override_resource {
  target = aws_iam_role.restore_validation_start
  values = { arn = "arn:aws:made:::role/restore_validation_start", id = "restore_validation_start" }
}
override_resource {
  target = aws_iam_role.restore_sign_in
  values = { arn = "arn:aws:made:::role/restore_sign_in", id = "restore_sign_in" }
}
override_resource {
  target = aws_iam_role.restore_sign_in_execution
  values = { arn = "arn:aws:made:::role/restore_sign_in_execution", id = "restore_sign_in_execution" }
}
override_resource {
  target = aws_iam_role.lane
  values = { arn = "arn:aws:made:::role/lane", id = "lane" }
}
override_resource {
  target = aws_iam_role.task_lane
  values = { arn = "arn:aws:made:::role/task_lane", id = "task_lane" }
}
override_resource {
  target = aws_iam_role.task_lane_execution
  values = { arn = "arn:aws:made:::role/task_lane_execution", id = "task_lane_execution" }
}
override_resource {
  target = aws_iam_role.code_server
  values = { arn = "arn:aws:made:::role/code_server", id = "code_server" }
}
override_resource {
  target = aws_iam_role.data_api_execution
  values = { arn = "arn:aws:made:::role/data_api_execution", id = "data_api_execution" }
}
override_resource {
  target = aws_iam_role.member_api_execution
  values = { arn = "arn:aws:made:::role/member_api_execution", id = "member_api_execution" }
}
override_resource {
  target = aws_iam_role.gongzzang_execution
  values = { arn = "arn:aws:made:::role/gongzzang_execution", id = "gongzzang_execution" }
}
override_resource {
  target = aws_iam_role.member_api
  values = { arn = "arn:aws:made:::role/member_api", id = "member_api" }
}
override_resource {
  target = aws_iam_role.lane["juso_electronic_map"]
  values = { arn = "arn:aws:made:::role/lane/juso_electronic_map", id = "lane/juso_electronic_map" }
}
override_resource {
  target = aws_lambda_alias.source_delivery
  values = { arn = "arn:aws:made:::alias/source_delivery" }
}
override_resource {
  target = aws_lambda_alias.check_r2_list
  values = { arn = "arn:aws:made:::alias/check_r2_list" }
}
override_resource {
  target = aws_lambda_alias.by_pnu_smoke
  values = { arn = "arn:aws:made:::alias/by_pnu_smoke" }
}
override_resource {
  target = aws_lambda_alias.privacy_erase
  values = { arn = "arn:aws:made:::alias/privacy_erase" }
}
override_resource {
  target = aws_lambda_alias.lane
  values = { arn = "arn:aws:made:::alias/lane" }
}
override_resource {
  target = aws_lambda_alias.lane["customer_photo_copy"]
  values = { arn = "arn:aws:made:::alias/lane/customer_photo_copy" }
}
override_resource {
  target = aws_lambda_alias.lane["parcel_tile_bake"]
  values = { arn = "arn:aws:made:::alias/lane/parcel_tile_bake" }
}
override_resource {
  target = aws_lambda_alias.lane["map_edit_ledger"]
  values = { arn = "arn:aws:made:::alias/lane/map_edit_ledger" }
}
override_resource {
  target = aws_secretsmanager_secret.r2_mint_token
  values = { arn = "arn:aws:made:::secret/r2_mint_token" }
}
override_resource {
  target = aws_secretsmanager_secret.source
  values = { arn = "arn:aws:made:::secret/source" }
}
override_resource {
  target = aws_secretsmanager_secret.identity_masterkey
  values = { arn = "arn:aws:made:::secret/identity_masterkey" }
}
override_resource {
  target = aws_secretsmanager_secret.identity_load_clients
  values = { arn = "arn:aws:made:::secret/identity_load_clients" }
}
override_resource {
  target = aws_secretsmanager_secret.identity_tokens
  values = { arn = "arn:aws:made:::secret/identity_tokens" }
}
override_resource {
  target = aws_secretsmanager_secret.identity_synthetic
  values = { arn = "arn:aws:made:::secret/identity_synthetic" }
}
override_resource {
  target = aws_secretsmanager_secret.source["DATA_GO_KR_SERVICE_KEY"]
  values = { arn = "arn:aws:made:::secret/source/DATA_GO_KR_SERVICE_KEY" }
}
override_resource {
  target = aws_secretsmanager_secret.source["FOUNDATION_PLATFORM_MAP_EDIT_READ_TOKEN"]
  values = { arn = "arn:aws:made:::secret/source/FOUNDATION_PLATFORM_MAP_EDIT_READ_TOKEN" }
}
override_resource {
  target = aws_secretsmanager_secret.source["FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN"]
  values = { arn = "arn:aws:made:::secret/source/FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN" }
}
override_resource {
  target = aws_s3_bucket.inquiries
  values = { arn = "arn:aws:made:::inquiries", id = "inquiries" }
}
override_resource {
  target = aws_s3_bucket.customer_photos
  values = { arn = "arn:aws:made:::customer-photos", id = "customer_photos" }
}
override_resource {
  target = aws_s3_bucket.load_results
  values = { arn = "arn:aws:made:::load-results", id = "load_results" }
}
override_resource {
  target = aws_ecs_cluster.platform
  values = { arn = "arn:aws:made:::cluster" }
}
override_resource {
  target = aws_cloudwatch_log_group.dagster
  values = { arn = "arn:aws:made:::log/dagster" }
}
override_resource {
  target = aws_cloudwatch_log_group.check
  values = { arn = "arn:aws:made:::log/check" }
}
override_resource {
  target = aws_cloudwatch_log_group.r2_vend
  values = { arn = "arn:aws:made:::log/r2_vend" }
}
override_resource {
  target = aws_cloudwatch_metric_alarm.edge_probe_silent
  values = { arn = "arn:aws:made:::alarm/edge-probe-silent" }
}
override_resource {
  target = aws_kms_alias.member_contact
  values = { arn = "arn:aws:made:::key/member_contact" }
}
override_resource {
  target = aws_kms_alias.member_lookup
  values = { arn = "arn:aws:made:::key/member_lookup" }
}
override_resource {
  target = aws_s3_bucket.member_keys
  values = { arn = "arn:aws:made:::member-keys", id = "member-keys" }
}
override_resource {
  target = aws_sqs_queue.listing_photo_purge
  values = { arn = "arn:aws:made:::queue/photo-purge" }
}
override_resource {
  target = aws_ssm_parameter.identity_sign_in_probe
  values = { arn = "arn:aws:made:::parameter/sign-in-probe" }
}
override_resource {
  target = aws_iam_policy.reader
  values = { arn = "arn:aws:made:::policy/reader" }
}
override_resource {
  target = aws_iam_policy.lane_tables
  values = { arn = "arn:aws:made:::policy/lane-tables" }
}
override_resource {
  target = aws_security_group.check
  values = { arn = "arn:aws:made:::sg/check", id = "sg-check" }
}
override_resource {
  target = aws_security_group.load
  values = { arn = "arn:aws:made:::sg/load", id = "sg-load" }
}
override_resource {
  target = aws_security_group.restore_sign_in
  values = { arn = "arn:aws:made:::sg/restore_sign_in", id = "sg-restore_sign_in" }
}
override_resource {
  target = aws_security_group.restore_validation
  values = { arn = "arn:aws:made:::sg/restore_validation", id = "sg-restore_validation" }
}
override_resource {
  target = aws_ecs_task_definition.check
  values = { arn = "arn:aws:made:::task/check" }
}
override_resource {
  target = aws_ecs_task_definition.load
  values = { arn = "arn:aws:made:::task/load" }
}
override_resource {
  target = aws_ecs_task_definition.restore_sign_in
  values = { arn = "arn:aws:made:::task/restore_sign_in" }
}
override_resource {
  target = aws_ecs_task_definition.restore_validation
  values = { arn = "arn:aws:made:::task/restore_validation" }
}
# Planned, the provider asks AWS whether a machine's definition is valid: these are not.
override_resource {
  target = aws_sfn_state_machine.restore_validation
  values = { arn = "arn:aws:made:::machine/restore_validation" }
}
override_resource {
  target = aws_sfn_state_machine.check
  values = { arn = "arn:aws:made:::machine/check" }
}
override_resource {
  target = aws_sfn_state_machine.privacy_erase
  values = { arn = "arn:aws:made:::machine/privacy_erase" }
}

run "a_run_under_a_role_of_its_own" {
  command = plan
  plan_options {
    target = [
      aws_iam_role_policy.source_delivery, aws_iam_role_policy.contract_check, aws_iam_role_policy.table_move, aws_iam_role_policy.lakehouse_tables, aws_iam_role_policy.member_standing,
      aws_iam_role_policy.matching, aws_iam_role_policy.matching_task, aws_iam_role_policy.matching_execution, aws_iam_role_policy.privacy_erase, aws_iam_role_policy.privacy_launcher,
      aws_iam_role_policy.member_api_inquiries, data.aws_iam_policy_document.inquiry_receiver, data.aws_iam_policy_document.inquiry_receiver_assume,
      aws_s3_bucket_public_access_block.inquiries, aws_ecs_task_definition.matching, aws_sfn_state_machine.privacy_erase,
    ]
  }

  # All each may do, beside the documents it takes in whole (next).
  assert {
    condition = { for name, document in {
      source_delivery      = data.aws_iam_policy_document.source_delivery, contract_check = data.aws_iam_policy_document.contract_check, table_move = data.aws_iam_policy_document.table_move,
      lakehouse_tables     = data.aws_iam_policy_document.lakehouse_tables, make_tables = data.aws_iam_policy_document.make_tables, read_tables = data.aws_iam_policy_document.read_tables,
      member_standing      = data.aws_iam_policy_document.member_standing, matching = data.aws_iam_policy_document.matching, matching_execution = data.aws_iam_policy_document.matching_execution,
      privacy_erase        = data.aws_iam_policy_document.privacy_erase, erasure_ledger = data.aws_iam_policy_document.erasure_ledger, privacy_launcher = data.aws_iam_policy_document.privacy_launcher,
      member_api_inquiries = data.aws_iam_policy_document.member_api_inquiries, inquiry_receiver = data.aws_iam_policy_document.inquiry_receiver, inquiry_receiver_assume = data.aws_iam_policy_document.inquiry_receiver_assume,
      } : name => [for each in document.statement : replace(replace(join(" ", concat(
        [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
        [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
        [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")]
      } == {
      contract_check = [
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret",
        "Allow kms:Decrypt on kms:key/* when StringEquals kms:EncryptionContext:PARAMETER_ARN ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret when StringEquals kms:ViaService ssm.ap-northeast-2.amazonaws.com",
        "Allow s3:AbortMultipartUpload,s3:GetObject,s3:PutObject on arn:aws:s3:::perfectory-platform-work-@/work/contract-check/*",
        "Allow s3:ListBucket on arn:aws:s3:::perfectory-platform-work-@ when StringLike s3:prefix work/contract-check/*",
      ]
      erasure_ledger = [
        "Allow s3:ListBucket on arn:aws:made:::audit when StringLike s3:prefix privacy/erasure/requests/*",
        "Allow s3:GetObject on arn:aws:made:::audit/privacy/erasure/requests/*",
        "Allow s3:PutObject on arn:aws:made:::audit/privacy/erasure/requests/* when StringEquals s3:if-none-match *",
      ]
      inquiry_receiver = ["Allow s3:PutObject on arn:aws:made:::inquiries/inbound/*"]
      inquiry_receiver_assume = [
        "Allow sts:AssumeRole on  by Service ses.amazonaws.com when StringEquals aws:SourceAccount @ when StringEquals aws:SourceArn ses:receipt-rule-set/perfectory-platform-inquiries:receipt-rule/perfectory-platform-inquiries",
      ]
      lakehouse_tables = [
        "Allow logs:CreateLogStream,logs:PutLogEvents on arn:aws:made:::log/dagster:log-stream:lakehouse-tables/*",
        "Allow glue:DeleteTable on glue:catalog,glue:database/gold,glue:database/silver,glue:table/gold/*,glue:table/silver/*",
      ]
      make_tables = [
        "Allow glue:CreateTable,glue:GetCatalog,glue:GetDatabase,glue:GetTable,glue:GetTables,glue:UpdateTable on glue:catalog,glue:database/gold,glue:database/silver,glue:table/gold/*,glue:table/silver/*",
        "Allow s3:AbortMultipartUpload,s3:GetObject,s3:PutObject on arn:aws:s3:::foundation-platform-lakehouse-prod/tables/*",
      ]
      matching = [
        "Allow ecs:RunTask on ecs:task-definition/perfectory-platform-matching:* when ArnEquals ecs:cluster arn:aws:made:::cluster",
        "Allow ecs:DescribeTasks,ecs:StopTask on ecs:task/perfectory-platform/*",
        "Allow ec2:DescribeNetworkInterfaces,ecs:DescribeTaskDefinition on *",
        "Allow ecs:TagResource on ecs:task/perfectory-platform/* when StringEquals ecs:CreateAction RunTask",
        "Allow iam:PassRole on arn:aws:made:::role/matching_execution,arn:aws:made:::role/matching_task when StringEquals iam:PassedToService ecs-tasks.amazonaws.com",
        "Allow logs:FilterLogEvents,logs:GetLogEvents on arn:aws:made:::log/dagster:log-stream:matching/*",
        "Allow logs:DescribeLogStreams on arn:aws:made:::log/dagster",
      ]
      matching_execution = [
        "Allow logs:CreateLogStream,logs:PutLogEvents on arn:aws:made:::log/dagster:log-stream:matching/*",
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/matching/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/matching/client_secret",
        "Allow kms:Decrypt on kms:key/* when StringEquals kms:EncryptionContext:PARAMETER_ARN ssm:parameter/perfectory-lakekeeper-prod/principal/matching/client_secret when StringEquals kms:ViaService ssm.ap-northeast-2.amazonaws.com",
      ]
      member_api_inquiries = ["Allow s3:GetObject on arn:aws:made:::inquiries/inbound/*", "Allow s3:ListBucket on arn:aws:made:::inquiries when StringLike s3:prefix inbound/*"]
      member_standing      = ["Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/listing_holder,arn:aws:made:::secret/member,arn:aws:made:::secret/source/DATA_GO_KR_SERVICE_KEY"]
      privacy_erase = [
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/erasure",
        "Allow s3:ListBucket on arn:aws:made:::audit when StringLike s3:prefix privacy/erasure/results/*",
        "Allow s3:PutObject on arn:aws:made:::audit/privacy/erasure/results/*",
        "Allow lambda:InvokeFunction on arn:aws:made:::alias/privacy_erase",
        "Allow s3:DeleteObject on arn:aws:made:::customer-photos/media/listing-photo/sha256/*",
        "Allow sqs:SendMessage on arn:aws:made:::queue/photo-purge",
        "Allow states:StartExecution on states:stateMachine:perfectory-platform-privacy-erase",
        "Allow states:DescribeExecution on states:execution:perfectory-platform-privacy-erase:*",
      ]
      privacy_launcher = [
        "Allow ecs:RunTask on ecs:task-definition/perfectory-platform-identity-erase:* when ArnEquals ecs:cluster arn:aws:made:::cluster",
        "Allow ecs:DescribeTasks,ecs:StopTask on ecs:task/perfectory-platform/*",
        "Allow iam:PassRole on arn:aws:iam::@:role/perfectory-platform-identity-erase-execution when StringEquals iam:PassedToService ecs-tasks.amazonaws.com",
        "Allow events:DescribeRule,events:PutRule,events:PutTargets on events:rule/StepFunctionsGetEventsForECSTaskRule",
      ]
      read_tables = [
        "Allow glue:GetCatalog,glue:GetDatabase,glue:GetTable on glue:catalog,glue:database/gold,glue:database/silver,glue:table/gold/*,glue:table/silver/*",
        "Allow s3:GetObject on arn:aws:s3:::foundation-platform-lakehouse-prod/tables/*",
      ]
      source_delivery = ["Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/runtime", "Allow lambda:InvokeFunction on arn:aws:made:::alias/source_delivery"]
      table_move = [
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret",
        "Allow kms:Decrypt on kms:key/* when StringEquals kms:EncryptionContext:PARAMETER_ARN ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret when StringEquals kms:ViaService ssm.ap-northeast-2.amazonaws.com",
        "Allow s3:ListBucket on arn:aws:s3:::foundation-platform-lakehouse-prod",
        "Allow glue:DeleteTable on glue:catalog,glue:database/gold,glue:database/silver,glue:table/gold/*_smoke,glue:table/silver/*_smoke",
        "Allow s3:DeleteObject on arn:aws:s3:::foundation-platform-lakehouse-prod/tables/silver/*_smoke-*",
      ]
    }
    error_message = "A run may do more, or no longer what it does."
  }
  assert {
    condition = { contract_check = data.aws_iam_policy_document.contract_check.source_policy_documents, lakehouse_tables = data.aws_iam_policy_document.lakehouse_tables.source_policy_documents,
      table_move            = slice(data.aws_iam_policy_document.table_move.source_policy_documents, 1, 2), privacy_erase = data.aws_iam_policy_document.privacy_erase.source_policy_documents,
      } == { contract_check = tolist([data.aws_iam_policy_document.read_tables.json]), lakehouse_tables = tolist([data.aws_iam_policy_document.make_tables.json]),
      table_move            = tolist([data.aws_iam_policy_document.make_tables.json]), privacy_erase = tolist([data.aws_iam_policy_document.erasure_ledger.json]),
    }
    error_message = "A run takes in another document's rights."
  }

  # Dagster may pass the roles under the run path alone (dagster.tf); the code finds each by the contract's name.
  assert {
    condition = { for policy, role in {
      source_delivery = aws_iam_role.source_delivery, contract_check = aws_iam_role.contract_check, table_move = aws_iam_role.table_move, member_standing = aws_iam_role.member_standing, matching = aws_iam_role.matching,
      matching_task   = aws_iam_role.matching_task, matching_execution = aws_iam_role.matching_execution, privacy_erase = aws_iam_role.privacy_erase, privacy_launcher = aws_iam_role.privacy_launcher, lakehouse_tables = aws_iam_role.lakehouse_tables,
      } : policy => "${coalesce(role.path, "/")}${role.name}"
      } == {
      contract_check     = "/perfectory-platform/run/perfectory-platform-contract-check"
      lakehouse_tables   = "/perfectory-platform-lakehouse-tables"
      matching           = "/perfectory-platform/run/perfectory-platform-matching-run"
      matching_execution = "/perfectory-platform/run/perfectory-platform-matching-task-execution"
      matching_task      = "/perfectory-platform/run/perfectory-platform-matching-task"
      member_standing    = "/perfectory-platform/run/perfectory-platform-member-standing"
      privacy_erase      = "/perfectory-platform/run/perfectory-platform-privacy-erase"
      privacy_launcher   = "/perfectory-platform-privacy-erase-launcher"
      source_delivery    = "/perfectory-platform/run/perfectory-platform-source-delivery"
      table_move         = "/perfectory-platform/run/perfectory-platform-table-move"
    }
    error_message = "A role has another name or path than what starts its run asks for."
  }
  assert {
    condition = { for name, policy in {
      source_delivery  = aws_iam_role_policy.source_delivery, contract_check = aws_iam_role_policy.contract_check, table_move = aws_iam_role_policy.table_move, member_standing = aws_iam_role_policy.member_standing,
      matching         = aws_iam_role_policy.matching, matching_task = aws_iam_role_policy.matching_task, matching_execution = aws_iam_role_policy.matching_execution, privacy_erase = aws_iam_role_policy.privacy_erase,
      privacy_launcher = aws_iam_role_policy.privacy_launcher, lakehouse_tables = aws_iam_role_policy.lakehouse_tables, member_api_inquiries = aws_iam_role_policy.member_api_inquiries,
      } : name => policy.role } == {
      contract_check       = "contract_check"
      lakehouse_tables     = "lakehouse_tables"
      matching             = "matching"
      matching_execution   = "matching_execution"
      matching_task        = "matching_task"
      member_api_inquiries = "member_api"
      member_standing      = "member_standing"
      privacy_erase        = "privacy_erase"
      privacy_launcher     = "privacy_launcher"
      source_delivery      = "source_delivery"
      table_move           = "table_move"
    }
    error_message = "A policy is another role's."
  }

  # The training starts once the export succeeded, reads what it wrote and writes nothing there.
  assert {
    condition     = [aws_ecs_task_definition.matching[0].task_role_arn, aws_ecs_task_definition.matching[0].execution_role_arn, jsonencode(jsondecode(aws_iam_role_policy.matching_task.policy)) == jsonencode(jsondecode(data.aws_iam_policy_document.read_tables.json))] == ["arn:aws:made:::role/matching_task", "arn:aws:made:::role/matching_execution", true]
    error_message = "The matching task reads more than the tables."
  }
  assert {
    condition = { for each in jsondecode(aws_ecs_task_definition.matching[0].container_definitions) : each.name => join(" ", concat(
      [each.essential ? "ends the task" : "beside it"], [for after in try(each.dependsOn, []) : "after ${after.containerName} ${after.condition}"],
      [for mount in each.mountPoints : "${mount.containerPath}${try(mount.readOnly, false) ? " to read" : ""}"], [for set in try(each.environment, []) : "${set.name}=${set.value}" if endswith(set.name, "_OUTPUT")],
    )) } == { export = "beside it /work FOUNDATION_PLATFORM_SCORING_PAIRS_OUTPUT=/work/export", train = "ends the task after export SUCCESS /work to read" }
    error_message = "The training reads before the export ended, or elsewhere than it wrote."
  }

  # Nothing may have the launcher run another command: it takes Zitadel's user ids alone.
  assert {
    condition = [jsondecode(aws_sfn_state_machine.privacy_erase.definition).StartAt, jsondecode(aws_sfn_state_machine.privacy_erase.definition).States.OnlySubjects, jsondecode(aws_sfn_state_machine.privacy_erase.definition).States.NotSubjects.Type] == [
      "OnlySubjects",
      {
        Choices = [{ Condition = "{% $type($states.input.subjects) = 'string' and $contains($states.input.subjects, /^[0-9]+(,[0-9]+)*$/) %}", Next = "DeleteTheUsers" }]
        Default = "NotSubjects"
        Type    = "Choice"
      },
      "Fail",
    ]
    error_message = "The erasure's launcher starts for something else than user ids."
  }
  assert {
    condition = { for name, value in jsondecode(replace(aws_sfn_state_machine.privacy_erase.definition, local.contract.account.id, "@")).States.DeleteTheUsers.Arguments : name => jsonencode(value) if name != "CapacityProviderStrategy" } == {
      Cluster              = "\"arn:aws:made:::cluster\""
      NetworkConfiguration = jsonencode({ AwsvpcConfiguration = { AssignPublicIp = "DISABLED", SecurityGroups = ["sg-tasks"], Subnets = ["subnet-private"] } })
      Overrides            = jsonencode({ ContainerOverrides = [{ Environment = [{ Name = "ERASE_SUBJECTS", Value = "{% $states.input.subjects %}" }], Name = "erase" }] })
      TaskDefinition       = "\"arn:aws:ecs:ap-northeast-2:@:task-definition/perfectory-platform-identity-erase\""
    }
    error_message = "The erasure's launcher starts another task, or overrides more than the user ids."
  }

  assert {
    condition = [
      aws_s3_bucket_public_access_block.inquiries.block_public_acls, aws_s3_bucket_public_access_block.inquiries.block_public_policy,
      aws_s3_bucket_public_access_block.inquiries.ignore_public_acls, aws_s3_bucket_public_access_block.inquiries.restrict_public_buckets,
    ] == [true, true, true, true]
    error_message = "A customer's mail may be read by anyone."
  }

  # What a task is told of the tables' catalog, as a lane's run is (collect_lane.py glue_client).
  assert {
    condition = local.glue_catalog == {
      FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER = "aws_glue"
      FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI      = "https://glue.ap-northeast-2.amazonaws.com/iceberg"
      FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE        = "${local.contract.account.id}"
    }
    error_message = "A task of this stack is told another place of the tables than a lane's run."
  }
}

run "what_cannot_be_taken_back_is_told" {
  command = plan
  plan_options {
    target = [aws_cloudwatch_event_target.keep, aws_cloudwatch_event_target.root_sign_in]
  }

  # A refused try is told too: nothing here asks how a call ended. Left out are the copies made to be deleted.
  assert {
    condition = [for each in jsondecode(aws_cloudwatch_event_rule.keep.event_pattern).detail["$or"] : jsonencode(each)] == [
      jsonencode({ eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } }),
      jsonencode({
        eventName = [
          "DeleteBackupPlan",
          "DeleteBackupSelection",
          "DeleteBackupVaultLockConfiguration",
          "DeleteRecoveryPoint",
          "DeleteDBInstanceAutomatedBackup",
          "DeleteSecret",
          "DisableKey",
          "ScheduleKeyDeletion",
        ]
      }),
      jsonencode({
        eventName         = ["DeleteDBInstance"]
        requestParameters = { dBInstanceIdentifier = [{ exists = false }, { anything-but = { wildcard = ["perfectory-platform-restored-*", "awsbackup-restore-test-*"] } }] }
      }),
      jsonencode({ eventName = ["DeleteDBSnapshot"], requestParameters = { dBSnapshotIdentifier = [{ exists = false }, { anything-but = { wildcard = ["*-pre-apply-*", "awsbackup:*"] } }] } }),
      jsonencode({
        eventName         = ["ModifyDBInstance"]
        requestParameters = { "$or" = [{ deletionProtection = [false] }, { backupRetentionPeriod = [{ numeric = ["<", 7] }] }, { newDBInstanceIdentifier = [{ exists = true }] }] }
      }),
      jsonencode({
        eventName         = ["DeleteBucketLifecycle", "PutBucketLifecycle", "PutBucketVersioning"]
        requestParameters = { bucketName = ["perfectory-platform-member-keys-${local.contract.account.id}", "perfectory-platform-customer-photos-copy"] }
      }),
    ]
    error_message = "A call that cannot be taken back is not told, or one of every day is."
  }
  assert {
    condition     = [jsondecode(aws_cloudwatch_event_rule.keep.event_pattern).source, keys(jsondecode(aws_cloudwatch_event_rule.keep.event_pattern)), keys(jsondecode(aws_cloudwatch_event_rule.keep.event_pattern).detail)] == [["aws.backup", "aws.kms", "aws.rds", "aws.s3", "aws.secretsmanager", "aws.signin"], ["detail", "source"], ["$or"]]
    error_message = "The rule hears other services, or asks more of an event."
  }
  assert {
    condition = [
      aws_cloudwatch_event_target.keep.arn, aws_cloudwatch_event_target.keep.role_arn, aws_cloudwatch_event_target.keep.rule == aws_cloudwatch_event_rule.keep.name,
      toset(regexall("<(\\w+)>", aws_cloudwatch_event_target.keep.input_transformer[0].input_template)[*][0]) == toset(keys(aws_cloudwatch_event_target.keep.input_transformer[0].input_paths)),
      try(jsondecode(aws_cloudwatch_event_target.keep.input_transformer[0].input_template).source, "NO JSON"),
    ] == ["arn:aws:made:::alarms", "arn:aws:made:::alarm-ok", true, true, "custom"]
    error_message = "What cannot be taken back is told elsewhere, or in a form the channel does not show."
  }

  # CloudTrail records a root sign-in in one of these Regions, never this one.
  assert {
    condition = { for region, rule in aws_cloudwatch_event_rule.root_sign_in : region => [
      rule.region, rule.event_pattern, aws_cloudwatch_event_target.root_sign_in[region].region, replace(aws_cloudwatch_event_target.root_sign_in[region].arn, local.contract.account.id, "@"), aws_cloudwatch_event_target.root_sign_in[region].role_arn,
      ] } == {
      us-east-1 = [
        "us-east-1",
        jsonencode({ detail = { eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } }, source = ["aws.signin"] }),
        "us-east-1",
        "arn:aws:events:ap-northeast-2:@:event-bus/default",
        "arn:aws:made:::alarm-relay",
      ]
      us-east-2 = [
        "us-east-2",
        jsonencode({ detail = { eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } }, source = ["aws.signin"] }),
        "us-east-2",
        "arn:aws:events:ap-northeast-2:@:event-bus/default",
        "arn:aws:made:::alarm-relay",
      ]
      us-west-2 = [
        "us-west-2",
        jsonencode({ detail = { eventName = ["ConsoleLogin"], userIdentity = { type = ["Root"] } }, source = ["aws.signin"] }),
        "us-west-2",
        "arn:aws:events:ap-northeast-2:@:event-bus/default",
        "arn:aws:made:::alarm-relay",
      ]
    }
    error_message = "A root sign-in is not carried here from where CloudTrail records it."
  }
}

run "the_lanes_and_their_credentials" {
  command = plan
  plan_options {
    target = [
      aws_iam_role_policy.lane, aws_iam_role_policy.r2_vend, aws_secretsmanager_secret_policy.source, aws_secretsmanager_secret_policy.r2_mint_token, aws_iam_role_policy_attachment.lane_tables,
      aws_iam_role_policy_attachment.task_lane_tables, aws_lambda_alias.by_pnu_smoke, aws_lambda_alias.check_r2_list, aws_lambda_alias.source_delivery, aws_lambda_alias.privacy_erase, aws_lambda_alias.lane,
      aws_s3_bucket_lifecycle_configuration.customer_photos,
    ]
  }

  # The vendor alone reads the minting token.
  assert {
    condition = { for name, document in { vendor = data.aws_iam_policy_document.r2_vend, token = data.aws_iam_policy_document.r2_mint_token } : name => [for each in document.statement : replace(replace(join(" ", concat(
      [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
      [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
      [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")] } == {
      token  = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/r2_vend"]
      vendor = ["Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/r2_mint_token", "Allow logs:CreateLogStream,logs:PutLogEvents on arn:aws:made:::log/r2_vend:*"]
    }
    error_message = "The minting token is read by another, or the vendor may do more."
  }
  assert {
    condition     = alltrue([for each in concat([aws_secretsmanager_secret_policy.r2_mint_token], values(aws_secretsmanager_secret_policy.source)) : each.block_public_policy])
    error_message = "A slot's policy may open it to anyone."
  }

  # Lambda holds 4 KB of environment: the lanes go in the package.
  assert {
    condition = aws_lambda_function.r2_vend.environment[0].variables == tomap({
      BUCKET                  = "foundation-platform-lakehouse-prod"
      CREDENTIAL_TTL_SECONDS  = "3600"
      MINT_SECRET             = "perfectory-platform/r2-mint-token"
      TILE_DERIVATIVES_BUCKET = "foundation-platform-tile-derivatives-prod"
    })
    error_message = "The vendor is told something else."
  }
  assert {
    condition     = [for each in data.archive_file.r2_vend.source : jsondecode(each.content) == jsondecode(jsonencode(local.vendor_lanes)) if each.filename == "lanes.json"] == [true]
    error_message = "The vendor's package does not say the lanes."
  }

  # What an alias that is no lane is given, and that each is there under the contract's name.
  assert {
    condition = { for name, scope in local.vendor_lanes : name => jsonencode(scope) if !contains(keys(local.contract.collect.lanes), name) } == {
      by-pnu-smoke       = jsonencode({ read_prefixes = ["control/by-pnu-gate-sample/"], write_prefixes = [] })
      listing_photos     = jsonencode({ read_prefixes = [], write_prefixes = ["media/listing-photo/pending/", "media/listing-photo/sha256/", "media/listing-photo/public/", "media/listing-photo/pass-key"] })
      privacy_erase      = jsonencode({ read_prefixes = [], write_prefixes = ["media/listing-photo/sha256/", "media/listing-photo/public/"] })
      prod-check-r2-list = jsonencode({ read_prefixes = ["serving/", "bronze/", "tables/"], write_prefixes = [] })
      source_delivery    = jsonencode({ read_prefixes = ["bronze/"], write_prefixes = [] })
    }
    error_message = "A caller that is no lane reaches other objects."
  }
  assert {
    condition = { for name, alias in {
      by_pnu_smoke = aws_lambda_alias.by_pnu_smoke, check_r2_list = aws_lambda_alias.check_r2_list, source_delivery = aws_lambda_alias.source_delivery, privacy_erase = aws_lambda_alias.privacy_erase,
    } : name => alias.name } == { by_pnu_smoke = "by-pnu-smoke", check_r2_list = "prod-check-r2-list", privacy_erase = "privacy_erase", source_delivery = "source_delivery" }
    error_message = "A caller asks the vendor by another's alias."
  }
  assert {
    condition     = { for id, alias in aws_lambda_alias.lane : id => alias.name } == { for id in keys(local.contract.collect.lanes) : id => id }
    error_message = "A lane is not its own alias."
  }

  # Every lane writes what it declares and its own state, each where it is kept, and reads what it declares.
  assert {
    condition = [for id, lane in local.contract.collect.lanes : id if
      toset(concat(local.vendor_lanes[id].write_prefixes, local.lane_work[id].write)) != toset(concat(local.lane_prefixes[id].write_prefixes, ["collector-state/${id}/"], try([lane.tiles.work_prefix], []))) ||
      length(setsubtract(local.lane_prefixes[id].read_prefixes, concat(local.vendor_lanes[id].read_prefixes, local.lane_work[id].read, local.lane_work[id].write))) > 0 ||
      length(setsubtract(concat(local.vendor_lanes[id].read_prefixes, local.lane_work[id].read), local.lane_prefixes[id].read_prefixes)) > 0
    ] == []
    error_message = "A lane writes or reads other places than it declares."
  }
  assert {
    condition     = distinct(flatten([for id, work in local.lane_work : [for prefix in concat(work.write, work.read) : regex("^[a-z-]+/", prefix)]])) == tolist(["tiles/", "serving/", "work/"])
    error_message = "A place is in the work store that is R2's."
  }
  assert {
    condition     = distinct(flatten([for id in keys(local.contract.collect.lanes) : [for prefix in concat(local.vendor_lanes[id].write_prefixes, local.vendor_lanes[id].read_prefixes) : regex("^[a-z-]+/", prefix)]])) == tolist(["collector-state/", "bronze/", "media/", "serving/", "control/"])
    error_message = "A place is on R2 that is the work store's."
  }
  assert {
    condition = { for id in keys(local.contract.collect.lanes) : id => local.vendor_lanes[id].tile_prefixes if length(local.vendor_lanes[id].tile_prefixes) > 0 } == {
      admin_tile_bake   = ["gold/vector-tiles/releases/admin-", "tiles/admin/merged/", "gold/vector-tiles/runtime-manifest.json", "gold/vector-tiles/manifests/"]
      complex_tile_bake = ["gold/vector-tiles/releases/complex-", "tiles/complex/merged/", "gold/vector-tiles/runtime-manifest.json", "gold/vector-tiles/manifests/"]
      parcel_tile_bake  = ["gold/vector-tiles/releases/parcels-", "tiles/parcels/merged/", "gold/vector-tiles/runtime-manifest.json", "gold/vector-tiles/manifests/"]
      zoning_tile_bake  = ["gold/vector-tiles/releases/zoning-", "tiles/zoning/merged/", "gold/vector-tiles/runtime-manifest.json", "gold/vector-tiles/manifests/"]
    }
    error_message = "A lane reaches another unit's tiles, or the map's lists are not written."
  }

  # Three lanes' roles, whole: one that copies into our bucket, one with a source's key and tables, one that bakes tiles.
  assert {
    condition = { for id in ["customer_photo_copy", "map_edit_ledger", "parcel_tile_bake"] : id => [for each in data.aws_iam_policy_document.lane[id].statement : replace(replace(join(" ", concat(
      [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
      [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
      [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")] } == {
      customer_photo_copy = [
        "Allow lambda:InvokeFunction on arn:aws:made:::alias/lane/customer_photo_copy",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/runtime",
        "Allow s3:ListBucket on arn:aws:made:::customer-photos",
        "Allow s3:PutObject on arn:aws:made:::customer-photos/* when StringEquals s3:if-none-match *",
      ]
      map_edit_ledger = [
        "Allow lambda:InvokeFunction on arn:aws:made:::alias/lane/map_edit_ledger",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/publisher",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/source/FOUNDATION_PLATFORM_MAP_EDIT_READ_TOKEN",
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/map_edit_ledger/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/map_edit_ledger/client_secret",
        "Allow kms:Decrypt on kms:key/* when StringEquals kms:EncryptionContext:PARAMETER_ARN ssm:parameter/perfectory-lakekeeper-prod/principal/map_edit_ledger/client_secret when StringEquals kms:ViaService ssm.ap-northeast-2.amazonaws.com",
      ]
      parcel_tile_bake = [
        "Allow lambda:InvokeFunction on arn:aws:made:::alias/lane/parcel_tile_bake",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/publisher",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/source/FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN",
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/parcel_tile_bake/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/parcel_tile_bake/client_secret",
        "Allow kms:Decrypt on kms:key/* when StringEquals kms:EncryptionContext:PARAMETER_ARN ssm:parameter/perfectory-lakekeeper-prod/principal/parcel_tile_bake/client_secret when StringEquals kms:ViaService ssm.ap-northeast-2.amazonaws.com",
      ]
    }
    error_message = "A lane may do more, or no longer what it does."
  }
  # Its places in the work store: it writes its own and reads the rest.
  assert {
    condition = jsonencode({ for id, document in data.aws_iam_policy_document.lane_work : id => merge([for said in [document.statement] : { for each in said : "${each.sid}: ${join(",", each.actions)}" => sort(concat(tolist(each.resources), flatten([for when in each.condition : "${when.test} ${when.variable} ${join(",", sort(when.values))}"]))) } if said != null]...) }) == jsonencode({
      for id, work in local.lane_work : id => merge(
        length(concat(work.write, work.read)) == 0 ? {} : { "ListItsWorkPrefixes: s3:ListBucket" = sort(["arn:aws:s3:::perfectory-platform-work-${local.contract.account.id}", "StringLike s3:prefix ${join(",", sort([for prefix in concat(work.write, work.read) : "${prefix}*"]))}"]) },
        length(work.write) == 0 ? {} : { "WriteItsWorkPrefixes: s3:AbortMultipartUpload,s3:DeleteObject,s3:GetObject,s3:PutObject" = sort([for prefix in work.write : "arn:aws:s3:::perfectory-platform-work-${local.contract.account.id}/${prefix}*"]) },
        length(work.read) == 0 ? {} : { "ReadItsWorkPrefixes: s3:GetObject" = sort([for prefix in work.read : "arn:aws:s3:::perfectory-platform-work-${local.contract.account.id}/${prefix}*"]) },
      )
    })
    error_message = "A lane reaches other places of the work store."
  }
  # Every lane's: who may do what is said by which lanes do it.
  assert {
    condition = { for said, lanes in { for each in flatten([for id, document in data.aws_iam_policy_document.lane : [for each in document.statement : { id = id, said = "${each.sid}: ${coalesce(each.effect, "Allow")} ${join(",", each.actions)}" }]]) : each.said => each.id... } :
      said => length(lanes) > 3 ? "many" : join(",", lanes) } == {
      "AddToTheCustomerPhotoCopy: Allow s3:PutObject"                                                             = "customer_photo_copy"
      "AskTheVendorForThisLane: Allow lambda:InvokeFunction"                                                      = "many"
      "ChangeAndDeleteWhatItRestores: Allow rds:AddTagsToResource,rds:DeleteDBInstance,rds:ModifyDBInstance"      = "gongzzang_member_import"
      "DecryptItsClientSecret: Allow kms:Decrypt"                                                                 = "many"
      "FollowIt: Allow states:DescribeExecution"                                                                  = "gongzzang_member_import"
      "HandTheCopiesOn: Allow secretsmanager:PutSecretValue"                                                      = "gongzzang_member_import"
      "ListTheCustomerPhotoCopy: Allow s3:ListBucket"                                                             = "customer_photo_copy"
      "ListTheDatabases: Allow rds:DescribeDBInstances"                                                           = "gongzzang_member_import"
      "ReadItsCatalogClient: Allow ssm:GetParameters"                                                             = "many"
      "ReadItsSourceKeys: Allow secretsmanager:GetSecretValue"                                                    = "many"
      "ReadTheDatabaseRole: Allow secretsmanager:GetSecretValue"                                                  = "many"
      "RestoreItsSnapshots: Allow rds:RestoreDBInstanceFromDBSnapshot"                                            = "gongzzang_member_import"
      "StartTheTaskItHandsTo: Allow states:StartExecution"                                                        = "gongzzang_member_import"
      "UseTheSnapshotsKey: Allow kms:CreateGrant,kms:Decrypt,kms:DescribeKey,kms:GenerateDataKey*,kms:ReEncrypt*" = "gongzzang_member_import"
    }
    error_message = "A lane has a right no other lane of its kind has."
  }

  # It deletes a database it restored alone.
  assert {
    condition     = flatten([for each in data.aws_iam_policy_document.lane["gongzzang_member_import"].statement : each.resources if each.sid == "ChangeAndDeleteWhatItRestores"]) == ["arn:aws:rds:ap-northeast-2:${local.contract.account.id}:db:perfectory-platform-restored-*"]
    error_message = "A lane may delete a database that is no copy of its own."
  }

  # The database role is the runtime's unless the lane names its own.
  assert {
    condition = { for id, document in data.aws_iam_policy_document.lane : id => one([for each in document.statement : one(each.resources) if each.sid == "ReadTheDatabaseRole"]) } == {
      for id, lane in local.contract.collect.lanes : id => "arn:aws:made:::secret/${try(lane.database, "runtime")}"
    }
    error_message = "A lane connects as another database role."
  }

  # A source's key is refused everyone but who names it.
  assert {
    condition = { for name, document in data.aws_iam_policy_document.source_secret : name => [for each in document.statement : replace(replace(join(" ", concat(
      [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
      [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
      [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")] } == {
      DATA_GO_KR_SERVICE_KEY = [
        "Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane,arn:aws:made:::role/lane,arn:aws:made:::role/member_api_execution,arn:aws:iam::@:role/perfectory-platform-identity-member_import-execution,arn:aws:made:::role/member_standing",
      ]
      FOUNDATION_PLATFORM_API_LOAD_TOKEN             = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/load"]
      FOUNDATION_PLATFORM_BUILDING_LOAD_TOKEN        = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/load"]
      FOUNDATION_PLATFORM_JUSO_APP_KEY               = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane/juso_electronic_map"]
      FOUNDATION_PLATFORM_MAP_EDIT_OBSERVE_TOKEN     = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/code_server"]
      FOUNDATION_PLATFORM_MAP_EDIT_READ_TOKEN        = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane"]
      FOUNDATION_PLATFORM_MAP_EDIT_STAFF_WRITE_TOKEN = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:iam::@:role/perfectory-platform-staff-execution"]
      FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN = [
        "Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane,arn:aws:made:::role/lane,arn:aws:made:::role/lane,arn:aws:made:::role/task_lane,arn:aws:made:::role/task_lane,arn:aws:made:::role/task_lane",
      ]
      FOUNDATION_PLATFORM_PARCEL_LOAD_TOKEN    = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/load"]
      FOUNDATION_PLATFORM_SEARCH_INDEX_API_KEY = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane,arn:aws:made:::role/data_api_execution"]
      FOUNDATION_PLATFORM_TILE_LOAD_TOKEN      = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/load"]
      GONGZZANG_LOAD_TOKEN                     = ["Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/load,arn:aws:made:::role/gongzzang_execution"]
      VWORLD_LOGIN = [
        "Deny secretsmanager:GetSecretValue on * by * * when ArnNotEquals aws:PrincipalArn arn:aws:made:::role/lane,arn:aws:made:::role/lane,arn:aws:made:::role/lane,arn:aws:made:::role/task_lane",
      ]
    }
    error_message = "A source's key is read by one that does not name it, or not by one that does."
  }

  # IAM caps a name at 64 (collect_lane.py lane_role_name says the same).
  assert {
    condition = [for id, role in aws_iam_role.lane : id if "${role.path}${role.name}" != join("", ["/perfectory-platform/run/",
      length("perfectory-platform-${local.contract.collect.lanes[id].role}") <= 64 ? "perfectory-platform-${local.contract.collect.lanes[id].role}" :
      "${substr("perfectory-platform-${local.contract.collect.lanes[id].role}", 0, 55)}-${substr(sha256("perfectory-platform-${local.contract.collect.lanes[id].role}"), 0, 8)}",
    ])] == []
    error_message = "A lane's role has another name than its run asks for."
  }
  assert {
    condition     = [max([for role in aws_iam_role.lane : length(role.name)]...), length(distinct([for role in aws_iam_role.lane : role.name])) == length(local.contract.collect.lanes)] == [64, true]
    error_message = "Two lanes share a role, or IAM refuses a name."
  }

  # The tables, by the declaration. What a lane moves is named by what its names begin with, and no other table's begins so.
  assert {
    condition = jsonencode({ for id, document in data.aws_iam_policy_document.lane_tables : id => distinct([for each in document.statement : "${each.sid}: ${join(",", each.actions)}"]) }) == jsonencode({
      for id, grants in local.lakekeeper_lanes : id => concat(["ReadWhatItSelects: glue:GetCatalog,glue:GetDatabase,glue:GetTable", "ReadTheTablesFiles: s3:GetObject"],
      length(concat(try(grants.write, []), try(grants.pin, []))) > 0 ? ["MoveWhatItWrites: glue:GetTable,glue:UpdateTable"] : [])
    })
    error_message = "A lane makes, drops or moves tables it does not write."
  }
  assert {
    condition = { for id, document in data.aws_iam_policy_document.lane_tables : id => sort(flatten([for each in document.statement : [for table in local.declared : table
      if anytrue([for named in each.resources : can(regex("^${replace(replace(element(split(":table/", named), 1), "/", "[.]"), "*", ".*")}$", table)) if strcontains(named, ":table/")])] if each.sid == "MoveWhatItWrites"])) } == {
      for id, grants in local.lakekeeper_lanes : id => sort(distinct(concat(try(grants.write, []), try(grants.pin, []))))
    }
    error_message = "A lane moves a table the declaration does not grant it, or cannot move one it does."
  }
  assert {
    condition = { for id, document in data.aws_iam_policy_document.lane_tables : id => sort(flatten([for each in document.statement : [for named in each.resources : replace(element(split(":table/", named), 1), "/", ".") if strcontains(named, ":table/")] if each.sid == "ReadWhatItSelects"])) } == {
      for id, grants in local.lakekeeper_lanes : id => sort(distinct([for table in concat(try(grants.select, []), try(grants.mark, [])) : table if !contains(concat(try(grants.write, []), try(grants.pin, [])), table)]))
    }
    error_message = "A lane reads other tables than the declaration grants it."
  }
  # Its files by the folder the table's own begins with.
  assert {
    condition = { for id, document in data.aws_iam_policy_document.lane_files : id => sort(flatten([for each in document.statement : [for table, folder in local.table_folders : table
      if anytrue([for named in each.resources : can(regex("^${replace(replace(named, "arn:aws:s3:::foundation-platform-lakehouse-prod/tables/", ""), "*", ".*")}$", "${replace(folder, ".", "/")}-0000"))])]])) } == {
      for id, grants in local.lakekeeper_lanes : id => sort(distinct(concat(try(grants.write, []), try(grants.pin, [])))) if length(concat(try(grants.write, []), try(grants.pin, []))) > 0
    }
    error_message = "A lane adds files to a table it does not write, or cannot to one it does."
  }
  # A table named anew keeps its folder (contract lakehouse.folders).
  assert {
    condition     = flatten(data.aws_iam_policy_document.lane_files["silver_refresh_land_forest_ledger"].statement[*].resources) == ["arn:aws:s3:::foundation-platform-lakehouse-prod/tables/silver/land_forest_ledger*"]
    error_message = "A table named anew lost its folder."
  }
  assert {
    condition     = distinct([for each in data.aws_iam_policy_document.lane_files : jsonencode([for said in each.statement : said.actions])]) == tolist([jsonencode([["s3:AbortMultipartUpload", "s3:PutObject"]])])
    error_message = "A lane may do more with its tables' files than add to them."
  }
  # A kind of right this file does not read would give a lane nothing, and no one would say so.
  assert {
    condition     = length(setsubtract(flatten([for grants in local.lakekeeper_lanes : keys(grants)]), ["select", "write", "mark", "pin"])) == 0
    error_message = "The declaration grants a right no role is given."
  }
  assert {
    condition     = length(setsubtract(keys(local.contract.lakehouse.folders), [for table in local.declared : trimsuffix(table, "__current")])) == 0
    error_message = "A folder of an older name is of no declared table."
  }
  # Its run's role and, where its command runs in a task, the task's take both.
  assert {
    condition     = [toset(keys(aws_iam_role_policy_attachment.lane_tables)), toset(keys(aws_iam_role_policy_attachment.task_lane_tables))] == [toset(keys(local.lakekeeper_lanes)), toset([for id, lane in local.contract.collect.lanes : id if contains(keys(local.lakekeeper_lanes), id) && (can(lane.task) || can(lane.files.task))])]
    error_message = "A role a lane has lacks its tables' rights."
  }
  assert {
    condition     = [for id, role in aws_iam_role_policy_attachment.lane_tables : id if role.role != aws_iam_role.lane[id].name] == []
    error_message = "A lane's run has another lane's tables."
  }
  assert {
    condition     = [for id, document in data.aws_iam_policy_document.lane : id if document.source_policy_documents != tolist(concat([data.aws_iam_policy_document.lane_work[id].json], try([data.aws_iam_policy_document.lane_files[id].json], [])))] == []
    error_message = "A lane takes in another lane's places."
  }

  # The second copy of the customers' photos: an overwritten or deleted one stays for the contract's days, a current one for good.
  assert {
    condition = [aws_s3_bucket.customer_photos.bucket, aws_s3_bucket_versioning.customer_photos.versioning_configuration[0].status,
    [for each in aws_s3_bucket_lifecycle_configuration.customer_photos.rule : [each.status, each.noncurrent_version_expiration[0].noncurrent_days, length(each.expiration)]]] == ["perfectory-platform-customer-photos-copy", "Enabled", [["Enabled", 30, 0]]]
    error_message = "The copy of the customers' photos does not keep what was overwritten, or lets a current one go."
  }
}

run "the_production_checks" {
  command = plan
  plan_options {
    target = [
      aws_iam_role_policy.check_catalog, aws_iam_role_policy.check_r2_list, aws_iam_role_policy.check_database_load, aws_iam_role_policy.check_alarm_drill, aws_iam_role_policy.check_execution, aws_iam_role_policy.check_launcher,
      aws_iam_role_policy.load, aws_iam_role_policy_attachment.check_reader, aws_sfn_state_machine.check, aws_ecs_task_definition.check, aws_ecs_task_definition.load, aws_vpc_security_group_egress_rule.load_https,
      aws_s3_bucket_lifecycle_configuration.load_results, aws_cloudwatch_metric_alarm.edge_probe_silent,
    ]
  }

  # The reader only reads, and no secret's value, parameter or object.
  assert {
    condition = [for each in flatten([for each in data.aws_iam_policy_document.reader.statement : [for action in each.actions : "${coalesce(each.effect, "Allow")} ${action}"]]) : each
    if !can(regex("^Allow [a-z-]+:(Describe|Filter|Get|List|Lookup|StartQuery|StopQuery)", each)) || can(regex("GetSecretValue|GetParameter|GetObject|s3:|kms:|ssm:", each))] == []
    error_message = "The reader policy does more than read what the platform says of itself."
  }
  assert {
    condition     = [aws_iam_policy.reader.name, aws_iam_role_policy_attachment.check_reader.policy_arn, aws_iam_role_policy_attachment.check_reader.role == aws_iam_role.check.name] == ["perfectory-platform-reader", "arn:aws:made:::policy/reader", true]
    error_message = "The check's role holds another policy than the reader."
  }
  assert {
    condition = { for name, document in {
      catalog   = data.aws_iam_policy_document.check_catalog, r2_list = data.aws_iam_policy_document.check_r2_list, database_load = data.aws_iam_policy_document.check_database_load, alarm_drill = data.aws_iam_policy_document.check_alarm_drill,
      execution = data.aws_iam_policy_document.check_execution, launcher = data.aws_iam_policy_document.check_launcher, load = data.aws_iam_policy_document.load,
      } : name => [for each in document.statement : replace(replace(join(" ", concat(
        [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
        [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
        [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")]
      } == {
      alarm_drill = ["Allow cloudwatch:SetAlarmState on arn:aws:made:::alarm/edge-probe-silent"]
      catalog = [
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret",
      ]
      database_load = ["Allow rds:DescribeDBInstances on rds:db:*", "Allow pi:DescribeDimensionKeys on pi:metrics/rds/*"]
      execution     = ["Allow logs:CreateLogStream,logs:PutLogEvents on arn:aws:made:::log/check:log-stream:*"]
      launcher = [
        "Allow ecs:RunTask on ecs:task-definition/perfectory-platform-check:*,ecs:task-definition/perfectory-platform-load:* when ArnEquals ecs:cluster arn:aws:made:::cluster",
        "Allow ecs:DescribeTasks,ecs:StopTask on ecs:task/perfectory-platform/*",
        "Allow iam:PassRole on arn:aws:made:::role/check,arn:aws:made:::role/check_execution,arn:aws:made:::role/load when StringEquals iam:PassedToService ecs-tasks.amazonaws.com",
        "Allow events:DescribeRule,events:PutRule,events:PutTargets on events:rule/StepFunctionsGetEventsForECSTaskRule",
      ]
      load = [
        "Allow s3:AbortMultipartUpload,s3:PutObject on arn:aws:made:::load-results/runs/*",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/source",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/identity_load_clients",
        "Allow ssm:GetParameters on ssm:parameter/perfectory-lakekeeper-prod/catalog/catalog_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/scope,ssm:parameter/perfectory-lakekeeper-prod/catalog/token_uri,ssm:parameter/perfectory-lakekeeper-prod/catalog/warehouse,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_id,ssm:parameter/perfectory-lakekeeper-prod/principal/checker/client_secret",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/identity_synthetic",
        "Allow ssm:GetParameter on arn:aws:made:::parameter/sign-in-probe",
        "Allow cloudwatch:GetMetricData on *",
      ]
      r2_list = ["Allow lambda:InvokeFunction on arn:aws:made:::alias/check_r2_list"]
    }
    error_message = "A check, its load or its launcher may do more, or no longer what it does."
  }
  assert {
    condition = { for name, policy in {
      catalog   = aws_iam_role_policy.check_catalog, r2_list = aws_iam_role_policy.check_r2_list, database_load = aws_iam_role_policy.check_database_load, alarm_drill = aws_iam_role_policy.check_alarm_drill,
      execution = aws_iam_role_policy.check_execution, launcher = aws_iam_role_policy.check_launcher, load = aws_iam_role_policy.load,
    } : name => policy.role } == { alarm_drill = "check", catalog = "check", database_load = "check", execution = "check_execution", launcher = "check_launcher", load = "load", r2_list = "check" }
    error_message = "A check's policy is another role's."
  }
  assert {
    condition     = aws_cloudwatch_metric_alarm.edge_probe_silent.alarm_name == "perfectory-platform-edge-probe-not-running"
    error_message = "The drill sets another alarm (alarm_checks.py DRILL_ALARM)."
  }

  # The launcher admits the declared checks alone and puts in nothing but the name, the arguments and the size.
  assert {
    condition     = [aws_sfn_state_machine.check.name, aws_sfn_state_machine.check.type, aws_sfn_state_machine.check.role_arn, jsondecode(aws_sfn_state_machine.check.definition).QueryLanguage, jsondecode(aws_sfn_state_machine.check.definition).StartAt] == ["perfectory-platform-check", "STANDARD", "arn:aws:made:::role/check_launcher", "JSONata", "OnlyADeclaredCheck"]
    error_message = "The checks' launcher is another, or starts elsewhere."
  }
  assert {
    condition = jsondecode(aws_sfn_state_machine.check.definition).States.OnlyADeclaredCheck == { Type = "Choice", Default = "NotADeclaredCheck", Choices = [
      { Next = "LoadFromEveryInstance", Condition = "{% $states.input.check = 'load-test' and $type($states.input.args) = 'string' and $parse($states.input.args).scenario in ${jsonencode(keys(local.load_scenarios))} %}" },
      { Next = "RunTheCheck", Condition = "{% $type($states.input.check) = 'string' and $states.input.check in ${jsonencode(keys(local.contract.checks.names))} and $states.input.check != 'load-test' and $type($states.input.args) = 'string' %}" },
    ] }
    error_message = "The launcher admits what is no declared check."
  }
  assert {
    condition = { for name, state in {
      check = jsondecode(aws_sfn_state_machine.check.definition).States.RunTheCheck, load = jsondecode(aws_sfn_state_machine.check.definition).States.LoadFromEveryInstance.ItemProcessor.States.RunALoadInstance,
      } : name => { for key, value in merge(state.Arguments, { Resource = state.Resource }) : key => jsonencode(value) } } == {
      check = {
        CapacityProviderStrategy = jsonencode([{ CapacityProvider = "FARGATE_SPOT", Weight = 1 }])
        Cluster                  = "\"arn:aws:made:::cluster\""
        NetworkConfiguration     = jsonencode({ AwsvpcConfiguration = { AssignPublicIp = "DISABLED", SecurityGroups = ["sg-check"], Subnets = ["subnet-private"] } })
        Overrides = jsonencode({
          ContainerOverrides = [{ Command = "{% [$states.input.check, $states.input.args] %}", Name = "check" }]
          Cpu                = "{% $string($lookup(${jsonencode({ for name, check in local.contract.checks.names : name => check.cpu })}, $states.input.check)) %}"
          Memory             = "{% $string($lookup(${jsonencode({ for name, check in local.contract.checks.names : name => check.memory })}, $states.input.check)) %}"
        })
        Resource       = "\"arn:aws:states:::ecs:runTask.sync\""
        TaskDefinition = "\"arn:aws:made:::task/check\""
      }
      load = {
        CapacityProviderStrategy = jsonencode([{ CapacityProvider = "FARGATE", Weight = 1 }])
        Cluster                  = "\"arn:aws:made:::cluster\""
        NetworkConfiguration = jsonencode({
          AwsvpcConfiguration = {
            AssignPublicIp = "{% $parse($states.input.args).scenario in [\"identity_steps\",\"login_page_steps\"] ? 'DISABLED' : 'ENABLED' %}"
            SecurityGroups = ["sg-load"]
            Subnets        = "{% $parse($states.input.args).scenario in [\"identity_steps\",\"login_page_steps\"] ? [\"subnet-private\"] : [\"subnet-public\",\"subnet-public\"] %}"
          }
        })
        Overrides = jsonencode({
          ContainerOverrides = [
            {
              Command = "{% ['load-test', $string($merge([$parse($states.input.args), {'instance': $states.input.instance, 'instances': $states.input.instances, 'start_at': $states.input.start_at, 'run': $states.input.run}]))] %}"
              Name    = "check"
            },
          ]
          Cpu    = "{% $string($lookup(${jsonencode({ for name, scenario in local.load_scenarios : name => try(scenario.size, local.contract.checks.names["load-test"]) })}, $parse($states.input.args).scenario).cpu) %}"
          Memory = "{% $string($lookup(${jsonencode({ for name, scenario in local.load_scenarios : name => try(scenario.size, local.contract.checks.names["load-test"]) })}, $parse($states.input.args).scenario).memory) %}"
        })
        Resource       = "\"arn:aws:states:::ecs:runTask.sync\""
        TaskDefinition = "\"arn:aws:made:::task/load\""
      }
    }
    error_message = "The launcher starts another task, elsewhere, or overrides more of it."
  }
  # An instance that fails is its own result, and the others run on.
  assert {
    condition = [jsondecode(aws_sfn_state_machine.check.definition).States.LoadFromEveryInstance.Type, keys(jsondecode(aws_sfn_state_machine.check.definition).States.LoadFromEveryInstance),
      jsondecode(aws_sfn_state_machine.check.definition).States.LoadFromEveryInstance.ItemSelector.run, jsondecode(aws_sfn_state_machine.check.definition).States.LoadFromEveryInstance.ItemProcessor.States.RunALoadInstance.Catch] == [
      "Map",
      ["End", "ItemProcessor", "ItemSelector", "Items", "MaxConcurrency", "Type"],
      "{% $states.context.Execution.Name %}",
      [{ ErrorEquals = ["States.ALL"], Next = "AnInstanceThatFailed", Output = "{% $states.errorOutput %}" }],
    ]
    error_message = "A failed instance of a load test stops the others."
  }
  # The login's alone goes out from the address its rate limit exempts.
  assert {
    condition     = local.load_via_nat == tolist(["identity_steps", "login_page_steps"])
    error_message = "Another scenario's load goes through the NAT."
  }

  assert {
    condition = { for name, task in { check = aws_ecs_task_definition.check, load = aws_ecs_task_definition.load } : name => [
      task.family, task.task_role_arn, task.execution_role_arn, [for each in jsondecode(task.container_definitions) : "${each.name} ${join(" ", each.entryPoint)} ${try(each.stopTimeout, 30)} ${each.image == var.dagster_image}"],
      ] } == {
      check = ["perfectory-platform-check", "arn:aws:made:::role/check", "arn:aws:made:::role/check_execution", ["check python orchestration/foundation_dagster/prod_check.py 30 true"]]
      load  = ["perfectory-platform-load", "arn:aws:made:::role/load", "arn:aws:made:::role/check_execution", ["check python orchestration/foundation_dagster/prod_check.py 120 true"]]
    }
    error_message = "A check runs something else, or as another role."
  }
  assert {
    condition = [aws_vpc_security_group_egress_rule.load_https.from_port, aws_vpc_security_group_egress_rule.load_https.to_port, aws_vpc_security_group_egress_rule.load_https.security_group_id, aws_security_group.load.name,
    [for each in aws_s3_bucket_lifecycle_configuration.load_results.rule : [each.status, each.expiration[0].days]]] == [443, 443, "sg-load", "perfectory-platform-load", [["Enabled", 14]]]
    error_message = "A load test reaches more than HTTPS, or its files stay."
  }
}

run "the_restore_drill" {
  command = plan
  plan_options {
    target = [
      aws_cloudwatch_event_target.restore_completed, aws_cloudwatch_event_target.restore_validation_failed, aws_sfn_state_machine.restore_validation, aws_ecs_task_definition.restore_sign_in, aws_ecs_task_definition.restore_validation,
      aws_iam_role_policy.restore_sign_in, aws_iam_role_policy.restore_sign_in_execution, aws_iam_role_policy.restore_validation, aws_vpc_security_group_egress_rule.restore_sign_in_copy,
      aws_vpc_security_group_egress_rule.restore_validation_copy, aws_vpc_security_group_ingress_rule.restore_drill_from_sign_in, aws_vpc_security_group_ingress_rule.restore_drill_from_validation,
    ]
  }

  # A restore test that ended starts the check, and a check that ends badly is told.
  assert {
    condition = { for name, each in { completed = [aws_cloudwatch_event_rule.restore_completed, aws_cloudwatch_event_target.restore_completed], failed = [aws_cloudwatch_event_rule.restore_validation_failed, aws_cloudwatch_event_target.restore_validation_failed] } :
      name => [replace(each[0].event_pattern, local.contract.account.id, "@"), each[1].arn, each[1].role_arn] } == {
      completed = [
        jsonencode({
          detail      = { restoreTestingPlanArn = [{ wildcard = "arn:aws:backup:ap-northeast-2:@:restore-testing-plan:perfectory_platform_monthly-*" }], status = ["COMPLETED"] }
          detail-type = ["Restore Job State Change"]
          source      = ["aws.backup"]
        }),
        "arn:aws:made:::machine/restore_validation",
        "arn:aws:made:::role/restore_validation_start",
      ]
      failed = [
        jsonencode({
          detail      = { stateMachineArn = ["arn:aws:made:::machine/restore_validation"], status = ["FAILED", "TIMED_OUT", "ABORTED"] }
          detail-type = ["Step Functions Execution Status Change"]
          source      = ["aws.states"]
        }),
        "arn:aws:made:::alarms",
        "arn:aws:made:::alarm-ok",
      ]
    }
    error_message = "A restored copy is not checked, or a failed check is not told."
  }

  # Each step leads to the next, and one that fails to the check, which fails the restore for it.
  assert {
    condition = { for name, state in jsondecode(aws_sfn_state_machine.restore_validation.definition).States : name => join(" ", concat(
      [state.Type, "then", try(state.Next, try(state.Default, "the end"))], [for each in try(state.Choices, []) : "or ${each.Next} when ${each.Condition}"], [for each in try(state.Catch, []) : "failed ${join(",", each.ErrorEquals)} then ${each.Next}"],
      )) } == {
      Begin               = "Pass then HoldsTheCopyZitadel"
      CheckTheCopy        = "Task then the end"
      FindTheCopy         = "Task then OpenTheWayOut failed States.ALL then CheckTheCopy"
      HoldsTheCopyZitadel = "Choice then CheckTheCopy or FindTheCopy when {% $detail.sourceResourceArn = 'arn:aws:made:::platform-database' %}"
      OpenTheWayOut       = "Task then SignIn failed States.ALL then SignIn"
      SignIn              = "Task then CheckTheCopy failed States.ALL then CheckTheCopy"
    }
    error_message = "The drill skips a step, or stops before its verdict."
  }
  assert {
    condition     = [jsondecode(aws_sfn_state_machine.restore_validation.definition).StartAt, jsondecode(aws_sfn_state_machine.restore_validation.definition).States.CheckTheCopy.Arguments.Overrides.ContainerOverrides] == ["Begin", [{ Command = "{% [$string($merge([$detail, {'signIn': $signIn}]))] %}", Name = "restore-validation" }]]
    error_message = "The verdict does not hear how the sign-in ended."
  }
  # What opens is what restore_sign_in.py close shuts, to the letter.
  assert {
    condition = [jsondecode(aws_sfn_state_machine.restore_validation.definition).States.OpenTheWayOut.Resource, jsondecode(aws_sfn_state_machine.restore_validation.definition).States.OpenTheWayOut.Arguments] == [
      "arn:aws:states:::aws-sdk:ec2:authorizeSecurityGroupEgress",
      { GroupId = "sg-restore_sign_in", IpPermissions = [{ FromPort = 443, IpProtocol = "tcp", IpRanges = [{ CidrIp = "0.0.0.0/0" }], ToPort = 443 }] },
    ]
    error_message = "The drill opens another way out than it shuts."
  }
  assert {
    condition = { for key, value in jsondecode(aws_sfn_state_machine.restore_validation.definition).States.SignIn.Arguments : key => jsonencode(value) } == {
      CapacityProviderStrategy = jsonencode([{ CapacityProvider = "FARGATE", Weight = 1 }])
      Cluster                  = "\"arn:aws:made:::cluster\""
      NetworkConfiguration     = jsonencode({ AwsvpcConfiguration = { AssignPublicIp = "DISABLED", SecurityGroups = ["sg-restore_sign_in"], Subnets = ["subnet-private"] } })
      Overrides = jsonencode({
        ContainerOverrides = [
          { Environment = [{ Name = "COPY_HOST", Value = "{% $copyHost %}" }], Name = "close" },
          { Environment = [{ Name = "ZITADEL_DATABASE_POSTGRES_HOST", Value = "{% $copyHost %}" }], Name = "zitadel" },
        ]
      })
      TaskDefinition = "\"arn:aws:made:::task/restore_sign_in\""
    }
    error_message = "The sign-in runs elsewhere, or on another database than the copy."
  }

  # Zitadel waits for the shutting, has no database until the copy is named, and nothing there writes a log: no line could leave.
  assert {
    condition = { for each in jsondecode(aws_ecs_task_definition.restore_sign_in.container_definitions) : each.name => join(" ", concat(
      [each.essential ? "ends the task" : "beside it"], [for after in try(each.dependsOn, []) : "after ${after.containerName} ${after.condition}"], [for secret in try(each.secrets, []) : "told ${secret.name} from ${secret.valueFrom}"],
      can(each.logConfiguration) ? ["WRITES A LOG"] : [], [for set in try(each.environment, []) : "${set.name}=${set.value}" if strcontains(set.name, "HOST") || strcontains(set.value, "db.made.test") || contains(["WAYS_OUT", "SECURITY_GROUP"], set.name)],
      )) } == {
      close   = "beside it after image SUCCESS after trust SUCCESS SECURITY_GROUP=sg-restore_sign_in WAYS_OUT={\"accounts.perfectory.io\":[443],\"ec2.ap-northeast-2.amazonaws.com\":[443],\"email-smtp.ap-northeast-2.amazonaws.com\":[443,465,587]}"
      image   = "beside it"
      prove   = "ends the task after close SUCCESS told CLIENTS from arn:aws:made:::secret/identity_load_clients"
      trust   = "beside it"
      zitadel = "beside it after close SUCCESS told ZITADEL_MASTERKEY from arn:aws:made:::secret/identity_masterkey:masterkey:: told ZITADEL_DATABASE_POSTGRES_USER_PASSWORD from arn:aws:made:::secret/identity-database:zitadel:: told ZITADEL_DATABASE_POSTGRES_ADMIN_PASSWORD from arn:aws:made:::secret/identity-database:zitadel::"
    }
    error_message = "A copy's Zitadel may reach someone, or the live database."
  }
  assert {
    condition = { for name, document in {
      sign_in = data.aws_iam_policy_document.restore_sign_in, sign_in_execution = data.aws_iam_policy_document.restore_sign_in_execution, sign_in_launcher = data.aws_iam_policy_document.restore_sign_in_launcher, check = data.aws_iam_policy_document.restore_validation,
      } : name => [for each in document.statement : replace(replace(join(" ", concat(
        [coalesce(each.effect, "Allow"), try(join(",", each.actions), "NO ACTIONS"), "on", try(join(",", each.resources), "")],
        [for who in each.principals : "by ${who.type} ${join(",", who.identifiers)}"],
        [for when in each.condition : "when ${when.test} ${when.variable} ${join(",", when.values)}"],
      )), local.contract.account.id, "@"), "/arn:aws:([a-z0-9-]+):ap-northeast-2:@:/", "$1:")]
      } == {
      check = [
        "Allow rds:DescribeDBInstances on rds:db:*",
        "Allow secretsmanager:GetSecretValue on secretsmanager:secret:rds!db-*",
        "Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/identity_masterkey",
        "Allow backup:PutRestoreValidationResult on *",
      ]
      sign_in           = ["Allow ec2:RevokeSecurityGroupEgress on arn:aws:made:::sg/restore_sign_in"]
      sign_in_execution = ["Allow secretsmanager:GetSecretValue on arn:aws:made:::secret/identity-database,arn:aws:made:::secret/identity_load_clients,arn:aws:made:::secret/identity_masterkey"]
      sign_in_launcher = [
        "Allow ecs:RunTask on ecs:task-definition/perfectory-platform-restore-sign-in:* when ArnEquals ecs:cluster arn:aws:made:::cluster",
        "Allow iam:PassRole on arn:aws:made:::role/restore_sign_in,arn:aws:made:::role/restore_sign_in_execution when StringEquals iam:PassedToService ecs-tasks.amazonaws.com",
        "Allow rds:DescribeDBInstances on rds:db:*",
        "Allow ec2:AuthorizeSecurityGroupEgress on ec2:security-group-rule/*,arn:aws:made:::sg/restore_sign_in",
      ]
    }
    error_message = "The drill may do more, or no longer what it does."
  }
  assert {
    condition = { for name, rule in {
      sign_in_out = aws_vpc_security_group_egress_rule.restore_sign_in_copy, check_out = aws_vpc_security_group_egress_rule.restore_validation_copy, copy_in_sign_in = aws_vpc_security_group_ingress_rule.restore_drill_from_sign_in, copy_in_check = aws_vpc_security_group_ingress_rule.restore_drill_from_validation,
      } : name => "${rule.security_group_id} ${rule.ip_protocol} ${rule.from_port}-${rule.to_port} ${rule.referenced_security_group_id}" } == {
      check_out       = "sg-restore_validation tcp 5432-5432 sg-copy"
      copy_in_check   = "sg-copy tcp 5432-5432 sg-restore_validation"
      copy_in_sign_in = "sg-copy tcp 5432-5432 sg-restore_sign_in"
      sign_in_out     = "sg-restore_sign_in tcp 5432-5432 sg-copy"
    }
    error_message = "The copy is reached by another, or on another port."
  }

  # Each drilled instance with the databases it must hold.
  assert {
    condition = { for each in jsondecode(aws_ecs_task_definition.restore_validation.container_definitions)[0].environment : each.name => each.value if each.name == "RESTORE_EXPECTED_DATABASES" } == {
      RESTORE_EXPECTED_DATABASES = jsonencode({ perfectory-lakekeeper-prod = ["lakekeeper", "openfga"], perfectory-platform = ["dagster", "foundation"] })
    }
    error_message = "A restored instance is not asked for all its databases."
  }
}
