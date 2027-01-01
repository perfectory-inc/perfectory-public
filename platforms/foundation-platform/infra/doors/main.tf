# Which paths of the API's hostname are which service's, read from each service's public document, so that no path is
# written for a load balancer. Nothing is made here: infra/aws makes the load balancer's rules of it.
#
# Two services share a first word (/v1/staff, /v1/organizations), so a path goes by the shortest beginning that no other
# service's has, and whole where there is none.

locals {
  platform = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  services = { for folder in [for file in fileset(path.module, "../../services/*/service.json") : basename(dirname(file))] :
  trimprefix(folder, "foundation-") => jsondecode(file("${path.module}/../../services/${folder}/service.json")) }
  # {service: its paths, each {parameter} a *}, those that have no door yet too: they tell whose a beginning is.
  paths = { for api, document in local.platform.api_edge.apis : replace(api, "_", "-") => [
    for path in keys(jsondecode(file("${path.module}/../../${document}")).paths) : replace(path, "/\\{[^/}]+\\}/", "*")
  ] }
  beginnings = { for path in distinct(flatten(values(local.paths))) : path => compact([
    regex("^/v1/[a-z-]+", path), try(regex("^/v1/[a-z-]+/[^/:]+", path), "")
  ]) }
  whose = { for beginning in distinct(flatten(values(local.beginnings))) : beginning => [
    for service, paths in local.paths : service if anytrue([for path in paths : startswith(path, beginning)])
  ] }
}

locals {
  patterns = { for name, paths in local.paths : name => sort(distinct([
    for path in paths : try("${[for beginning in local.beginnings[path] : beginning if length(local.whose[beginning]) == 1][0]}*", path)
  ])) }
  # As a load balancer reads one: a * is any run of characters.
  expressions = { for name, patterns in local.patterns : name => [for pattern in patterns : "^${replace(replace(pattern, ".", "[.]"), "*", ".*")}$"] }
}

# The paths whose answer never changes, by the document: the 200 of its GET names a Cache-Control.
locals {
  kept = { for api, document in local.platform.api_edge.apis : replace(api, "_", "-") => sort(distinct([
    for path, methods in jsondecode(file("${path.module}/../../${document}")).paths : replace(path, "/\\{[^/}]+\\}/", "*")
    if can(methods.get.responses["200"].headers["Cache-Control"])
  ])) }
}

output "closable" {
  description = "{service: the expressions its paths match}, of every public document."
  value       = local.expressions
}

output "operations" {
  description = "{api: {operationId: {method, expression}}} of the public documents."
  value = { for api, document in local.platform.api_edge.apis : api => merge([
    for path, methods in jsondecode(file("${path.module}/../../${document}")).paths : {
      for method, operation in methods : operation.operationId => { method = upper(method), expression = "^${replace(path, "/\\{[^/}]+\\}/", "[^/]+")}$" }
    }
  ]...) }
}

output "services" {
  description = "{service: {front, paths, kept}} of those whose service.json names a door: the front, their path patterns there, and those whose answers the front keeps."
  value       = { for name, service in local.services : name => { front = service.door, paths = local.patterns[name], kept = local.kept[name] } if can(service.door) }
  precondition {
    condition = alltrue(flatten([for path in distinct(flatten(values(local.paths))) : [
      for name, expressions in local.expressions : contains(local.paths[name], path) == anytrue([for one in expressions : can(regex(one, path))])
    ]]))
    error_message = "A path of a public document goes to its own service and to no other (config/aws-platform.contract.json api_edge.apis)."
  }
}
