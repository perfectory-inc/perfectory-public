#!/usr/bin/env bash
# Prevents runtime drift between local Compose files and the canonical role matrix.
# Local/CI/staging/production may change endpoints, credentials, tenancy, and capacity,
# but a different runtime version requires an explicit migration ADR.
#
# The JS manifest pins and the Rust toolchain pin are not spelled here: they live once in
# tools/technology-versions.contract.json and this guard reads them (root ADR-0097). The pin
# values are read from the guard's own repository, so the self-test's fixture repositories are
# checked against the real pins rather than fixture copies.
set -euo pipefail

script_repo_root="$(cd "$(dirname "$0")/../.." && pwd -P)"
version_pins_contract="$script_repo_root/tools/technology-versions.contract.json"
if [ ! -f "$version_pins_contract" ]; then
  echo "FAIL technology-version: missing $version_pins_contract" >&2
  exit 1
fi

read_pin() {
  python3 - "$version_pins_contract" "$1" <<'PY' | tr -d '\r'
import json
import sys

pins = json.load(open(sys.argv[1], encoding="utf-8"))["manifest_exact_pins"]
value = pins[sys.argv[2]]
if not isinstance(value, str) or value.strip() == "":
    raise SystemExit(f"pin {sys.argv[2]} must be a non-empty string")
print(value)
PY
}

node_pin="$(read_pin node)"
rust_pin="$(python3 - "$version_pins_contract" <<'PY' | tr -d '\r'
import json
import sys

value = json.load(open(sys.argv[1], encoding="utf-8")).get("rust_toolchain")
if not isinstance(value, str) or value.strip() == "":
    raise SystemExit("rust_toolchain must be a non-empty string")
print(value)
PY
)"

root="${1:-$script_repo_root}"
cd "$root"

fail=0
canonical_postgres='image: postgres:17-alpine@sha256:'
canonical_postgis='image: postgis/postgis:17-3.5'
canonical_valkey='image: valkey/valkey:8-alpine@sha256:'

compose_images=$(git ls-files \
  '*docker-compose*.yml' '*docker-compose*.yaml' '*compose*.yml' '*compose*.yaml' \
  '*Dockerfile' '*Dockerfile.*' 'scripts/tiles/compose.yaml' '.github/workflows/*.yml' '.github/workflows/*.yaml' |
  xargs -r grep -nE '^[[:space:]]*image: (postgres:|postgis/postgis:|redis:|valkey/valkey:)' || true)

if [ -n "$compose_images" ]; then
  while IFS= read -r line; do
    case "$line" in
      *"$canonical_postgres"*|*"$canonical_postgis"*|*"$canonical_valkey"*) ;;
      *)
        echo "FAIL technology-version: non-canonical database/cache image:" >&2
        echo "  $line" >&2
        fail=1
        ;;
    esac
  done <<< "$compose_images"
fi

package_files=$( {
  git ls-files 'products/gongzzang/**/package.json'
  git ls-files --error-unmatch 'products/gongzzang/package.json' 2>/dev/null || true
  git ls-files 'platforms/foundation-platform/**/package.json'
  git ls-files 'consoles/**/package.json'
} | sort -u )
if [ -n "$package_files" ]; then
  check_exact_manifest_value() {
    local key="$1"
    local expected="$2"
    local lines
    lines=$(printf '%s\n' "$package_files" | xargs -r grep -nE "^[[:space:]]*\\\"${key}\\\":[[:space:]]*\\\"" || true)
    if [ -n "$lines" ] && printf '%s\n' "$lines" | grep -Fv "\"${key}\": \"${expected}\"" >/dev/null; then
      echo "FAIL technology-version: ${key} must be ${expected}:" >&2
      printf '%s\n' "$lines" | grep -Fv "\"${key}\": \"${expected}\"" >&2 || true
      fail=1
    fi
  }

  while IFS=$'\t' read -r pin_key pin_value; do
    check_exact_manifest_value "$pin_key" "$pin_value"
  done < <(python3 - "$version_pins_contract" <<'PY' | tr -d '\r'
import json
import sys

pins = json.load(open(sys.argv[1], encoding="utf-8"))["manifest_exact_pins"]
for key, value in pins.items():
    if not isinstance(value, str) or value.strip() == "":
        raise SystemExit(f"pin {key} must be a non-empty string")
    print(f"{key}\t{value}")
PY
)
fi

