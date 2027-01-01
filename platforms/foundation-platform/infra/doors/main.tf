# Which paths of the API's hostname are which service's, read from each service's public document, so that no path is
# written for a load balancer. Nothing is made here: infra/aws makes the load balancer's rules of it.
#
# Two services share a first word (/v1/staff, /v1/organizations), so a path goes by the shortest beginning that no other
# service's has, and whole where there is none. A product's web has its front's hostname to itself, and every path of it.

locals {
  platform = jsondecode(file("${path.module}/../../config/aws-platform.contract.json"))
  contract = jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json"))
  # {a product's web: its front}
  webs = { for name, front in local.contract.fronts : front.application => name if can(front.application) }
  services = merge(
    { for folder in [for file in fileset(path.module, "../../services/*/service.json") : basename(dirname(file))] :
    trimprefix(folder, "foundation-") => jsondecode(file("${path.module}/../../services/${folder}/service.json")) },
    { for web in keys(local.webs) : web => jsondecode(file("${path.module}/../../../../products/${web}/apps/web/service.json")) },
  )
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

output "fronts" {
  description = "{front: {public_hostname, waits: the seconds it waits for an answer of a service behind it}}. A product's hostname is the host of its member application's first redirect URI."
  value = { for name, front in local.contract.fronts : name => {
    public_hostname = can(front.application) ? one([
      for app in jsondecode(file("${path.module}/../../../identity-platform/config/member-applications.v1.json")).applications :
      regex("^https://([^/]+)/", app.redirect_uris[0])[0] if app.name == front.application
    ]) : front.public_hostname
    waits = try(local.contract.doors[front.default_door].read_timeout_seconds, local.contract.load_balancer.read_timeout_seconds)
  } }
}

output "services" {
  description = "{service: {front, paths}} of those whose service.json names a door: the front, and their path patterns there."
  value       = { for name, service in local.services : name => { front = service.door, paths = contains(keys(local.webs), name) ? ["/*"] : local.patterns[name] } if can(service.door) }
  precondition {
    condition     = alltrue([for name, service in local.services : try(local.webs[name], service.door) == service.door if can(service.door)])
    error_message = "A product's web stands at its own front (config/cdn-front-door.contract.json fronts.<front>.application)."
  }
  precondition {
    condition     = alltrue([for name, service in local.services : !contains(values(local.webs), service.door) if can(service.door) && !contains(keys(local.webs), name)])
    error_message = "A product's front is its web's alone: every path there is the web's."
  }
  precondition {
    condition = alltrue(flatten([for path in distinct(flatten(values(local.paths))) : [
      for name, expressions in local.expressions : contains(local.paths[name], path) == anytrue([for one in expressions : can(regex(one, path))])
    ]]))
    error_message = "A path of a public document goes to its own service and to no other (config/aws-platform.contract.json api_edge.apis)."
  }
}
