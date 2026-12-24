# The images of the two services that leave the data host (W130, coordinator D3): the identity runtime (identity-api,
# its migrator and provisioner) and the staff console (Dawneer), each linux/arm64
# (docker-bake.json). The services that run them come with the identity move (its
# Zitadel waits on the owner's D2) and the staff plane's; until then nothing here runs either image.

variable "identity_image" {
  description = "The release's identity runtime image (platforms/identity-platform/services/identity-api/Dockerfile, linux/arm64); null: nothing runs it."
  type        = string
  default     = null
  validation {
    condition     = var.identity_image == null || can(regex("^${local.image_registry}identity:[0-9a-f]{20}$", var.identity_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "console_image" {
  description = "The release's staff console image (consoles/dawneer/Dockerfile, linux/arm64); null: nothing runs it."
  type        = string
  default     = null
  validation {
    condition     = var.console_image == null || can(regex("^${local.image_registry}console:[0-9a-f]{20}$", var.console_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "gongzzang_api_image" {
  description = "The release's Gongzzang API image (products/gongzzang/services/gongzzang-api/Dockerfile, linux/arm64; it carries gongzzang-migrate too); null: gongzzang.tf defines no task."
  type        = string
  default     = null
  validation {
    condition     = var.gongzzang_api_image == null || can(regex("^${local.image_registry}gongzzang-api:[0-9a-f]{20}$", var.gongzzang_api_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "gongzzang_web_image" {
  description = "The release's Gongzzang web image (products/gongzzang/apps/web/Dockerfile, linux/arm64); null: gongzzang.tf defines no task."
  type        = string
  default     = null
  validation {
    condition     = var.gongzzang_web_image == null || can(regex("^${local.image_registry}gongzzang-web:[0-9a-f]{20}$", var.gongzzang_web_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}

variable "identity_config_image" {
  description = "The release's identity configuration runner (infra/identity-zitadel/Dockerfile: OpenTofu with that module and its lock file, linux/arm64); null: nothing runs it."
  type        = string
  default     = null
  validation {
    condition     = var.identity_config_image == null || can(regex("^${local.image_registry}identity-config:[0-9a-f]{20}$", var.identity_config_image))
    error_message = "The image is this account's private registry's own, by the tag that hashes what it is made of (scripts/deploy/images.py)."
  }
}