# The pnpm pin's other copies (root ADR-0572): every pnpm/action-setup `version:` and every
# `corepack prepare pnpm@<v>` in a tracked file. A workflow or image left on the old pnpm would install
# with a pnpm that reads another set of settings.
pnpm_pin=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["manifest_exact_pins"]["pnpm"])' "$version_pins_contract" | tr -d '\r')
setup_versions=$(git ls-files '.github/workflows/*.yml' | xargs -r grep -nA3 'uses: pnpm/action-setup@' | grep -E 'version:' || true)
if [ -n "$setup_versions" ] && printf '%s\n' "$setup_versions" | grep -Ev "version: ${pnpm_pin}\$" >/dev/null; then
  echo "FAIL technology-version: pnpm/action-setup must install pnpm ${pnpm_pin}:" >&2
  printf '%s\n' "$setup_versions" | grep -Ev "version: ${pnpm_pin}\$" >&2 || true
  fail=1
fi
corepack_prepares=$(git grep -nE 'corepack prepare pnpm@[0-9]' -- ':!docs/adr' || true)
if [ -n "$corepack_prepares" ] && printf '%s\n' "$corepack_prepares" | grep -Fv "pnpm@${pnpm_pin}" >/dev/null; then
  echo "FAIL technology-version: corepack must prepare pnpm ${pnpm_pin}:" >&2
  printf '%s\n' "$corepack_prepares" | grep -Fv "pnpm@${pnpm_pin}" >&2 || true
  fail=1
fi

if [ -f products/gongzzang/.nvmrc ]; then
  nvmrc=$(tr -d '\r\n' < products/gongzzang/.nvmrc)
  if [ "$nvmrc" != "$node_pin" ]; then
    echo "FAIL technology-version: products/gongzzang/.nvmrc must pin $node_pin (found $nvmrc)" >&2
    fail=1
  fi
fi

workflow_node_versions=$(git grep -n -E '^[[:space:]]*node-version:' -- '.github/workflows/*.yml' '.github/workflows/*.yaml' || true)
if [ -n "$workflow_node_versions" ] && printf '%s\n' "$workflow_node_versions" | grep -Fv "node-version: \"$node_pin\"" >/dev/null; then
  echo "FAIL technology-version: CI node-version must be $node_pin:" >&2
  printf '%s\n' "$workflow_node_versions" | grep -Fv "node-version: \"$node_pin\"" >&2 || true
  fail=1
fi

# The verification image layers onto the harness's pinned toolchain, so its `FROM` and
# `RUST_TOOLCHAIN_IMAGE` are the same fact written twice. The digest has to be literal in the
# Dockerfile — `check-container-runtime-policy.sh` refuses a reference it cannot read, and a build
# argument is exactly that — so the copy is enforced here instead of avoided. Drift between the two
# would verify against a toolchain other than the one the harness runs everything else with.
verify_dockerfile=tools/verify-image/Dockerfile
pin_file=tools/container-images.env
if [ -f "$verify_dockerfile" ] && [ -f "$pin_file" ]; then
  pinned_toolchain=$(sed -n 's/^RUST_TOOLCHAIN_IMAGE=//p' "$pin_file" | tr -d '\r')
  verify_rust_base=$(sed -n 's/^FROM[[:space:]]\{1,\}\([^[:space:]]\{1,\}\).*/\1/p' "$verify_dockerfile" | grep '^rust:' | sed -n 1p)
  if [ -z "$pinned_toolchain" ] || [ -z "$verify_rust_base" ]; then
    echo "FAIL technology-version: could not read the toolchain pin or the verification image base" >&2
    fail=1
  elif [ "$pinned_toolchain" != "$verify_rust_base" ]; then
    echo 'FAIL technology-version: the verification image base does not match the pinned toolchain:' >&2
    echo "  $pin_file:           $pinned_toolchain" >&2
    echo "  $verify_dockerfile:  $verify_rust_base" >&2
    fail=1
  fi
