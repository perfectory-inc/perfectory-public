# The images of the two services that leave the data host (W130, coordinator D3): the identity runtime (identity-api,
# its migrator and provisioner) and the staff console (Dawneer), each linux/arm64 from the release's AWS images
# (scripts/deploy/aws-images-build.py SERVICE_IMAGES). The services that run them come with the identity move (its
# Zitadel waits on the owner's D2) and the staff plane's; until then nothing here runs either image.

variable "identity_image" {
  description = "The release's identity runtime image by digest (platforms/identity-platform/services/identity-api/Dockerfile, linux/arm64), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image."
  type        = string
  default     = null
  validation {
    condition     = var.identity_image == null || (startswith(coalesce(var.identity_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.identity_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "console_image" {
  description = "The release's staff console image by digest (consoles/dawneer/Dockerfile, linux/arm64), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image."
  type        = string
  default     = null
  validation {
    condition     = var.console_image == null || (startswith(coalesce(var.console_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.console_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}
