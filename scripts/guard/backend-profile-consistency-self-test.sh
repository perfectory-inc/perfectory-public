#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd -P)"
checker="$root/scripts/guard/backend-profile-consistency.sh"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p "$fixture/platforms/foundation-platform" "$fixture/.github/workflows"

write_profile() {
  local bucket="$1"
  local runtime="$2"
  for file in "$fixture/platforms/foundation-platform/.env.example" "$fixture/platforms/foundation-platform/.env.local.example"; do
    printf '%s\n' \
      "FOUNDATION_PLATFORM_RUNTIME_ENV=$runtime" \
      'FOUNDATION_PLATFORM_EXECUTION_CONTEXT=developer' \
      "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET=$bucket" \
      'FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER=r2' \
      'FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER=r2' > "$file"
  done
}

write_profile foundation-platform-lakehouse-dev local
printf '%s\n' \
  'FOUNDATION_PLATFORM_RUNTIME_ENV: ci' \
  'FOUNDATION_PLATFORM_EXECUTION_CONTEXT: ci' \
  'FOUNDATION_PLATFORM_RUNTIME_ENV: ci' \
  'FOUNDATION_PLATFORM_EXECUTION_CONTEXT: ci' > "$fixture/.github/workflows/foundation-ci.yml"
bash "$checker" "$fixture" >/dev/null

# A developer profile that names production, or production's bucket, is refused.
write_profile foundation-platform-lakehouse-prod production
if bash "$checker" "$fixture" >/dev/null 2>&1; then
  echo 'FAIL backend-profile-consistency-self-test: a developer profile targeting production was accepted' >&2
  exit 1
fi
write_profile foundation-platform-lakehouse-dev local
sed -i 's/foundation-platform-lakehouse-dev/foundation-platform-lakehouse-prod/' \
  "$fixture/platforms/foundation-platform/.env.example"
if bash "$checker" "$fixture" >/dev/null 2>&1; then
  echo 'FAIL backend-profile-consistency-self-test: a local profile on the production bucket was accepted' >&2
  exit 1
fi

echo 'OK backend-profile-consistency-self-test'