fi

# Root ADR-0601: the verification image is also the data host's test image, so it must install the
# packages CI installs — the union of `apt_deps` in tools/xtask/src/main.rs, which xtask hands to
# scripts/ci/apt-install.sh — and no others. On 2026-11-21 a hand-built host test image carried its
# own list (clang added, python3-pytest missing). The sccache pin lives in tools/sccache.env and the
# image fetches it through scripts/ci/fetch_pinned.py, so a literal copy of it here is refused too.
xtask_main=tools/xtask/src/main.rs
if [ -f "$verify_dockerfile" ] && [ -f "$xtask_main" ]; then
  if ! apt_problem=$(python3 - "$verify_dockerfile" "$xtask_main" tools/sccache.env <<'PY' | tr -d '\r'
import pathlib
import re
import sys

dockerfile = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
xtask = pathlib.Path(sys.argv[2]).read_text(encoding="utf-8")
wanted = set()
for block in re.findall(r"apt_deps:\s*&\[(.*?)\]", xtask, re.S):
    wanted.update(re.findall(r'"([^"]+)"', block))
logical = re.sub(r"\\\r?\n", " ", dockerfile)
installed = set()
installs = 0
for line in logical.splitlines():
    for command in re.split(r"&&|;", line):
        words = command.split()
        if "apt-get" in words and "install" in words:
            installs += 1
            installed.update(w for w in words[words.index("install") + 1:] if not w.startswith("-"))
problems = []
if installs != 1:
    problems.append(f"expected one apt-get install, found {installs}")
if installed != wanted:
    missing, extra = sorted(wanted - installed), sorted(installed - wanted)
    problems.append(f"apt packages differ from xtask apt_deps: missing {missing}, not in xtask {extra}")
pins = pathlib.Path(sys.argv[3])
if pins.is_file():
    for line in pins.read_text(encoding="utf-8").splitlines():
        if "=" in line and not line.lstrip().startswith("#"):
            value = line.split("=", 1)[1].strip()
            if value and value in dockerfile:
                problems.append(f"restates {line.split('=', 1)[0]} from {pins} instead of fetching through fetch_pinned.py")
print("; ".join(problems))
PY
  ); then
    echo "FAIL technology-version: could not compare the verification image with tools/xtask apt_deps" >&2
    fail=1
  elif [ -n "$apt_problem" ]; then
    echo "FAIL technology-version: $verify_dockerfile: $apt_problem" >&2
    fail=1
  fi
fi

if [ -f "$verify_dockerfile" ] && [ -f "$pin_file" ]; then
  pinned_node=$(sed -n 's/^NODE_VERIFY_IMAGE=//p' "$pin_file" | tr -d '\r')
  verify_node_base=$(sed -n 's/^FROM[[:space:]]\{1,\}\([^[:space:]]\{1,\}\).*/\1/p' "$verify_dockerfile" | grep '^node:' | sed -n 1p)
  if [ -z "$pinned_node" ] || [ -z "$verify_node_base" ]; then
    echo "FAIL technology-version: could not read the Node pin or verification image Node stage" >&2
    fail=1
  elif [ "$pinned_node" != "$verify_node_base" ]; then
    echo 'FAIL technology-version: verification Node stage does not match NODE_VERIFY_IMAGE:' >&2
    echo "  $pin_file:           $pinned_node" >&2
    echo "  $verify_dockerfile:  $verify_node_base" >&2
    fail=1
  fi
fi

# Rust toolchain (ADR-0001 §3): one pin, read from the contract above. rustup prefers the CLOSEST
# rust-toolchain file, so an area-local one would silently shadow the root pin.
toolchain_channel=$(sed -n 's/^channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' rust-toolchain.toml 2>/dev/null | tr -d '\r')
if [ "$toolchain_channel" != "$rust_pin" ]; then
  echo "FAIL technology-version: rust-toolchain.toml channel must be $rust_pin (found '${toolchain_channel}')" >&2
  fail=1
