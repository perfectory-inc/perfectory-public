# What a service may not be fails the plan (../service): one whose service.json has a misspelt key, which would leave it
# without what the key names, and one whose door lets the public in to what only our own services ask.
# No credential: the provider is mocked and every value is synthetic.
mock_provider "aws" {
  mock_data "aws_iam_policy_document" {
    defaults = { json = "{}" }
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
    health_check     = {}
    circuit_breaker  = { enable = true, rollback = true }
    tunnel_port      = 1
    tunnel_metrics   = "synthetic"
    tunnel_variables = []
    door = {
      listener       = "synthetic"
      security_group = "synthetic"
      hostnames      = {}
      drain_seconds  = 1
      variables      = {}
      health_check   = { path = "/", interval = 1, timeout = 1, healthy_threshold = 1, unhealthy_threshold = 1 }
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

run "what_our_own_services_ask_has_no_path_from_outside" {
  command = plan
  module {
    source = "../service"
  }
  variables {
    door = { front = "synthetic", paths = ["/v1/synthetic*", "/internal/synthetic"] }
  }
  expect_failures = [var.door]
}
