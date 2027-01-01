# The way in from the fronts (infra/cdn): one load balancer inside the VPC, which CloudFront reaches through a VPC origin
# and nothing on the internet does. A service stands behind it by its service.json's `door`; its target group, rules and
# groups are the module's (../service).
#
# The times below only work together: whoever is asked must outwait whoever asks, or a request meets a closed connection.
#                                      API  web
#   a service's longest answer          30   60   s   service-shell's longest route behind this door; the web asks a service twice
#   CloudFront's wait for an answer     35   60   s   so the service's own words arrive, not CloudFront's 504
#   a leaving server's last requests    35   60   s   nobody waits for an answer longer (AWS's default is 300 s, added to every deploy)
#   after SIGTERM, before SIGKILL       35   60   s   calls by the private name; the drain is over by then
#   CloudFront's idle connection        60   60   s   the front contract's keepalive
#   this balancer's idle connection     75   75   s   longer than CloudFront's, so CloudFront never sends on a closed one; and
#                                                     longer than the 15 s an open conversation stream may be silent
#   the services' idle connection     none   80   s   axum never closes one first; Node would after 5 s
# A stream longer than the drain is cut with its server; its screen joins again at a moment of its own (member-api live.rs).

module "doors" {
  source = "../doors"
}

locals {
  fronts = jsondecode(file("${path.module}/../../config/cdn-front-door.contract.json"))
  # The hostname of each front a service stands at.
  door_hostnames = { for front in distinct([for service in module.doors.services : service.front]) : front => module.doors.fronts[front].public_hostname }
  # What the module makes a service's door of (local.service_platform).
  service_door = {
    listener       = aws_lb_listener.door.arn
    security_group = aws_security_group.door.id
    hostnames      = local.door_hostnames
    # {front: the seconds it waits}: a server behind it is given as long to finish.
    drain_seconds = { for name, front in module.doors.fronts : name => front.waits }
    idle_seconds  = aws_lb.door.idle_timeout
    # A server that hangs is found in 30 s and one that is only busy is not lost to a burst: one that dies is ECS's to take
    # out, at once. A new one is asked within 5 s of its start and gets requests after its first answer.
    health_check = { path = "/healthz", interval = 5, timeout = 4, healthy_threshold = 2, unhealthy_threshold = 6 }
    # What service-shell asks of a request the front brings (front.rs), which the API edge's Worker asks today: whose
    # browsers may read, where our own servers ask from (they ask for many visitors, and the load test runs there), and
    # the partners' active keys by their SHA-256 (api-keys.tf).
    variables = { FOUNDATION_PLATFORM_FRONT = jsonencode({
      browser_origins = jsondecode(file("${path.module}/../../config/r2-connections.contract.json")).browser_origins.origins
      our_addresses   = concat([local.contract.network.egress.address], [for subnet in data.aws_subnet.private : cidrhost(subnet.ipv6_cidr_block, 0)])
      partners = {
        header    = local.api_keys.header
        id_header = local.api_keys.id_header
        keys = { for id, key in local.api_keys.keys : nonsensitive(sha256(aws_api_gateway_api_key.keys[id].value)) =>
        { id = id, gateway_key = aws_api_gateway_api_key.keys[id].id } if key.status == "active" }
      }
    }) }
  }
}

data "aws_ec2_managed_prefix_list" "cloudfront" {
  name = "com.amazonaws.global.cloudfront.origin-facing"
}

# In, CloudFront alone; out, each service's port (the module's rules).
resource "aws_security_group" "door" {
  name        = "${local.project}-door"
  description = "The load balancer: CloudFront in, the services out"
  vpc_id      = data.aws_vpc.platform.id
}

resource "aws_vpc_security_group_ingress_rule" "door" {
  security_group_id = aws_security_group.door.id
  ip_protocol       = "tcp"
  from_port         = 443
  to_port           = 443
  prefix_list_id    = data.aws_ec2_managed_prefix_list.cloudfront.id
}

# CloudFront checks it against the visitor's Host. ACM validates a name by the same record in every region of an account
# (AWS Certificate Manager user guide, DNS validation), and infra/cdn keeps that record.
resource "aws_acm_certificate" "door" {
  for_each          = local.door_hostnames
  domain_name       = each.value
  validation_method = "DNS"
  lifecycle {
    create_before_destroy = true
  }
}

resource "aws_acm_certificate_validation" "door" {
  for_each        = local.door_hostnames
  certificate_arn = aws_acm_certificate.door[each.key].arn
}

resource "aws_lb" "door" {
  name                       = "${local.project}-door"
  internal                   = true
  load_balancer_type         = "application"
  security_groups            = [aws_security_group.door.id]
  subnets                    = [for subnet in data.aws_subnet.private : subnet.id]
  idle_timeout               = local.fronts.origin.keepalive_timeout_seconds + 15
  drop_invalid_header_fields = true
  # Every front asks it: taking it away is two steps.
  enable_deletion_protection = true
}

resource "aws_lb_listener" "door" {
  load_balancer_arn = aws_lb.door.arn
  port              = 443
  protocol          = "HTTPS"
  ssl_policy        = "ELBSecurityPolicy-TLS13-1-2-2021-06"
  certificate_arn   = aws_acm_certificate_validation.door["api"].certificate_arn
  # A path no service's document has, as service-shell answers one.
  default_action {
    type = "fixed-response"
    fixed_response {
      content_type = "application/json"
      status_code  = "404"
      message_body = jsonencode({ status = 404, code = "no_such_path", detail = "그런 주소가 없습니다." })
    }
  }
}

resource "aws_lb_listener_certificate" "door" {
  for_each        = { for front, hostname in local.door_hostnames : front => hostname if front != "api" }
  listener_arn    = aws_lb_listener.door.arn
  certificate_arn = aws_acm_certificate_validation.door[each.key].certificate_arn
}
