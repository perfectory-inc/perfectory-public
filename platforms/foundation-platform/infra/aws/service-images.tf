# The images of the services that run beside the platform's own (Dawneer, Gongzzang's web), each linux/arm64
# (docker-bake.json).

variable "console_image" {
  description = "The release's staff console image (consoles/dawneer/Dockerfile, linux/arm64); null: nothing runs it."
  type        = string
  default     = null
  validation {
    condition     = var.console_image == null || can(regex("^${local.image_registry}console:[0-9a-f]{20}$", var.console_image))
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
