#!/usr/bin/env bash
# Parses workflow YAML/schema with checksum-pinned upstream actionlint before
# repository-specific trust-boundary checks run.
set -euo pipefail
cd "$(dirname "$0")/../.."

workflow_dir="${1:-.github/workflows}"
for command_name in python3 realpath; do
  command -v "$command_name" >/dev/null || {
    echo "FAIL actionlint: missing command '$command_name'" >&2
    exit 1
  }
done

# aqua downloads, checks and caches the release aqua.yaml pins (root ADR-0197, its aqua addendum); the
# path is resolved first so actionlint itself runs in the sanitized environment below.
python3 scripts/ci/aqua.py install actionlint >&2
actionlint="$(python3 scripts/ci/aqua.py which actionlint)"

workflow_dir="$(realpath "$workflow_dir")"
shopt -s nullglob
workflows=("$workflow_dir"/*.yml "$workflow_dir"/*.yaml)
if [ "${#workflows[@]}" -eq 0 ]; then
  echo "FAIL actionlint: no workflows found in $workflow_dir" >&2
  exit 1
fi
sanitized_env=(env -i "PATH=$PATH")
for system_name in SYSTEMROOT WINDIR COMSPEC TMP TEMP; do
  if [ -n "${!system_name:-}" ]; then
    sanitized_env+=("$system_name=${!system_name}")
  fi
done
"${sanitized_env[@]}" "$actionlint" "${workflows[@]}"
echo "OK actionlint workflows=${#workflows[@]}"
