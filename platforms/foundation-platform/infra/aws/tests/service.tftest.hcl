# What a service's folder says and what its module makes of it (../service): a misspelt key in a service.json fails the plan,
# instead of leaving the service without what it names, and a service has the alarms of its door and no other.
# No credential: the provider is mocked and every value is synthetic.
mock_provider "aws" {
  mock_data "aws_iam_policy_document" {
    defaults = { json = "{}" }
  }
  # The provider reads these as ARNs before it plans what takes them.
  mock_resource "aws_iam_role" {
    defaults = { arn = "arn:aws:iam::000000000000:role/synthetic" }
  }
  mock_resource "aws_lb_target_group" {
    defaults = { arn = "arn:aws:elasticloadbalancing:ap-northeast-2:000000000000:targetgroup/synthetic/0" }
  }
}

variables {
  name              = "synthetic"
  group_description = "synthetic"
  image             = "synthetic"
  health            = ["CMD", "synthetic"]
  calls             = {}
  environment       = {}
  secrets           = {}
  tunnel            = { image = "synthetic", token = "synthetic" }
  platform = {
    project          = "synthetic"
    region           = "synthetic"
    cluster          = "synthetic"
    vpc              = "synthetic"
    subnets          = []
    tasks_group      = "synthetic"
    boundary         = null
    trust            = "{}"
    retention_days   = 30
    health_check     = { interval = 1, retries = 1 }
    circuit_breaker  = { enable = true, rollback = true }
    tunnel_port      = 1
    tunnel_metrics   = "synthetic"
    tunnel_variables = []
    answers          = { good_percent = 99, fast_percent = 90, write_ms = 2000, page_ms = 3000 }
    door = {
      balancer       = "synthetic"
      listener       = "arn:aws:elasticloadbalancing:ap-northeast-2:000000000000:listener/app/synthetic/0/0"
      security_group = "synthetic"
      hostnames      = { synthetic = "synthetic.test" }
      drain_seconds  = 1
      variables      = {}
      health_check   = { path = "/", interval = 5, timeout = 2, healthy_threshold = 2, unhealthy_threshold = 2 }
    }
  }
  service = {
    port    = 1
    size    = { cpu = 256, memory = 512 }
    scaling = { min_tasks = 1 }
  }
}

run "a_misspelt_key_fails_the_plan" {
  command = plan
  module {
    source = "../service"
  }
  variables {
    service = {
      port    = 1
      size    = { cpu = 256, memory = 512 }
      scaling = { min_tasks = 1 }
      databse = { connections = 2 }
    }
  }
  expect_failures = [var.service]
}

# An alarm's limit is worked out of the promise.
run "a_service_with_a_door_has_its_three_alarms" {
  command = plan
  module {
    source = "../service"
  }
  variables {
    door = { front = "synthetic", paths = ["/v1/synthetic*"] }
  }
  assert {
    condition     = aws_cloudwatch_metric_alarm.failing[0].threshold == 10
    error_message = "Ten times the failures the promise allows."
  }
  assert {
    condition     = aws_cloudwatch_metric_alarm.slow[0].threshold == 2 && aws_cloudwatch_metric_alarm.slow[0].extended_statistic == "p90"
    error_message = "An API is slow by the promise's share and its longest kind."
  }
  assert {
    condition     = aws_cloudwatch_metric_alarm.down[0].treat_missing_data == "breaching"
    error_message = "With no server registered there is no number, and that is no server."
  }
}

run "a_service_with_no_door_has_none" {
  command = plan
  module {
    source = "../service"
  }
  assert {
    condition     = length(concat(aws_cloudwatch_metric_alarm.failing, aws_cloudwatch_metric_alarm.slow, aws_cloudwatch_metric_alarm.down)) == 0
    error_message = "The load balancer counts nothing of it: its alarm of no server would ring for good."
  }
}
