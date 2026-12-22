# The Worker's bindings held to the contract's size limit (ci.size_limits, cloudflare_workers_script) on a branch, with
# no credential: the providers are mocked (OpenTofu test, mock_provider) and the values are the configuration's own.
# main's plan holds the same limit (scripts/deploy/aws-stack.py oversized); a branch cannot plan this stack (its
# state holds secrets), so this is where a binding past 5 KB fails first (2026-12-21: the route table, Cloudflare 10054).
# Synthetic ids only.

mock_provider "cloudflare" {
  mock_data "cloudflare_zone" {
    defaults = { id = "00000000000000000000000000000000", zone_id = "00000000000000000000000000000000" }
  }
}
mock_provider "random" {}

mock_provider "aws" {
  mock_data "aws_secretsmanager_secret_version" {
    defaults = { secret_string = "{\"client_id\":\"synthetic\",\"client_secret\":\"synthetic\",\"org_id\":\"1\"}" } # gitleaks:allow (synthetic)
  }
}

variables {
  account_id        = "00000000000000000000000000000000"
  slack_webhook_url = "https://hooks.slack.com/services/synthetic"
  state_kms_key_id  = "alias/synthetic"
  state_kms_region  = "ap-northeast-2"
}

run "every_binding_is_within_the_contract_s_margin_of_its_limit" {
  # A plan only (an apply's cleanup destroys the whole stack, whose mail records need what no mock gives): the
  # Worker and what it takes, with its secrets' values known and synthetic.
  command = plan
  plan_options {
    target = [cloudflare_workers_script.api_edge]
  }
  override_resource {
    target = cloudflare_zero_trust_access_service_token.api_edge
    values = { client_id = "synthetic", client_secret = "synthetic" } # gitleaks:allow (synthetic)
  }
  override_resource {
    target = random_password.api_load_token
    values = { result = "synthetic" } # gitleaks:allow (synthetic)
  }

  variables {
    # The carrier's limit times its margin (the table's when it has none), from the contract alone.
    carrier        = jsondecode(file("../../config/aws-platform.contract.json")).ci.size_limits.carriers.cloudflare_workers_script
    binding_margin = try(jsondecode(file("../../config/aws-platform.contract.json")).ci.size_limits.carriers.cloudflare_workers_script.margin, jsondecode(file("../../config/aws-platform.contract.json")).ci.size_limits.margin)
  }

  # Each binding's size as main's plan counts it (aws-stack.py carried): the UTF-8 bytes of its text, else of its
  # json's JSON; base64 keeps 3 bytes in 4 characters, less one byte per padding `=`.
  assert {
    condition = alltrue([for name, size in {
      for binding in cloudflare_workers_script.api_edge.bindings : binding.name =>
      length(base64encode(binding.text != null && binding.text != "" ? binding.text : jsonencode(binding.json != null ? binding.json : ""))) * 3 / 4 - length(regexall("=", base64encode(binding.text != null && binding.text != "" ? binding.text : jsonencode(binding.json != null ? binding.json : ""))))
    } : size <= var.carrier.limit * var.binding_margin])
    error_message = "A binding of the API edge's Worker is above ${var.binding_margin} of its ${var.carrier.limit}-byte limit (contract ci.size_limits): ${nonsensitive(jsonencode({ for binding in cloudflare_workers_script.api_edge.bindings : binding.name => length(base64encode(binding.text != null && binding.text != "" ? binding.text : jsonencode(binding.json != null ? binding.json : ""))) * 3 / 4 - length(regexall("=", base64encode(binding.text != null && binding.text != "" ? binding.text : jsonencode(binding.json != null ? binding.json : "")))) }))} bytes (sizes only). Put a growing value in the module (as api-edge.mjs's ROUTES), not in a binding."
  }
}