fi
stray_toolchains=$(git ls-files 'products/**/rust-toolchain' 'products/**/rust-toolchain.toml' \
  'platforms/**/rust-toolchain' 'platforms/**/rust-toolchain.toml' \
  'consoles/**/rust-toolchain' 'consoles/**/rust-toolchain.toml' \
  'tools/**/rust-toolchain' 'tools/**/rust-toolchain.toml')
if [ -n "$stray_toolchains" ]; then
  echo 'FAIL technology-version: area-local toolchain files shadow the root rust-toolchain.toml:' >&2
  printf '%s\n' "$stray_toolchains" >&2
  fail=1
fi
# Docker builders cannot COPY the root toolchain file, so their base tag carries the pin.
rust_bases=$(git grep -n "FROM rust:" -- ':(glob)**/Dockerfile*' || true)
if [ -n "$rust_bases" ] && printf '%s\n' "$rust_bases" | grep -Fv "rust:$rust_pin-" >/dev/null; then
  echo "FAIL technology-version: Dockerfile rust base images must pin rust:$rust_pin-*:" >&2
  printf '%s\n' "$rust_bases" | grep -Fv "rust:$rust_pin-" >&2 || true
  fail=1
fi
# Cargo cannot inherit across workspaces, so each workspace root states rust-version once and
# member crates inherit it; a literal anywhere else is a second copy that can drift.
while IFS= read -r line; do
  [ -n "$line" ] || continue
  manifest=${line%%:*}
  case "$line" in
    *'rust-version.workspace'*|*'workspace = true'*) continue ;;
  esac
  value=$(printf '%s\n' "$line" | sed -n 's/.*rust-version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p')
  if [ "$value" != "$rust_pin" ]; then
    echo "FAIL technology-version: rust-version must be $rust_pin:" >&2
    echo "  $line" >&2
    fail=1
  fi
  if ! grep -q '^\[workspace\]' "$manifest"; then
    echo "FAIL technology-version: a member crate must inherit with rust-version.workspace = true:" >&2
    echo "  $line" >&2
    fail=1
  fi
done < <(git grep -n -E '^[[:space:]]*rust-version[[:space:]]*[.=]' -- ':(glob)**/Cargo.toml' | tr -d '\r' || true)

