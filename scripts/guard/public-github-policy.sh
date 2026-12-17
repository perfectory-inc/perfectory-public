#!/usr/bin/env bash
# Reconciles the checked-in GitHub desired state (tools/github/*.json) and the
# workflow trust boundary as one fail-closed contract.
set -euo pipefail
control_root="$(cd "$(dirname "$0")/../.." && pwd -P)"
cd "$control_root"

required_files=(
  .gitattributes
  THIRD_PARTY_NOTICES.md
  tools/github/main-ruleset.json
  tools/github/non-main-branch-firewall.json
  tools/github/tag-firewall.json
  tools/github/actions-policy.json
  tools/github/selected-actions.json
  tools/github/repository-settings.json
  tools/github/workflow-permissions.json
  tools/github/artifact-retention.json
  tools/github/actions-cache-policy.json
  tools/github/billing-budget-policy.json
  tools/github/fork-pr-approval.json
  tools/github/repository-identity.json
  tools/github/legal-identity.json
  tools/github/third-party-artifact-policy.json
  tools/actionlint.env
  tools/gitleaks.env
  SECURITY.md
  scripts/ci/gitleaks-scan.sh
  scripts/ci/actionlint.sh
  scripts/ci/fetch_pinned.py
  tools/pinned-artifacts.json
  scripts/ci/materialize-public-candidate-tree.sh
  scripts/ci/materialize-public-candidate-tree.py
  scripts/ci/require-successful-needs.sh
  scripts/ci/change_scope.py
  tools/ci/change-scope.json
  scripts/github/github-policy-json.py
  scripts/github/validate-legal-publication.sh
  scripts/github/validate-public-repository-identity.sh
  scripts/github/check-actions-cache-controls.sh
  scripts/github/check-billing-budgets.sh
  scripts/github/safe-git-transport.sh
  scripts/github/show-public-repository-identity.sh
  scripts/github/configure-public-repository.sh
  scripts/guard/actions-cache-controls-self-test.sh
  scripts/guard/billing-budgets-self-test.sh
  scripts/guard/check-tracked-blob-sizes.sh
  scripts/guard/tracked-blob-sizes-self-test.sh
  scripts/guard/public-tree-snapshot-self-test.sh
  scripts/guard/safe-git-transport-self-test.sh
  scripts/guard/repository-identity-capture-self-test.sh
  scripts/guard/legal-publication-ci.sh
  scripts/guard/legal-publication-self-test.sh
  scripts/guard/third-party-artifact-policy-self-test.sh
  scripts/guard/repository-identity-ci.sh
  scripts/guard/repository-identity-policy-self-test.sh
)
for required_file in "${required_files[@]}"; do
  if [ ! -f "$required_file" ]; then
    echo "FAIL public-github-policy: missing $required_file" >&2
    exit 1
  fi
done
for command_name in python3 grep; do
  command -v "$command_name" >/dev/null || {
    echo "FAIL public-github-policy: missing command '$command_name'" >&2
    exit 1
  }
done

bash scripts/guard/check-workflow-policy.sh \
  .github/workflows tools/github/main-ruleset.json tools/github/selected-actions.json

python3 - <<'PY'
from __future__ import annotations

import hashlib
import json
import re
import subprocess
import sys
from pathlib import Path


def load(name: str):
    with Path("tools/github", name).open(encoding="utf-8") as handle:
        return json.load(handle)


def require(condition: bool, message: str) -> None:
    if not condition:
        print(f"FAIL public-github-policy: {message}", file=sys.stderr)
        raise SystemExit(1)


expected_gitattributes = """* text=auto eol=lf
*.[cC][mM][dD] text eol=crlf
*.[bB][aA][tT] text eol=crlf
*.png binary
*.jpg binary
*.jpeg binary
*.gif binary
*.ico binary
*.pdf binary
*.zip binary
*.tar.gz binary
*.woff binary
*.woff2 binary
"""
require(Path(".gitattributes").read_text(encoding="utf-8")
        == expected_gitattributes,
        "root checkout-byte attributes drifted")
candidate_paths = subprocess.run(
    ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
    check=True,
    capture_output=True,
).stdout.decode("utf-8").split("\0")
candidate_gitattributes = sorted(
    path for path in candidate_paths
    if path and Path(path).name == ".gitattributes" and Path(path).is_file()
)
require(candidate_gitattributes == [".gitattributes"],
        "root .gitattributes must be the checkout-byte SSOT")

