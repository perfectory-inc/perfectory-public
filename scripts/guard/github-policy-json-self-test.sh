#!/usr/bin/env bash
# Exercises the stdlib-only JSON normalizer used by the GitHub configurator on
# both Linux and Git for Windows (where an external jq binary is not assumed).
set -euo pipefail
cd "$(dirname "$0")/../.."

helper="scripts/github/github-policy-json.py"
if [ ! -f "$helper" ]; then
  echo "FAIL github-policy-json-self-test: missing $helper" >&2
  exit 1
fi
helper_absolute="$(pwd -P)/$helper"

test_root="$(mktemp -d)"
cleanup() {
  if [ -n "${test_root:-}" ] && [ -d "$test_root" ]; then
    rm -rf -- "$test_root"
  fi
}
trap cleanup EXIT

cat >"$test_root/ruleset.json" <<'JSON'
{
  "id": 42,
  "name": "synthetic",
  "target": "branch",
  "enforcement": "active",
  "source": "example/repository",
  "bypass_actors": [],
  "conditions": {"ref_name": {"exclude": [], "include": ["~DEFAULT_BRANCH"]}},
  "rules": [
    {
      "type": "required_status_checks",
      "parameters": {
        "strict_required_status_checks_policy": true,
        "required_status_checks": [
          {"integration_id": 15368, "context": "required/zeta"},
          {"context": "required/alpha", "integration_id": 15368}
        ],
        "do_not_enforce_on_create": true
      }
    },
    {
      "type": "pull_request",
      "parameters": {
        "required_reviewers": [],
        "required_review_thread_resolution": true,
        "required_approving_review_count": 0,
        "require_last_push_approval": false,
        "require_code_owner_review": false,
        "dismissal_restriction": {"enabled": false, "allowed_actors": []},
        "dismiss_stale_reviews_on_push": true,
        "allowed_merge_methods": ["squash"]
      }
    },
    {"type": "deletion"}
  ]
}
JSON

python3 "$helper" normalize-ruleset "$test_root/ruleset.json" \
  >"$test_root/normalized.json"
grep -q '"dismissal_restriction"' "$test_root/normalized.json"
grep -q '"required_reviewers"' "$test_root/normalized.json"
if grep -q '"id"\|"source"' "$test_root/normalized.json"; then
  echo "FAIL github-policy-json-self-test: server metadata survived normalization" >&2
  exit 1
fi

python3 -c 'import json,sys; value=json.load(open(sys.argv[1], encoding="utf-8")); value["source_type"]="Repository"; json.dump([value], open(sys.argv[2], "w", encoding="utf-8"))' \
  "$test_root/ruleset.json" "$test_root/rulesets.json"
python3 "$helper" ruleset-summaries --expected "$test_root/ruleset.json" \
  >"$test_root/expected-summaries.json"
python3 "$helper" ruleset-summaries "$test_root/rulesets.json" \
  >"$test_root/actual-summaries.json"
if ! diff -u "$test_root/expected-summaries.json" "$test_root/actual-summaries.json"; then
  echo "FAIL github-policy-json-self-test: ruleset summaries drifted" >&2
  exit 1
fi

echo "OK github-policy-json-self-test"
