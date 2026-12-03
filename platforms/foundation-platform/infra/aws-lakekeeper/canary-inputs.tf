# What the upgrade canary proves (root ADR-0633 and its 2026-12-03 addendum): the files config/lakekeeper-canary.contract.json
# upgrade_canary.inputs names (Lakekeeper's and OpenFGA's pins, prod's config, the reconciler, the canary itself) and
# PostgreSQL's pin. The release's image changes prod's plan on every release; this resource changes only when one of
# those does, and aws-apply runs the canary before a prod apply only then (2026-12-03: 12.5 min on every apply).
locals {
  repository    = "${path.module}/../../../.."
  canary_inputs = jsondecode(file("${path.module}/../../config/lakekeeper-canary.contract.json")).upgrade_canary.inputs
}

resource "terraform_data" "canary_inputs" {
  input = sha256(join("\n", concat([local.postgres_image], flatten([
    for pattern in local.canary_inputs : [
      for name in sort(fileset(local.repository, pattern)) : "${name} ${filesha256("${local.repository}/${name}")}"
    ]
  ]))))
  lifecycle {
    precondition {
      condition     = alltrue([for pattern in local.canary_inputs : length(fileset(local.repository, pattern)) > 0])
      error_message = "Every upgrade_canary.inputs pattern of config/lakekeeper-canary.contract.json names at least one file."
    }
  }
}
