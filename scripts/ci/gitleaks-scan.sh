#!/usr/bin/env bash
# Runs the repository's secret scan with one checksum-pinned gitleaks binary.
# Usage: gitleaks-scan.sh <tree|all> [repository]
set -euo pipefail

mode="${1:?usage: $0 <tree|all> [repository]}"
target="${2:-.}"
case "$mode" in
  tree|all) ;;
  *) echo "FAIL gitleaks-scan: mode must be tree or all" >&2; exit 2 ;;
esac

for command_name in git mktemp python3 realpath; do
  command -v "$command_name" >/dev/null || {
    echo "FAIL gitleaks-scan: missing command '$command_name'" >&2
    exit 1
  }
done

root="$(cd "$(dirname "$0")/../.." && pwd)"
config="$root/.gitleaks.toml"
if [ ! -f "$config" ]; then
  echo "FAIL gitleaks-scan: root config is missing" >&2
  exit 1
fi

target="$(realpath "$target")"
git -C "$target" rev-parse --git-dir >/dev/null 2>&1 || {
  echo "FAIL gitleaks-scan: target is not a Git repository: $target" >&2
  exit 1
}

scan_temp="$(mktemp -d)"
cleanup() {
  if [ -n "${scan_temp:-}" ] && [ -d "$scan_temp" ]; then
    rm -rf -- "$scan_temp"
  fi
}
trap cleanup EXIT

tracked_snapshot="$scan_temp/tracked-tree"
bash "$root/scripts/ci/materialize-public-candidate-tree.sh" \
  "$target" "$tracked_snapshot" >/dev/null

# aqua downloads, checks and caches the release aqua.yaml pins (root ADR-0197, its aqua addendum); the path is
# resolved first so gitleaks itself runs in the sanitized environment below.
python3 "$root/scripts/ci/aqua.py" install gitleaks >&2
gitleaks="$(python3 "$root/scripts/ci/aqua.py" which gitleaks)"

sanitized_env=(
  env -i
  "PATH=$PATH"
  GIT_CONFIG_NOSYSTEM=1
  GIT_CONFIG_GLOBAL=/dev/null
)
for system_name in SYSTEMROOT WINDIR COMSPEC TMP TEMP; do
  if [ -n "${!system_name:-}" ]; then
    sanitized_env+=("$system_name=${!system_name}")
  fi
done

(
  cd "$tracked_snapshot"
  "${sanitized_env[@]}" "$gitleaks" \
    dir . --config "$config" --redact -v
)
if [ "$mode" = all ]; then
  (
    cd "$target"
    "${sanitized_env[@]}" "$gitleaks" \
      git . --config "$config" --redact -v
  )
fi

echo "OK gitleaks-scan mode=$mode"
