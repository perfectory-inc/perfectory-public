# TLS between the catalog and OpenFGA: the catalog's pre-shared key and what it asks go only to a server that holds this
# key. The certificate signs itself and is the one the catalog trusts for this name, so nobody else's authority can vouch
# for another server. Its key is made at the apply, kept in no state, and only OpenFGA's task reads it.
#
# A new pair: raise `pair`. The catalog takes the new certificate in the same apply, after OpenFGA (catalog.tf).

locals {
  authz_host = "authz.${aws_service_discovery_private_dns_namespace.lakekeeper.name}"
  authz_tls = {
    pair        = 1
    directory   = "/${module.database_trust.volume}/authz"
    certificate = "/${module.database_trust.volume}/authz/certificate.pem"
    key         = "/${module.database_trust.volume}/authz/key.pem"
  }
  # What the task's first container (database_trust) is given to write the certificate beside the database's roots.
  authz_trust = {
    command     = ["${module.database_trust.container.command[0]} && mkdir -p ${local.authz_tls.directory} && printf '%s' \"$AUTHZ_CERTIFICATE\" > ${local.authz_tls.certificate}"]
    environment = concat(module.database_trust.container.environment, [{ name = "AUTHZ_CERTIFICATE", value = tls_self_signed_cert.authz.cert_pem }])
  }
}

ephemeral "tls_private_key" "authz" {
  algorithm   = "ECDSA"
  ecdsa_curve = "P256"
}

# No early renewal: the provider would then make the certificate again for a key that is not the parameter's.
resource "tls_self_signed_cert" "authz" {
  private_key_pem_wo         = ephemeral.tls_private_key.authz.private_key_pem
  private_key_pem_wo_version = local.authz_tls.pair
  validity_period_hours      = 24 * 365 * 10
  allowed_uses               = ["digital_signature", "server_auth"]
  dns_names                  = [local.authz_host]
  subject {
    common_name = local.authz_host
  }
}

# A secret, not a parameter: the role that plans a branch reads the stacks' parameters.
resource "aws_secretsmanager_secret" "authz_tls_key" {
  name                    = "${local.name}/authz-tls-key"
  description             = "The private key of the ${local.env.title} OpenFGA's certificate."
  recovery_window_in_days = local.env.secret_recovery_days
}

resource "aws_secretsmanager_secret_version" "authz_tls_key" {
  secret_id                = aws_secretsmanager_secret.authz_tls_key.id
  secret_string_wo         = ephemeral.tls_private_key.authz.private_key_pem
  secret_string_wo_version = local.authz_tls.pair
}
