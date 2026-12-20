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
  tools/github/main-launch-gate.json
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
  aqua.yaml
  aqua-checksums.json
  tools/aqua.env
  tools/aqua/policy.yaml
  tools/aqua/registry.yaml
  SECURITY.md
  scripts/ci/gitleaks-scan.sh
  scripts/ci/actionlint.sh
  scripts/ci/fetch_pinned.py
  scripts/ci/aqua.py
  tools/pinned-artifacts.json
  scripts/ci/materialize-public-candidate-tree.sh
  scripts/ci/materialize-public-candidate-tree.py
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
  .github/workflows tools/github/selected-actions.json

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
# Hosted Renovate's automerge merges a green pull request through GitHub's auto-merge
# and needs this setting to use it. Off, the only thing that merged a green pull request was a script
# on one laptop: nothing merged while it was not running.
require(settings.get("allow_auto_merge") is True,
        "auto-merge must stay enabled: it is how Renovate's green pull request merges")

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
# Before launch main takes direct pushes: no merge queue, pull-request rule or required checks; a main
# push runs the checks its change reaches and main_health names the culprit. What stays
# is what keeps main's history: it is never deleted, force-pushed or merged into.
require(rules == {
    "deletion": {"type": "deletion"},
    "non_fast_forward": {"type": "non_fast_forward"},
    "required_linear_history": {"type": "required_linear_history"},
}, "main ruleset must keep exactly deletion, non_fast_forward and required_linear_history")

# The launch gate (S72): a second main ruleset, off until launch day, whose `enforcement` is the one switch. Its
# required contexts are not a hand list: they are the `required/*` job of every gating workflow a pull request runs
# (tools/ci/change-scope.json, the workflows main-health watches), each of which also runs in the merge queue.
gate = load("main-launch-gate.json")
require(gate.get("name") == "perfectory-public-main-launch-gate"
        and gate.get("target") == "branch"
        and gate.get("enforcement") in ("disabled", "active")
        and gate.get("bypass_actors") == [],
        "launch gate identity/enforcement/bypass drift")
require(gate.get("conditions") == main.get("conditions"), "launch gate must target what the main ruleset targets")
gate_rules = {rule["type"]: rule.get("parameters") for rule in gate.get("rules", [])}
require(set(gate_rules) == {"pull_request", "required_status_checks", "merge_queue"},
        "launch gate must hold exactly pull_request, required_status_checks and merge_queue")
require(gate_rules["pull_request"].get("allowed_merge_methods") == ["squash"]
        and gate_rules["pull_request"].get("required_approving_review_count") == 0,
        "launch gate pull requests merge by squash with no approval (one maintainer)")
require(gate_rules["merge_queue"].get("grouping_strategy") == "ALLGREEN"
        and gate_rules["merge_queue"].get("merge_method") == "SQUASH",
        "launch gate merge queue merges only all-green groups, by squash")
scope = json.loads(open("tools/ci/change-scope.json", encoding="utf-8").read())
derived = set()
for workflow in sorted(set(scope["workflows"]) | set(scope["unscoped"])):
    text = open(f".github/workflows/{workflow}", encoding="utf-8").read()
    on = re.search(r"^on:\n(.*?)^\S", text, re.S | re.M).group(1)
    if not re.search(r"^  pull_request:", on, re.M):
        continue
    require(bool(re.search(r"^  merge_group:", on, re.M)), f"{workflow}: a required workflow also runs in the merge queue (merge_group)")
    names = re.findall(r"^    name: (required/\S+)\s*$", text, re.M)
    require(len(names) == 1, f"{workflow}: a required workflow has exactly one required/* job, found {names}")
    derived.update(names)
checks = gate_rules["required_status_checks"]
require({c["context"] for c in checks.get("required_status_checks", [])} == derived,
        f"launch gate required contexts must be the gating workflows' required/* jobs: {sorted(derived)}")
require(all(c.get("integration_id") == 15368 for c in checks.get("required_status_checks", [])),
        "launch gate contexts come from the GitHub Actions app (15368) only")

branch = load("non-main-branch-firewall.json")
require(branch == {
    "name": "perfectory-public-non-main-branch-firewall",
    "target": "branch",
    "enforcement": "active",
    # The designated maintainer, and the hosted Renovate app (id 2740) that pushes renovate/**
    # update branches; neither bypasses the main ruleset.
    "bypass_actors": [{
        "actor_id": 253390842,
        "actor_type": "User",
        "bypass_mode": "always",
    }, {
        "actor_id": 2740,
        "actor_type": "Integration",
        "bypass_mode": "always",
    }],
    # The merge queue builds each group on a ref it creates under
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

# gitleaks is one release in aqua.yaml, which refuses any download aqua-checksums.json holds no SHA-256 for.
if [ "$(grep -Ec '^  - name: gitleaks/gitleaks@v[0-9]+\.[0-9]+\.[0-9]+$' aqua.yaml || true)" -ne 1 ] \
  || ! grep -Eq '^  require_checksum: true$' aqua.yaml \
  || ! grep -q '"github_release/github.com/gitleaks/gitleaks/' aqua-checksums.json; then
  echo "FAIL public-github-policy: gitleaks release/checksum SSOT is malformed" >&2
  exit 1
fi

echo "OK public-github-policy"
