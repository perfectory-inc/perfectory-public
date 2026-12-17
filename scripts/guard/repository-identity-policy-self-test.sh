#!/usr/bin/env bash
# Exercises repository identity policy with synthetic pinned and unset roots.
# No live GitHub or network operation is performed.
set -euo pipefail
cd "$(dirname "$0")/../.."

validator="scripts/github/validate-public-repository-identity.sh"
ci_gate="scripts/guard/repository-identity-ci.sh"
for required_file in "$validator" "$ci_gate"; do
  if [ ! -f "$required_file" ]; then
    echo "FAIL repository-identity-policy-self-test: missing $required_file" >&2
    exit 1
  fi
done

test_root="$(mktemp -d)"
cleanup() {
  if [ -n "${test_root:-}" ] && [ -d "$test_root" ]; then
    rm -rf -- "$test_root"
  fi
}
trap cleanup EXIT

make_identity_root() {
  local fixture_root="$1"
  local repository_id="$2"
  local repository_node_id="$3"
  mkdir -p \
    "$fixture_root/scripts/github" \
    "$fixture_root/scripts/guard" \
    "$fixture_root/tools/github"
  cp -- "$validator" \
    "$fixture_root/scripts/github/validate-public-repository-identity.sh"
  cp -- scripts/github/github-policy-json.py \
    "$fixture_root/scripts/github/github-policy-json.py"
  cp -- "$ci_gate" "$fixture_root/scripts/guard/repository-identity-ci.sh"
  cat >"$fixture_root/tools/github/repository-identity.json" <<JSON
{
  "hostname": "github.com",
  "full_name": "perfectory-inc/perfectory-public",
  "repository_id": $repository_id,
  "repository_node_id": "$repository_node_id",
  "owner": {
    "login": "perfectory-inc",
    "id": 306911903,
    "node_id": "O_kgDOEksanw"
  }
}
JSON
}

unset_root="$test_root/unset-root"
make_identity_root "$unset_root" 0 UNSET_AFTER_REPOSITORY_CREATION
bash "$unset_root/scripts/github/validate-public-repository-identity.sh" \
  --allow-unset
set +e
unset_output="$(
  bash "$unset_root/scripts/github/validate-public-repository-identity.sh" 2>&1
)"
unset_status=$?
set -e
if [ "$unset_status" -eq 0 ] \
  || ! grep -q 'immutable identity is unset' <<<"$unset_output"; then
  echo "FAIL repository-identity-policy-self-test: strict wrapper accepted unset fixture" >&2
  printf '%s\n' "$unset_output" >&2
  exit 1
fi

set +e
canonical_output="$(
  GITHUB_REPOSITORY=perfectory-inc/perfectory-public \
  GITHUB_REPOSITORY_ID=123456789 \
  GITHUB_REPOSITORY_OWNER_ID=306911903 \
    bash "$unset_root/scripts/guard/repository-identity-ci.sh" 2>&1
)"
canonical_status=$?
set -e
if [ "$canonical_status" -eq 0 ] \
  || ! grep -q 'immutable identity is unset' <<<"$canonical_output"; then
  echo "FAIL repository-identity-policy-self-test: canonical CI accepted unset fixture" >&2
  printf '%s\n' "$canonical_output" >&2
  exit 1
fi
GITHUB_REPOSITORY=perfectory-inc/perfectory-private \
  bash "$unset_root/scripts/guard/repository-identity-ci.sh"
env -u GITHUB_REPOSITORY \
  bash "$unset_root/scripts/guard/repository-identity-ci.sh"

pinned_root="$test_root/pinned-root"
make_identity_root "$pinned_root" 123456789 R_kgDOIdentityFixture
bash "$pinned_root/scripts/github/validate-public-repository-identity.sh"
GITHUB_REPOSITORY=perfectory-inc/perfectory-public \
GITHUB_REPOSITORY_ID=123456789 \
GITHUB_REPOSITORY_OWNER_ID=306911903 \
  bash "$pinned_root/scripts/guard/repository-identity-ci.sh"

set +e
missing_runtime_output="$(
  env -u GITHUB_REPOSITORY_ID -u GITHUB_REPOSITORY_OWNER_ID \
    GITHUB_REPOSITORY=perfectory-inc/perfectory-public \
    bash "$pinned_root/scripts/guard/repository-identity-ci.sh" 2>&1
)"
missing_runtime_status=$?
set -e
if [ "$missing_runtime_status" -eq 0 ] \
  || ! grep -q 'canonical CI requires immutable runtime repository and owner IDs' <<<"$missing_runtime_output"; then
  echo "FAIL repository-identity-policy-self-test: canonical CI accepted missing runtime IDs" >&2
  printf '%s\n' "$missing_runtime_output" >&2
  exit 1
fi

for mismatch in repository owner; do
  runtime_repository_id=123456789
  runtime_owner_id=306911903
  if [ "$mismatch" = repository ]; then
    runtime_repository_id=987654321
  else
    runtime_owner_id=1
  fi
  set +e
  mismatch_output="$(
    GITHUB_REPOSITORY=perfectory-inc/perfectory-public \
    GITHUB_REPOSITORY_ID="$runtime_repository_id" \
    GITHUB_REPOSITORY_OWNER_ID="$runtime_owner_id" \
      bash "$pinned_root/scripts/guard/repository-identity-ci.sh" 2>&1
  )"
  mismatch_status=$?
  set -e
  if [ "$mismatch_status" -eq 0 ] \
    || ! grep -q 'runtime immutable identity drift' <<<"$mismatch_output"; then
    echo "FAIL repository-identity-policy-self-test: canonical CI accepted mismatched $mismatch ID" >&2
    printf '%s\n' "$mismatch_output" >&2
    exit 1
  fi
done

if bash "$validator" --unknown >/dev/null 2>&1 \
  || bash "$validator" --allow-unset extra >/dev/null 2>&1 \
  || GITHUB_REPOSITORY=perfectory-inc/perfectory-private \
    bash "$ci_gate" --allow-unset >/dev/null 2>&1; then
  echo "FAIL repository-identity-policy-self-test: caller selected an unsupported mode" >&2
  exit 1
fi

set +e
cwd_output="$(
  cd "$pinned_root"
  bash "$unset_root/scripts/github/validate-public-repository-identity.sh" 2>&1
)"
cwd_status=$?
set -e
if [ "$cwd_status" -eq 0 ] \
  || ! grep -q 'immutable identity is unset' <<<"$cwd_output"; then
  echo "FAIL repository-identity-policy-self-test: hostile CWD replaced identity policy" >&2
  printf '%s\n' "$cwd_output" >&2
  exit 1
fi

echo "OK repository-identity-policy-self-test"
