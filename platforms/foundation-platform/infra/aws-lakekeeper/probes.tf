# The probe programs of prod's one-off tasks (acceptance.tf, basin.tf): probes/acceptance.py and probes/basin.py with
# the shared probes/common.py (and probes/measure.py for acceptance), read from the release's image. The dev rig's
# per-principal probe tasks are retired (root ADR-0633): the upgrade canary runs probes/probe.py in CI's containers
# (scripts/ci/lakekeeper-canary.py), with this file's probe_environment (orchestration/tests/test_lakekeeper_canary.py).

locals {
  # A task's program: the shared part common.py, made the module `common`; prod's read-only measurements measure.py,
  # made the module `measure`; and the task's steps (acceptance.py, or the Basin resolver basin.py), which import from
  # them and run. They are read from the release image, which carries this directory
  # (orchestration/dagster/Dockerfile.aws): one ECS container definition holds at most 64 KiB, and acceptance.py with
  # measure.py inline grew past it (66,236 bytes refused, 2026-12-11, W121g). The loader is the entryPoint, which a
  # run's overrides cannot replace, and it pins each file's SHA-256: a file overridden at run time or an image of
  # another commit is refused, so the code a task runs is always its definition's. (The loader's text is part of each
  # task definition, so it stays as it was: a changed line would make both definitions anew and run the Basin task.)
  probe_tree = "/opt/foundation-platform/current/infra/aws-lakekeeper/probes"
  probe_program = { for steps in ["acceptance.py", "basin.py"] : steps => join("\n", concat([
    "import base64, gzip, hashlib, os, sys, types",
    "def source(name, pinned):",
    "    text = open(os.path.join('${local.probe_tree}', name), 'rb').read()",
    "    if hashlib.sha256(text).hexdigest() != pinned:",
    "        sys.exit(f'{name} is not the program this task definition pins')",
    "    return text.decode()",
    "common = types.ModuleType('common')",
    "exec(compile(source('common.py', '${sha256(file("${path.module}/probes/common.py"))}'), 'common.py', 'exec'), common.__dict__)",
    "sys.modules['common'] = common",
    ], steps == "acceptance.py" ? [
    "measure = types.ModuleType('measure')",
    "exec(compile(source('measure.py', '${sha256(file("${path.module}/probes/measure.py"))}'), 'measure.py', 'exec'), measure.__dict__)",
    "sys.modules['measure'] = measure",
    ] : [], [
    "exec(compile(source('${steps}', '${sha256(file("${path.module}/probes/${steps}"))}'), '${steps}', 'exec'), {'__name__': '__main__'})",
  ])) }
  probe_environment = {
    CATALOG_URL = local.catalog_url
    TOKEN_URL   = local.token_url
    SCOPE       = local.catalog_scope
    OTHER_SCOPE = local.env.identity.other_scope == null ? "" : "${aws_cognito_resource_server.catalog.identifier}/${local.env.identity.other_scope}"
    PRINCIPALS  = jsonencode({ for name, client in aws_cognito_user_pool_client.principal : name => client.id })
    WAREHOUSE   = jsonencode(local.env.warehouse)
  }
}

# The acceptance and Basin tasks' group: the one the catalog lets in besides the reconciler, the lanes and the checks.
resource "aws_security_group" "probe" {
  name        = "${local.name}-probe"
  description = "${local.env.title} acceptance task: no inbound"
  vpc_id      = data.aws_vpc.platform.id
  lifecycle {
    enabled = local.acceptance
  }
}

# Out: the token endpoint, image pulls, Basin and R2 over TLS; the catalog's port. No plain HTTP: the acceptance task
# loads the DuckDB extension files its image carries (root ADR-0559 §6).
resource "aws_vpc_security_group_egress_rule" "probe" {
  for_each = !local.acceptance ? {} : {
    https   = { port = 443, cidr = "0.0.0.0/0", group = null }
    catalog = { port = local.catalog.port, cidr = null, group = aws_security_group.catalog.id }
  }
  security_group_id            = aws_security_group.probe.id
  ip_protocol                  = "tcp"
  from_port                    = each.value.port
  to_port                      = each.value.port
  cidr_ipv4                    = each.value.cidr
  referenced_security_group_id = each.value.group
}

output "probe_security_group" {
  value = try(aws_security_group.probe.id, null)
}