third_party_policy = load("third-party-artifact-policy.json")
expected_third_party_paths = {
    ".gitattributes",
    "LICENSES/Apache-2.0.txt",
    "LICENSES/OFL-1.1.txt",
    "THIRD_PARTY_NOTICES.md",
    "products/gongzzang/apps/web/public/fonts/LICENSE-PRETENDARD.txt",
    "products/gongzzang/apps/web/public/fonts/pretendard-v1.3.9.sha256",
    "products/gongzzang/apps/web/public/fonts/pretendardvariable-dynamic-subset.css",
}
require(isinstance(third_party_policy, dict)
        and set(third_party_policy) == {"version", "artifacts"}
        and type(third_party_policy["version"]) is int
        and third_party_policy["version"] == 1
        and isinstance(third_party_policy["artifacts"], dict)
        and set(third_party_policy["artifacts"]) == expected_third_party_paths,
        "third-party artifact policy schema or exact path allowlist drifted")
for artifact_path, expected_hash in third_party_policy["artifacts"].items():
    require(re.fullmatch(r"[0-9a-f]{64}", expected_hash) is not None
            and hashlib.sha256(Path(artifact_path).read_bytes()).hexdigest()
            == expected_hash,
            f"third-party artifact policy hash drifted: {artifact_path}")

settings = load("repository-settings.json")
require("visibility" not in settings and "private" not in settings,
        "repository policy must never change visibility")
require(settings.get("allow_merge_commit") is False
        and settings.get("allow_rebase_merge") is False
        and settings.get("allow_squash_merge") is True,
        "only squash merge may be enabled")
# Root ADR-0585: a ready pull request enters main's merge queue through GitHub's auto-merge, and
# hosted Renovate's automerge needs this setting to use it. Off, the only thing that enqueued a
# green pull request was a script on one laptop: nothing merged while it was not running, and on
# 2026-11-13 it enqueued #1332 414 times, each time dropping the pull requests behind it.
require(settings.get("allow_auto_merge") is True,
        "auto-merge must stay enabled: it is how a ready pull request enters the merge queue")

actions = load("actions-policy.json")
require(actions == {
    "enabled": True,
    "allowed_actions": "selected",
    "sha_pinning_required": True,
}, "Actions policy must be enabled, selected-only, and SHA-pinned")
workflow_permissions = load("workflow-permissions.json")
require(workflow_permissions == {
    "default_workflow_permissions": "read",
    "can_approve_pull_request_reviews": False,
}, "workflow token policy must remain read-only")
require(load("artifact-retention.json") == {"days": 7},
        "artifact retention must remain seven days")
require(load("actions-cache-policy.json") == {
    "max_cache_size_gb": 10,
    "max_cache_retention_days": 7,
    "unavailable_http_status": 402,
    "unavailable_message": "Please ensure your account has a valid payment method on file to access this service.",
    "required_owner_plan_when_unavailable": "free",
}, "Actions cache policy must remain bounded or prove no paid opt-in")
require(load("billing-budget-policy.json") == {
    "owner": "perfectory-inc",
    "required_budgets": [
        {
            "budget_type": "ProductPricing",
            "budget_product_sku": "actions",
            "budget_scope": "organization",
            "budget_entity_name": "perfectory-inc",
            "budget_amount": 0,
            "prevent_further_usage": True,
        },
        {
            "budget_type": "SkuPricing",
            "budget_product_sku": "actions_cache_storage",
            "budget_scope": "organization",
            "budget_entity_name": "perfectory-inc",
            "budget_amount": 0,
            "prevent_further_usage": True,
        },
    ],
}, "billing policy must hard-stop Actions and cache storage at USD 0")
require(load("fork-pr-approval.json") == {"approval_policy": "all_external_contributors"},
        "every external fork workflow must require approval")

main = load("main-ruleset.json")
require(main.get("name") == "perfectory-public-main"
        and main.get("target") == "branch"
        and main.get("enforcement") == "active"
        and main.get("bypass_actors") == [],
        "main ruleset identity/enforcement/bypass drift")
