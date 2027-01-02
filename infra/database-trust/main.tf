# How a task knows that the database it gives a password to is ours: the server's certificate is signed by RDS's roots for
# the region (https://truststore.pki.rds.amazonaws.com/ap-northeast-2/ap-northeast-2-bundle.pem) and names its address.
# The task's first container writes the roots to a volume once, and every other mounts them: the roots in each container's
# settings would fill the 64 KiB a task definition may hold.

variable "image" {
  description = "An image with a shell the task already may pull."
  type        = string
}

locals {
  volume = "trust"
  file   = "/${local.volume}/rds-ca.pem"
}

output "volume" {
  description = "The name of the task's volume."
  value       = local.volume
}

output "container" {
  description = "The task's first container; the caller adds its log."
  value = {
    name        = "trust"
    image       = var.image
    essential   = false
    entryPoint  = ["/bin/sh", "-c"]
    command     = ["printf '%s' \"$RDS_ROOTS\" > ${local.file}"]
    environment = [{ name = "RDS_ROOTS", value = file("${path.module}/../../config/rds-ca.crt") }]
    mountPoints = [{ sourceVolume = local.volume, containerPath = "/${local.volume}" }]
  }
}

output "file" {
  description = "The roots, where a container that mounts them reads them."
  value       = local.file
}

output "mount" {
  description = "What a container that asks the database mounts."
  value       = { sourceVolume = local.volume, containerPath = "/${local.volume}", readOnly = true }
}

output "after" {
  description = "What the first such container waits for."
  value       = { containerName = "trust", condition = "SUCCESS" }
}

output "environment" {
  description = "What libpq and sqlx read."
  value       = [{ name = "PGSSLMODE", value = "verify-full" }, { name = "PGSSLROOTCERT", value = local.file }]
}
