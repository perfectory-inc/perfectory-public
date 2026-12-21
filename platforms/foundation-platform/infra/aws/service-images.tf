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

variable "gongzzang_api_image" {
  description = "The release's Gongzzang API image by digest (products/gongzzang/services/gongzzang-api/Dockerfile, linux/arm64; it carries gongzzang-migrate too), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image, and gongzzang.tf defines no task."
  type        = string
  default     = null
  validation {
    condition     = var.gongzzang_api_image == null || (startswith(coalesce(var.gongzzang_api_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.gongzzang_api_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "gongzzang_web_image" {
  description = "The release's Gongzzang web image by digest (products/gongzzang/apps/web/Dockerfile, linux/arm64), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image, and gongzzang.tf defines no task."
  type        = string
  default     = null
  validation {
    condition     = var.gongzzang_web_image == null || (startswith(coalesce(var.gongzzang_web_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.gongzzang_web_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}

variable "identity_config_image" {
  description = "The release's identity configuration runner by digest (infra/identity-zitadel/Dockerfile: OpenTofu with that module and its lock file, linux/arm64), from the commit's verified record (scripts/deploy/aws-release-images.py writes it); null: the record is of a release before that image."
  type        = string
  default     = null
  validation {
    condition     = var.identity_config_image == null || (startswith(coalesce(var.identity_config_image, "-"), "${local.contract.images.repository}@") && can(regex("^sha256:[0-9a-f]{64}$", trimprefix(coalesce(var.identity_config_image, "-"), "${local.contract.images.repository}@"))))
    error_message = "The image is the contract's release repository (images.repository) by digest: never a tag, never another repository."
  }
}
