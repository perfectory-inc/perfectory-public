# A misspelt key in a service.json fails the plan (../service), instead of leaving the service without what it names.
# No credential: the provider is mocked and every value is synthetic.
mock_provider "aws" {
  mock_data "aws_iam_policy_document" {
    defaults = { json = "{}" }
  }
}

run "a_misspelt_key_fails_the_plan" {
  command = plan
  module {
    source = "../service"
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
        drain_seconds  = { api = 1 }
        idle_seconds   = 1
        variables      = {}
        health_check   = { path = "/", interval = 1, timeout = 1, healthy_threshold = 1, unhealthy_threshold = 1 }
      }
    }
    service = {
      port    = 1
      size    = { cpu = 256, memory = 512 }
      scaling = { min_tasks = 1 }
      databse = { connections = 2 }
    }
  }
  expect_failures = [var.service]
}