# Crates that several Cargo workspaces share (cargo_version_requirements): each workspace root
# writes the requirement once and members inherit it, so every literal must equal the contract.
while IFS=$'\t' read -r crate requirement; do
  [ -n "$crate" ] || continue
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    case "$line" in
      *'workspace = true'*) continue ;;
    esac
    declaration=${line#*:*:}
    value=$(printf '%s\n' "$declaration" | sed -n -E 's/^[^=]*=[[:space:]]*"([^"]*)".*/\1/p; s/.*version[[:space:]]*=[[:space:]]*"([^"]*)".*/\1/p' | sed -n 1p)
    if [ "$value" != "$requirement" ]; then
      echo "FAIL technology-version: $crate must be required as \"$requirement\" (tools/technology-versions.contract.json):" >&2
      echo "  $line" >&2
      fail=1
    fi
  done < <(git grep -n -E "^[[:space:]]*${crate}[[:space:]]*=" -- ':(glob)**/Cargo.toml' | tr -d '\r' || true)
done < <(python3 - "$version_pins_contract" <<'PY' | tr -d '\r'
import json
import sys

pins = json.load(open(sys.argv[1], encoding="utf-8")).get("cargo_version_requirements", {})
for crate, requirement in pins.items():
    if not isinstance(requirement, str) or requirement.strip() == "":
        raise SystemExit(f"cargo_version_requirements.{crate} must be a non-empty string")
    print(f"{crate}\t{requirement}")
PY
)

# Python packages a container image pins (python_requirement_pins, root ADR-0333 stage 0): every
# `name==version` (extras allowed) in a tracked requirements*.in must equal the contract, so the
# Dagster/airlift versions are stated once and the image's lock is compiled from them.
while IFS=$'\t' read -r package version; do
  [ -n "$package" ] || continue
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    value=$(printf '%s\n' "${line#*:*:}" | sed -n -E 's/^[^=<>!~]*==[[:space:]]*([^[:space:];#]+).*/\1/p')
    if [ "$value" != "$version" ]; then
      echo "FAIL technology-version: $package must be pinned ==$version (tools/technology-versions.contract.json):" >&2
      echo "  $line" >&2
      fail=1
    fi
  done < <(git grep -n -i -E "^[[:space:]]*${package}([[:space:]]*\[[^]]*\])?[[:space:]]*(==|>=|<=|~=|!=|$)" -- ':(glob)**/requirements*.in' | tr -d '\r' || true)
done < <(python3 - "$version_pins_contract" <<'PY' | tr -d '\r'
import json
import sys

pins = json.load(open(sys.argv[1], encoding="utf-8")).get("python_requirement_pins", {})
for package, version in pins.items():
    if not isinstance(version, str) or version.strip() == "":
        raise SystemExit(f"python_requirement_pins.{package} must be a non-empty string")
    print(f"{package}\t{version}")
PY
)

# DuckDB's Python pins (the Lakekeeper probes' requirements*.in) are the engine the release's extension files are built
# for: duckdb-extensions.contract.json `duckdb_version`, the one place the engine's version is written (root ADR-0559
# §6; the publisher's bundled DuckDB is held to it by its own test). Read from the guard's repository, as the pins are.
duckdb_version="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["duckdb_version"].removeprefix("v"))' \
  "$script_repo_root/platforms/foundation-platform/infra/lakehouse/contracts/duckdb-extensions.contract.json" | tr -d '\r')"
while IFS= read -r line; do
  [ -n "$line" ] || continue
  value=$(printf '%s\n' "${line#*:*:}" | sed -n -E 's/^[^=<>!~]*==[[:space:]]*([^[:space:];#]+).*/\1/p')
  if [ "$value" != "$duckdb_version" ]; then
    echo "FAIL technology-version: duckdb must be pinned ==$duckdb_version (duckdb-extensions.contract.json duckdb_version):" >&2
    echo "  $line" >&2
    fail=1
  fi
done < <(git grep -n -i -E '^[[:space:]]*duckdb[[:space:]]*(==|>=|<=|~=|!=|$)' -- ':(glob)**/requirements*.in' | tr -d '\r' || true)

# OpenTofu providers (opentofu_provider_pins): each stack's `required_providers` writes the provider's
# version, and seven stacks wrote hashicorp/aws 6.72.0 with nothing holding them together. Every exact
# version must equal the contract, and a provider with an exact version must be in it. A range (a
# vendored module's `>= 6.0`) states what the module works with; the root stack's pin decides.
python3 - "$version_pins_contract" <<'PY' || fail=1
import json
import re
import subprocess
import sys

pins = json.load(open(sys.argv[1], encoding="utf-8")).get("opentofu_provider_pins", {})
entry = re.compile(r'source\s*=\s*"(?P<source>[^"]+)"\s*\n\s*version\s*=\s*"(?P<version>[^"]+)"')
files = subprocess.run(["git", "ls-files", "-z", "--", "*.tf"], check=True, capture_output=True).stdout
bad = False
for path in (item.decode() for item in files.split(b"\0") if item):
    text = open(path, encoding="utf-8").read()
    for match in entry.finditer(text):
        source, version = match["source"], match["version"]
        if not re.fullmatch(r"\d+\.\d+\.\d+", version):
            continue
        if pins.get(source) != version:
            print(f"FAIL technology-version: {path}: {source} {version}, tools/technology-versions.contract.json "
                  f"opentofu_provider_pins says {pins.get(source, 'nothing')}", file=sys.stderr)
            bad = True
sys.exit(1 if bad else 0)
PY

if [ "$fail" -eq 0 ]; then
  echo 'OK technology-version-consistency'
fi
exit "$fail"
