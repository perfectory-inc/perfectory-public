# The services, the runs and the checks of the platform account, on what infra/aws-base made (base.tf finds it). The
# account, the names, the sizes and where the images come from are config/aws-platform.contract.json's; the stack also
# reads the version contract and keeps mechanical constants (ports, timings) in its .tf files. The provider refuses every
# account but the contract's, so an apply under the wrong profile stops before it reads or changes anything.

locals {
  contract = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  # Every role this stack makes carries the CI identity's boundary (infra/aws-ci): the apply role
  # may make and change a role only with it on.
  workload_boundary = "arn:aws:iam::${local.contract.account.id}:policy${local.contract.ci.path}${local.contract.ci.boundary}"
  # Every service container's health-check rhythm; each container adds its own command and startPeriod.
  health_check = { interval = 15, timeout = 5, retries = 4 }
  # Our services' commands, which the flow test (e2e) runs too.
  health_commands = local.contract.ecs.health_checks
  # A service's own GET (its port, its path) for a health check, in the shell: a Python started for it every 15 seconds
  # used up the half vCPU the whole task shares, and the requests of that moment waited (2026-12-24, the data API).
  http_health = "exec 3<>/dev/tcp/127.0.0.1/%s && printf 'GET %s HTTP/1.0\\r\\n\\r\\n' >&3 && head -1 <&3 | grep -q ' 200 '"
  # Every service's deploy, here alone: a deployment whose new tasks never turn healthy stops and goes back to the
  # last one that did (ECS deployment circuit breaker), so no service is ever left with no healthy task by a deploy.
  deployment_circuit_breaker = { enable = true, rollback = true }
  # cloudflared: the port its tunnels dial Cloudflare's edge on, and the loopback metrics listener its health check asks.
  tunnel_edge_port = 7844
  tunnel_metrics   = "127.0.0.1:20241"
  # On SIGTERM cloudflared takes no new request and waits this long for those in flight: its default, 30 s, is ECS's
  # stopTimeout, whose SIGKILL would cut the last of them. ECS stops a task's containers in reverse of dependsOn, so
  # the tunnel drains while what it serves still runs.
  tunnel_environment = [
    { name = "TUNNEL_METRICS", value = local.tunnel_metrics },
    { name = "TUNNEL_GRACE_PERIOD", value = "25s" },
  ]
  # What every service of ours made by the module (service/) shares. The subnet is the NAT's zone's, as the one-off tasks'
  # (network.egress): no traffic crosses zones.
  service_platform = {
    project          = local.project
    region           = local.contract.region
    cluster          = aws_ecs_cluster.platform.id
    vpc              = data.aws_vpc.platform.id
    subnets          = local.egress_subnets
    tasks_group      = data.aws_security_group.tasks.id
    boundary         = local.workload_boundary
    trust            = data.aws_iam_policy_document.ecs_tasks_assume.json
    retention_days   = local.contract.logs.retention_days
    health_check     = local.health_check
    circuit_breaker  = local.deployment_circuit_breaker
    tunnel_port      = local.tunnel_edge_port
    tunnel_metrics   = local.tunnel_metrics
    tunnel_variables = local.tunnel_environment
    answers          = jsondecode(file("${path.module}/../../config/promises.contract.json")).answers
    door             = local.service_door
  }
}

terraform {
  required_version = "1.13.13"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "6.72.0"
    }
    # The credential vendor's package (collect.tf).
    archive = {
      source  = "hashicorp/archive"
      version = "2.8.1"
    }
  }
  # In the account's state bucket (infra/aws-base main.tf). OpenTofu resolves locals in the backend at init.
  backend "s3" {
    bucket              = local.contract.state.bucket
    key                 = local.contract.state.key
    region              = local.contract.region
    allowed_account_ids = [local.contract.account.id]
    use_lockfile        = true
    encrypt             = true
  }
}

# The release this stack was applied from (scripts/deploy/aws-stack.py variables). Its state keeps it, so no run applies an
# older release over a newer one (2026-12-21: a rerun of an old aws-apply run applied its release, and identity went back
# to a five-connection pool); a newer or the same release applies.
variable "source_commit" {
  type = string
  validation {
    condition     = can(regex("^[0-9a-f]{40}$", var.source_commit))
    error_message = "source_commit is a 40-hex commit."
  }
}

output "source_commit" {
  value = var.source_commit
}

provider "aws" {
  region              = local.contract.region
  allowed_account_ids = [local.contract.account.id]
  default_tags {
    tags = local.contract.tags
  }
}