require(main.get("conditions") == {
    "ref_name": {"include": ["~DEFAULT_BRANCH"], "exclude": []}
}, "main ruleset must target only the default branch")
rules = {rule["type"]: rule for rule in main.get("rules", [])}
require(set(rules) == {
    "deletion", "non_fast_forward", "required_linear_history",
    "pull_request", "required_status_checks", "merge_queue",
}, "main ruleset has missing or unexpected rule types")
# Every merge goes through the queue, which runs the required contexts on the
# exact squash result of main plus the queued pull requests (root ADR-0155).
# That replaces "branch must be up to date", which re-ran all checks of every
# open pull request after each merge; the two must change together.
# Properties, not a copy of the ruleset's numbers: the ruleset file is the one source of the
# values, and the guard refuses only what would weaken the queue.
# ALLGREEN (root ADR-0552): every queued pull request's own merge-group run is green before it
# merges. A queue entry's run compares against the entry ahead of it (`merge_group.base_sha`), so it
# verifies its own change only; under HEADGREEN a green head therefore said nothing about the
# entries ahead of it. 2026-11-10 and 11-11: five pull requests whose required checks failed in the
# queue (#1243 required/repository; #1281, #1255, #1278, #1307 required/foundation) reached main
# because the entry behind each was green on its own narrower change.
queue = rules["merge_queue"].get("parameters") or {}
require(set(queue) == {
    "check_response_timeout_minutes", "grouping_strategy", "max_entries_to_build",
    "max_entries_to_merge", "merge_method", "min_entries_to_merge", "min_entries_to_merge_wait_minutes",
} and queue["merge_method"] == "SQUASH" and queue["grouping_strategy"] == "ALLGREEN"
        and isinstance(queue["max_entries_to_build"], int) and 1 <= queue["max_entries_to_build"] <= 5
        and isinstance(queue["max_entries_to_merge"], int) and 1 <= queue["max_entries_to_merge"] <= 10
        and queue["min_entries_to_merge"] == 1
        and isinstance(queue["min_entries_to_merge_wait_minutes"], int)
        and 0 <= queue["min_entries_to_merge_wait_minutes"] <= 30
        and isinstance(queue["check_response_timeout_minutes"], int) and queue["check_response_timeout_minutes"] >= 60,
        "merge queue must squash, merge only pull requests whose own queue run is green (ALLGREEN), bound concurrent builds "
        "and batch size, never stall a lone pull request past half an hour, and give the required checks "
        "at least an hour")
pr = rules["pull_request"].get("parameters")
require(pr == {
    "allowed_merge_methods": ["squash"],
    "dismiss_stale_reviews_on_push": True,
    "dismissal_restriction": {"allowed_actors": [], "enabled": False},
    "require_code_owner_review": False,
    "require_extra_approval_for_unattributed_changes": True,
    "require_last_push_approval": False,
    "required_approving_review_count": 0,
    "required_review_thread_resolution": True,
    "required_reviewers": [],
}, "pull-request rule contains hidden reviewers, dismissal actors, or weakened gates")
status = rules["required_status_checks"].get("parameters", {})
checks = status.get("required_status_checks", [])
contexts = [check.get("context") for check in checks]
require(status.get("strict_required_status_checks_policy") is False
        and status.get("do_not_enforce_on_create") is True
        and contexts
        and len(contexts) == len(set(contexts))
        and all(re.fullmatch(r"required/[A-Za-z0-9._/-]+", value or "") for value in contexts)
        and all(check.get("integration_id") == 15368 for check in checks),
        "required checks must be unique GitHub-Actions-owned required/* contexts")

branch = load("non-main-branch-firewall.json")
require(branch == {
    "name": "perfectory-public-non-main-branch-firewall",
    "target": "branch",
    "enforcement": "active",
    # The designated maintainer, and the hosted Renovate app (id 2740) that pushes renovate/**
    # update branches (root ADR-0271); neither bypasses the main ruleset.
    "bypass_actors": [{
        "actor_id": 253390842,
        "actor_type": "User",
        "bypass_mode": "always",
    }, {
        "actor_id": 2740,
        "actor_type": "Integration",
        "bypass_mode": "always",
    }],
    # The merge queue (root ADR-0155) builds each group on a ref it creates under
    # gh-readonly-queue/main/; the firewall must let GitHub create those and nothing else.
    "conditions": {
        "ref_name": {"include": ["~ALL"],
                     "exclude": ["~DEFAULT_BRANCH", "refs/heads/gh-readonly-queue/main/**"]}
    },
    "rules": [
        {"type": "creation"},
        {"type": "update"},
    ],
}, "non-main firewall must allow only the designated organization maintainer, the Renovate app and the merge queue's own refs")

tags = load("tag-firewall.json")
require(tags == {
    "name": "perfectory-public-tag-firewall",
    "target": "tag",
    "enforcement": "active",
    "bypass_actors": [],
    "conditions": {"ref_name": {"include": ["~ALL"], "exclude": []}},
    "rules": [{"type": "creation"}],
}, "tag creation must remain denied without bypass")

PY

if ! grep -Eq '^GITLEAKS_VERSION=[0-9]+\.[0-9]+\.[0-9]+$' tools/gitleaks.env \
  || [ "$(grep -Ec '^GITLEAKS_VERSION=' tools/gitleaks.env)" -ne 1 ] \
  || [ "$(grep -Ec '^GITLEAKS_(LINUX|DARWIN|WINDOWS)_(X64|ARM64)_SHA256=[0-9a-f]{64}$' tools/gitleaks.env)" -ne 6 ] \
  || [ "$(grep -Ec '^GITLEAKS_(LINUX|DARWIN|WINDOWS)_(X64|ARM64)_SHA256=' tools/gitleaks.env)" -ne 6 ]; then
  echo "FAIL public-github-policy: gitleaks release/checksum SSOT is malformed" >&2
  exit 1
fi

echo "OK public-github-policy"
